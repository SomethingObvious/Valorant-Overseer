# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What one finished match adds up to for a player: figures, guns, and the result."""

from __future__ import annotations

from collections import Counter
from typing import Any

import clean_match
import valapi
from agents import resolve_agent
from career import STANDARD_QUEUES
from common.check import check, present
from rounds import rounds_played
from vconstants import GAMEMODES, map_name_from_path


def mode_label(queue: str) -> str:
    """Return a queue's name as the window shows it."""
    return GAMEMODES.get(queue.lower(), queue.replace("_", " ").title()) if queue else "Custom"


def queue_of(md: dict[str, Any]) -> str:
    """Return the queue a match was played in, empty for a custom one."""
    info = md.get("matchInfo") or {}
    return str(info.get("queueID") or info.get("queueId") or "")


def player_in(md: dict[str, Any], puuid: str) -> dict[str, Any] | None:
    """Return a player's own part of a match, or None if they weren't in it."""
    return next((p for p in md.get("players") or [] if p.get("subject") == puuid), None)


def standard(md: Any, puuid: str) -> bool:
    """Whether a match counts towards a player's figures: a 5v5 mode with a result for them."""
    if not isinstance(md, dict):
        return False
    teams = {t.get("teamId"): t for t in md.get("teams") or []}
    won = (teams.get((player_in(md, puuid) or {}).get("teamId")) or {}).get("won")
    return queue_of(md).lower() in STANDARD_QUEUES and won is not None


def shots_by_player(md: dict[str, Any]) -> dict[Any, tuple[int, int]]:
    """Return each player's headshots and hits on the other team."""
    sides = {p.get("subject"): p.get("teamId") for p in md.get("players") or []}
    clean = clean_match.cleaned(md)[0]
    rounds = clean.get("roundResults") or []
    if len(rounds) < clean.get("_uneven", 0):
        # With somebody away for most of it, the few even rounds say little.
        rounds = md["roundResults"]
    heads: Counter[Any] = Counter()
    hits: Counter[Any] = Counter()
    for rnd in rounds:
        for stats in rnd.get("playerStats") or []:
            who = stats.get("subject")
            for hit in stats.get("damage") or []:
                them = hit.get("receiver")
                # Riot lists what your own explosives do to you and your team.
                if sides.get(who) and sides.get(who) == sides.get(them):
                    continue
                heads[who] += hit.get("headshots") or 0
                hits[who] += sum(
                    hit.get(part) or 0 for part in ("headshots", "bodyshots", "legshots")
                )
    return {who: (heads[who], hits[who]) for who in hits}


def hs_pct(shots: tuple[int, int]) -> int | None:
    """Return the share of hits that were headshots, or None without any hits."""
    heads, hits = shots
    return round(heads / hits * 100) if hits else None


def _kd(kills: int, deaths: int) -> float:
    return round(kills / deaths, 2) if deaths else float(kills)


# Riot files Chamber's Headhunter and Tour De Force as weapons with ids
# valorant-api doesn't list (seen in 243 kept matches). Any other id it can't
# name is some agent's gun ability, like Neon's Overdrive.
_ABILITY_GUNS = {
    "856d9a7e-4b06-dc37-15dc-9d809c37cb90": "Headhunter",
    "39099fb5-4293-def4-1e09-2e9080ce7456": "Tour De Force",
}


def _gun_of(finish: dict[str, Any], agent: str) -> str | None:
    item = str(finish.get("damageItem") or "")
    if not item or finish.get("damageType") == "Melee":
        return None
    if finish.get("damageType") == "Ability":
        # Blade Storm's knives are aimed and can headshot, so they get a row like a gun.
        if agent == "Jett" and item == "Ultimate":
            return "Blade Storm"
        return f"{agent} Abilities" if agent else "Abilities"
    named = valapi.weapon_name(item)
    if named:
        return named
    return _ABILITY_GUNS.get(item.lower()) or (f"{agent} Abilities" if agent else "Abilities")


def kills_by_gun(md: dict[str, Any], puuid: str) -> list[dict[str, Any]]:
    """Kills per weapon or agent's abilities, with the hits behind each one's headshot rate.

    Riot gives hits per victim and round, not per weapon, so a victim's hits
    go to whatever killed them and the rest to the round's main weapon.
    """
    me = player_in(md, puuid) or {}
    agent = str((resolve_agent(me.get("characterId") or "") or {}).get("name") or "")
    # Riot files a death to the spike or a fall as the victim's own kill.
    ours = {puuid} | {
        p.get("subject")
        for p in md.get("players") or []
        if me.get("teamId") and p.get("teamId") == me["teamId"]
    }
    guns: dict[str, list[int]] = {}
    for rnd in md.get("roundResults") or []:
        for stats in rnd.get("playerStats") or []:
            if stats.get("subject") == puuid:
                killers = _count_kills(guns, stats, agent, ours)
                _count_hits(guns, stats, killers, ours)
    return [
        {"name": gun, "kills": k, "heads": heads, "hits": hits}
        for gun, (k, heads, hits) in sorted(guns.items(), key=lambda kv: (-kv[1][0], kv[0]))
    ]


def _count_kills(
    guns: dict[str, list[int]], stats: dict[str, Any], agent: str, ours: set[Any]
) -> dict[str, str]:
    # Returns what killed each victim, blank for a knife.
    by_victim: dict[str, str] = {}
    for kill in stats.get("kills") or []:
        if kill.get("victim") in ours:
            continue
        finish = kill.get("finishingDamage") or {}
        gun = _gun_of(finish, agent)
        if gun:
            guns.setdefault(gun, [0, 0, 0])[0] += 1
        if gun or finish.get("damageType") == "Melee":
            by_victim[str(kill.get("victim") or "")] = gun or ""
    return by_victim


def _count_hits(
    guns: dict[str, list[int]], stats: dict[str, Any], by_victim: dict[str, str], ours: set[Any]
) -> None:
    held = valapi.weapon_name(str((stats.get("economy") or {}).get("weapon") or ""))
    if held == "Melee":
        held = None
    for hit in stats.get("damage") or []:
        gun = by_victim.get(str(hit.get("receiver") or ""), held)
        if hit.get("receiver") in ours or not gun:
            continue
        heads = int(hit.get("headshots") or 0)
        tally = guns.setdefault(gun, [0, 0, 0])
        tally[1] += heads
        tally[2] += heads + int(hit.get("bodyshots") or 0) + int(hit.get("legshots") or 0)


_FORM = {"Victory": "W", "Defeat": "L", "Draw": "D"}


def _outcome(md: dict[str, Any], team: Any) -> str | None:
    # Riot marks both teams of a draw as not having won.
    teams = [t for t in md.get("teams") or [] if isinstance(t, dict)]
    ours = next((t for t in teams if t.get("teamId") == team), None)
    if ours is None or ours.get("won") is None:
        return None
    if ours["won"]:
        return "Victory"
    others = [t for t in teams if t is not ours]
    return "Draw" if others and not any(t.get("won") for t in others) else "Defeat"


def player_line(p: dict[str, Any], rounds: int) -> dict[str, Any]:
    """Return a player's agent, kills, deaths, assists, and combat score in one match."""
    line = p.get("stats") or {}
    agent = resolve_agent(p.get("characterId") or "") or {}
    return {
        "agent": agent.get("name"),
        "agentId": p.get("characterId"),
        "agentColor": agent.get("color", "#8B978F"),
        "kills": line.get("kills") or 0,
        "deaths": line.get("deaths") or 0,
        "assists": line.get("assists") or 0,
        "acs": round((line.get("score") or 0) / rounds) if rounds else 0,
    }


def match_line(
    md: dict[str, Any], me: dict[str, Any], shots: dict[Any, tuple[int, int]]
) -> dict[str, Any]:
    """Return what one match was to `me`, one of its players."""
    line = player_line(me, rounds_played(md))
    return {
        "map": map_name_from_path((md.get("matchInfo") or {}).get("mapId", "")),
        "mode": mode_label(queue_of(md)),
        "result": _outcome(md, me.get("teamId")),
        "scores": {
            t["teamId"]: t.get("roundsWon", 0) for t in md.get("teams") or [] if t.get("teamId")
        },
        **line,
        "kd": _kd(line["kills"], line["deaths"]),
        "hsPct": hs_pct(shots.get(me.get("subject"), (0, 0))),
    }


def tally(details: list[dict[str, Any]], puuid: str) -> dict[str, Any] | None:
    """Return what `details` add up to for `puuid`, or None if they were in none of them."""
    kills = deaths = shots = heads = games = 0
    agents: Counter[str] = Counter()
    form: list[str] = []
    maps: dict[str, list[int]] = {}
    for md in details:
        me = player_in(md, puuid)
        if me is None:
            continue
        games += 1
        line = me.get("stats") or {}
        kills += line.get("kills") or 0
        deaths += line.get("deaths") or 0
        got_heads, got_hits = shots_by_player(md).get(puuid, (0, 0))
        heads += got_heads
        shots += got_hits
        if agent := me.get("characterId"):
            agents[agent] += 1
        result = _outcome(md, me.get("teamId"))
        if result is None:
            continue
        form.append(_FORM[result])
        if result == "Draw":
            continue
        where = map_name_from_path((md.get("matchInfo") or {}).get("mapId", ""))
        played = maps.setdefault(where, [0, 0])
        played[0] += result == "Victory"
        played[1] += 1
    if not games:
        return None
    return {
        "kd": _kd(kills, deaths),
        "kills": kills,
        "deaths": deaths,
        "hs": hs_pct((heads, shots)),
        "agents": agents,
        "form": form,
        "maps": maps,
    }


def _check_own_kills() -> None:
    from unittest import mock

    weapon = {"damageType": "Weapon", "damageItem": "856d9a7e-4b06-dc37-15dc-9d809c37cb90"}
    line = {
        "subject": "a",
        "kills": [{"victim": v, "finishingDamage": weapon} for v in ("a", "b", "x")],
        "damage": [{"receiver": v, "headshots": 1, "bodyshots": 1} for v in ("b", "x")],
    }
    md = {
        "players": [{"subject": s, "teamId": "Red" if s in "ab" else "Blue"} for s in "abx"],
        "roundResults": [{"playerStats": [line]}],
    }
    guns = {weapon["damageItem"]: {"name": "Headhunter"}}
    with mock.patch.object(valapi, "get", return_value=(guns, {})):
        got = kills_by_gun(md, "a")
    check(got == [{"name": "Headhunter", "kills": 1, "heads": 1, "hits": 2}], got)


def _check_guns() -> None:
    ultimate = {"damageType": "Ability", "damageItem": "Ultimate"}
    check(_gun_of(ultimate, "Jett") == "Blade Storm")
    check(_gun_of(ultimate, "Raze") == "Raze Abilities")
    knife = {"damageType": "Melee", "damageItem": "2F59173C-4BED-B6C3-2191-DEA9B58BE9C7"}
    check(_gun_of(knife, "Jett") is None)


def _check_tally() -> None:
    def game(*, won: bool, kills: int, deaths: int, heads: int, body: int) -> dict[str, Any]:
        return {
            "matchInfo": {"mapId": "/Game/Maps/Ascent/Ascent"},
            "teams": [{"teamId": "Red", "won": won}, {"teamId": "Blue", "won": not won}],
            "players": [
                {
                    "subject": "me",
                    "teamId": "Red",
                    "characterId": "",
                    "stats": {"kills": kills, "deaths": deaths},
                },
                {"subject": "them", "teamId": "Blue", "stats": {"kills": 99, "deaths": 1}},
            ],
            "roundResults": [
                {
                    "playerStats": [
                        {"subject": "me", "damage": [{"headshots": heads, "bodyshots": body}]},
                        {"subject": "them", "damage": [{"headshots": 50}]},
                    ]
                }
            ],
        }

    total = present(
        tally(
            [
                game(won=True, kills=20, deaths=10, heads=6, body=14),
                game(won=False, kills=10, deaths=10, heads=0, body=20),
            ],
            "me",
        )
    )
    check((total["kd"], total["hs"], total["form"]) == (1.5, 15, ["W", "L"]), total)
    check((total["kills"], total["deaths"]) == (30, 20), total)
    check(list(total["maps"].values()) == [[1, 2]], total["maps"])
    check(tally([game(won=True, kills=1, deaths=0, heads=0, body=0)], "nobody") is None)
    drawn = game(won=False, kills=1, deaths=1, heads=0, body=0)
    drawn["teams"] = [{"teamId": "Red", "won": False}, {"teamId": "Blue", "won": False}]
    drawn["players"][0]["stats"] = None
    drawn["roundResults"][0]["playerStats"][0]["damage"] = None
    total = present(tally([drawn], "me"))
    check((total["form"], total["maps"], total["kd"]) == (["D"], {}, 0.0), total)
    check((total["kills"], total["deaths"]) == (0, 0), total)


if __name__ == "__main__":
    _check_own_kills()
    _check_guns()
    _check_tally()
    print("match_tally self-check OK (kills by gun, wins, draws, and shots)")
