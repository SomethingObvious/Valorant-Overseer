# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Which rounds of a match count: no knife kills, no filler, and five against five."""

from __future__ import annotations

import json
import math
from collections import Counter
from pathlib import Path
from typing import Any

import overseerlog
from common.check import check
from kill_log import number, round_kills, standing, xy
from rounds import filler

LOG = overseerlog.get_logger("brief")
SPAWNS_PATH = Path(__file__).resolve().parent / "spawns.json"
OVERTIME = 24
_SPAWNS: dict[str, list[float]] = {}


def spawns() -> dict[str, list[float]]:
    """Return where each team spawns, by map, team and half, read once."""
    if not _SPAWNS:
        try:
            _SPAWNS.update(json.loads(SPAWNS_PATH.read_text(encoding="utf-8")))
        except (OSError, ValueError):
            LOG.warning("no spawns in %s", SPAWNS_PATH.name)
    return _SPAWNS


def _knifed(kill: Any) -> bool:
    return (
        isinstance(kill, dict) and (kill.get("finishingDamage") or {}).get("damageType") == "Melee"
    )


def _unknifed(md: dict[str, Any]) -> dict[str, Any]:
    """Take every knife kill out of the match, since nearly all of them are for show.

    Each victim counts as alive afterwards, the killer's hits on them go too,
    and the players' kill and death totals drop to match. Score and assists
    stay as Riot gave them.
    """
    teams = {
        p.get("subject"): p.get("teamId") for p in md.get("players") or [] if isinstance(p, dict)
    }
    kills: Counter[Any] = Counter()
    deaths: Counter[Any] = Counter()
    rounds = []
    for r in md.get("roundResults") or []:
        if not isinstance(r, dict):
            rounds.append(r)
            continue
        stats = []
        for ps in r.get("playerStats") or []:
            knives = (
                [k for k in ps.get("kills") or [] if _knifed(k)] if isinstance(ps, dict) else []
            )
            for k in knives:
                killer, victim = k.get("killer"), k.get("victim")
                deaths[victim] += 1
                kills[killer] += teams.get(killer) != teams.get(victim)
            if not knives:
                stats.append(ps)
                continue
            victims = {k.get("victim") for k in knives}
            stats.append(
                {
                    **ps,
                    "kills": [k for k in ps["kills"] if not _knifed(k)],
                    "damage": [
                        d
                        for d in ps.get("damage") or []
                        if not isinstance(d, dict) or d.get("receiver") not in victims
                    ],
                }
            )
        rounds.append({**r, "playerStats": stats})
    if not deaths:
        return md
    players = []
    for pl in md.get("players") or []:
        sub = pl.get("subject") if isinstance(pl, dict) else None
        if sub not in kills and sub not in deaths:
            players.append(pl)
            continue
        st = dict(pl.get("stats") or {})
        for key, cut in (("kills", kills[sub]), ("deaths", deaths[sub])):
            if isinstance(st.get(key), int):
                st[key] -= cut
        players.append({**pl, "stats": st})
    out = {**md, "roundResults": rounds, "players": players}
    if isinstance(md.get("kills"), list):
        out["kills"] = [k for k in md["kills"] if not _knifed(k)]
    return out


def spawn_key(map_id: str, team: str, rr: dict[str, Any]) -> str:
    """Name a team's spawn on a map for the round's half, as spawns.json keys it."""
    n = int(rr.get("roundNum") or 0)
    # Overtime swaps sides every round, starting from the first half's.
    half = n // 12 if n < OVERTIME else n % 2
    return f"{map_id}|{team}|{half}"


# Kill snapshots spanning this long with the player inside this distance mean
# they never moved, in Riot's map units (100 is about a metre).
STILL_MS, STILL_UNITS, SPAWN_UNITS = 20000, 100, 1000


def stood_still(rr: dict[str, Any], sub: str) -> tuple[float, float] | None:
    """Where a player stood all round, if every kill's snapshot has them in one spot."""
    seen = []
    for when, kill in round_kills(rr):
        at = (
            xy(kill.get("victimLocation")) if kill.get("victim") == sub else standing(kill).get(sub)
        )
        if at is not None and math.isfinite(when):
            seen.append((when, at))
    if len(seen) < 3 or seen[-1][0] - seen[0][0] < STILL_MS:
        return None
    first = seen[0][1]
    if any(math.dist(first, at) >= STILL_UNITS for _, at in seen):
        return None
    return first


def _uneven_round(rr: dict[str, Any], teams: dict[str, str], map_id: str) -> bool:
    if rr.get("_uneven"):
        return True
    stats = [ps for ps in rr.get("playerStats") or [] if isinstance(ps, dict)]
    if any(ps.get("wasAfk") or ps.get("stayedInSpawn") for ps in stats):
        return True
    # Every kill lists where each living player stood, so somebody in none of
    # them who never killed or died was not in the game.
    snaps = [kill for _, kill in round_kills(rr) if kill.get("playerLocations")]
    if len(snaps) >= 3:
        seen = set()
        for kill in snaps:
            seen |= set(standing(kill)) | {
                str(kill.get("killer") or ""),
                str(kill.get("victim") or ""),
            }
        if set(teams) - seen:
            return True
    for ps in stats:
        sub = str(ps.get("subject") or "")
        spot = spawns().get(spawn_key(map_id, teams.get(sub, ""), rr))
        if not spot or any(
            number(d.get("damage")) > 0 for d in ps.get("damage") or [] if isinstance(d, dict)
        ):
            continue
        still = stood_still(rr, sub)
        if still and math.dist(still, (spot[0], spot[1])) < SPAWN_UNITS:
            return True
    return False


def uneven_rounds(md: dict[str, Any]) -> set[int]:
    """Return which rounds, by their place in the match, weren't five against five."""
    teams = {
        str(p.get("subject")): str(p.get("teamId") or "")
        for p in md.get("players") or []
        if isinstance(p, dict)
    }
    map_id = str((md.get("matchInfo") or {}).get("mapId") or "")
    return {
        i
        for i, r in enumerate(md.get("roundResults") or [])
        if isinstance(r, dict) and not filler(r) and _uneven_round(r, teams, map_id)
    }


def cleaned(md: dict[str, Any]) -> tuple[dict[str, Any], int]:
    """Drop knife kills, a surrender's filler rounds and rounds that were not five against five.

    A round goes when Riot flags anybody in it as AFK, when somebody stood in
    spawn all round without doing damage, which Riot misses about one time in
    four, or when somebody was in none of the round's kill snapshots, which is
    how a disconnect looks. Four against five skews everybody's numbers.
    The live reads measure every match this way, and so does the research
    pipeline that will rebuild the norms they are compared against.
    """
    if "_filler" in md:
        return md, int(md["_filler"])
    uneven = uneven_rounds(md)
    rounds = md.get("roundResults") or []
    unplayed = {i for i, r in enumerate(rounds) if isinstance(r, dict) and filler(r)}
    md = _unknifed(md)
    rounds = md.get("roundResults") or []
    real = [r for i, r in enumerate(rounds) if i not in unplayed | uneven and isinstance(r, dict)]
    gone = len(unplayed)
    return {**md, "roundResults": real, "_filler": gone, "_uneven": len(uneven)}, gone


def _check_uneven() -> None:
    halves = [spawn_key("m", "Red", {"roundNum": n})[-1] for n in (0, 11, 12, 23, 24, 25)]
    check(halves == ["0", "0", "1", "1", "0", "1"], halves)

    def snap(t: int, at: tuple[int, int], victim: str = "x") -> dict[str, Any]:
        return {
            "roundTime": t,
            "victim": victim,
            "victimLocation": {"x": 9000, "y": 9000},
            "playerLocations": [{"subject": "p", "location": {"x": at[0], "y": at[1]}}],
        }

    def round_with(n: int, at: tuple[int, int], **flags: bool) -> dict[str, Any]:
        kills = [snap(t, at) for t in (5000, 15000, 40000)]
        return {
            "roundNum": n,
            "playerStats": [
                {"subject": "p", "kills": [], **flags},
                {"subject": "x", "kills": kills},
            ],
        }

    md = {
        "matchInfo": {"mapId": "/Game/Maps/Test"},
        "players": [{"subject": "p", "teamId": "Red"}, {"subject": "x", "teamId": "Blue"}],
        "roundResults": [
            round_with(0, (0, 0), wasAfk=True),
            round_with(1, (50, 40)),
            round_with(2, (5000, 5000)),
            round_with(3, (5000, 5000), stayedInSpawn=True),
            {
                "roundNum": 4,
                "playerStats": [
                    {"subject": "p", "kills": []},
                    {
                        "subject": "x",
                        "kills": [
                            {
                                "roundTime": t,
                                "victim": "x",
                                "victimLocation": {"x": 1, "y": 1},
                                "playerLocations": [{"subject": "x", "location": {"x": 1, "y": 1}}],
                            }
                            for t in (5000, 15000, 40000)
                        ],
                    },
                ],
            },
        ],
    }
    kept = dict(_SPAWNS)
    _SPAWNS.clear()
    _SPAWNS["/Game/Maps/Test|Red|0"] = [0.0, 0.0]
    try:
        clean, _ = cleaned(md)
        left = [int(r["roundNum"]) for r in clean["roundResults"]]
        check(left == [2] and clean["_uneven"] == 4, left)
    finally:
        _SPAWNS.clear()
        _SPAWNS.update(kept)


def _self_check() -> None:
    knife = {"killer": "a", "victim": "b", "finishingDamage": {"damageType": "Melee"}}
    gun = {"killer": "a", "victim": "c", "finishingDamage": {"damageType": "Weapon"}}
    knifed: dict[str, Any] = {
        "players": [
            {"subject": "a", "teamId": "Red", "stats": {"kills": 2, "deaths": 0}},
            {"subject": "b", "teamId": "Blue", "stats": {"kills": 0, "deaths": 1}},
        ],
        "roundResults": [
            {"roundResult": "Eliminated", "playerStats": [{"subject": "a", "kills": [knife, gun]}]},
            {"roundResult": "Surrendered", "playerStats": [{"subject": "a", "kills": []}]},
        ],
    }
    clean, filler = cleaned(knifed)
    check(filler == 1 and len(clean["roundResults"]) == 1, clean)
    check(clean["roundResults"][0]["playerStats"][0]["kills"] == [gun], clean)
    check(
        [p["stats"] for p in clean["players"]]
        == [{"kills": 1, "deaths": 0}, {"kills": 0, "deaths": 0}],
        clean,
    )
    check(
        cleaned(clean) == (clean, 1) and knifed["players"][0]["stats"]["kills"] == 2,
        "idempotent, input untouched",
    )
    vote = {"roundResult": "Surrendered", "playerStats": [{"subject": "a", "kills": [knife]}]}
    kept, filler = cleaned({**knifed, "roundResults": [vote]})
    check(
        filler == 0 and kept["roundResults"][0]["playerStats"][0]["kills"] == [],
        "a knifed vote round is real",
    )
    check(cleaned(kept) == (kept, 0), "a second pass changes nothing")
    junk = {**knifed, "roundResults": [None, *knifed["roundResults"]]}
    kept, filler = cleaned(junk)
    check(filler == 1 and kept["roundResults"][0]["roundResult"] == "Eliminated", kept)
    hit = {"receiver": "b", "headshots": 1, "bodyshots": 0, "legshots": 0}
    other = {"receiver": "c", "headshots": 0, "bodyshots": 1, "legshots": 0}
    stab = {
        **knifed,
        "roundResults": [
            {
                "roundResult": "Eliminated",
                "playerStats": [{"subject": "a", "kills": [knife, gun], "damage": [hit, other]}],
            }
        ],
    }
    check(
        cleaned(stab)[0]["roundResults"][0]["playerStats"][0]["damage"] == [other], "knifed hits go"
    )
    _check_uneven()
    print("clean_match self-check OK (knives, surrenders, uneven rounds)")


if __name__ == "__main__":
    _self_check()
