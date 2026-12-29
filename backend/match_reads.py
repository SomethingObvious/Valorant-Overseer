# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""One player's measurements from one match, which the lines are later drawn from."""

from __future__ import annotations

import math
from collections import Counter, defaultdict
from statistics import median
from typing import TYPE_CHECKING, Any, NamedTuple

import valapi
from agents import resolve_agent
from clean_match import OVERTIME, cleaned
from common.check import check, present
from kill_log import (
    is_enemy,
    kill_distance,
    number,
    opening_kill,
    round_kills,
    standing,
    traded,
    xy,
)
from peers import norms, shield_name, weapon_option
from rounds import PISTOL_ROUNDS, SIDES, forced_buy
from shield_pick import count_margin

if TYPE_CHECKING:
    from collections.abc import Callable


# The buy families are by the equipment value Riot recorded for the round,
# which is what they held, not what they could have afforded.
KINDS = ("pistol", "after_lost_pistol", "low", "mid", "full")
HITS = ("headshots", "bodyshots", "legshots")
CAST_SLOTS = (
    ("casts_c", "grenadeCasts"),
    ("casts_q", "ability1Casts"),
    ("casts_e", "ability2Casts"),
    ("casts_x", "ultimateCasts"),
)
# A round's damage total is not one life's for these agents: Riot counts
# damage they shrug off without a recorded death (Phoenix and KAY/O
# ultimates, shots on Omen's ultimate, Iso's shield and duel), damage dealt to
# a second life (Clove's ultimate), and damage they heal back
# (Reyna, Sage, Miks, Veto).
NO_DAMAGE_TEST = frozenset(
    {"Phoenix", "KAY/O", "Clove", "Iso", "Omen", "Reyna", "Sage", "Miks", "Veto"}
)
# Kills a bigger shield could not have changed: mollies burn until the victim
# dies, and Deadlock's ultimate records exactly the damage that kills.
PAST_ANY_SHIELD = frozenset(
    {
        ("Brimstone", "Ability1"),
        ("Phoenix", "Ability1"),
        ("Killjoy", "GrenadeAbility"),
        ("Viper", "GrenadeAbility"),
        ("Gekko", "GrenadeAbility"),
        ("KAY/O", "GrenadeAbility"),
        ("Deadlock", "Ultimate"),
    }
)


class Round(NamedTuple):
    """A round with its kills, spots, opening, stats, damage taken, and hopeless kills.

    Spots are keyed by the kill's id, and the damage each player took counts
    overkill, as Riot does. It is left out for anyone killed twice in the
    round, after a revive, and for the agents whose kits heal, revive, or soak
    damage. The past kills, by id, are those that no shield could have changed.
    """

    result: dict[str, Any]
    kills: list[tuple[float, dict[str, Any]]]
    spots: dict[int, dict[str, tuple[float, float]]]
    opening: dict[str, Any] | None
    stats: dict[str, dict[str, Any]]
    hurt: dict[str, float]
    past: set[int]


def rounds_of(md: dict[str, Any]) -> list[Round]:
    """Return each round in order, which the cleaned match keeps for all ten players."""
    if "_rounds" not in md:
        players = [p for p in md.get("players") or [] if isinstance(p, dict) and p.get("subject")]
        teams = {str(p["subject"]): str(p.get("teamId") or "") for p in players}
        agents = {
            str(p["subject"]): (resolve_agent(p.get("characterId")) or {}).get("name")
            for p in players
        }
        ordered = sorted(
            (r for r in md.get("roundResults") or [] if isinstance(r, dict)),
            key=lambda r: int(r.get("roundNum") or 0),
        )
        md["_rounds"] = [_round(rr, teams, agents) for rr in ordered]
    return md["_rounds"]


def _round(rr: dict[str, Any], teams: dict[str, str], agents: dict[str, Any]) -> Round:
    kills = round_kills(rr)
    stats: dict[str, dict[str, Any]] = {}
    hurt: dict[str, float] = defaultdict(float)
    for ps in rr.get("playerStats") or []:
        if isinstance(ps, dict):
            stats.setdefault(str(ps.get("subject") or ""), ps)
            for d in ps.get("damage") or []:
                if isinstance(d, dict) and math.isfinite(number(d.get("damage"))):
                    hurt[str(d.get("receiver") or "")] += number(d.get("damage"))
    deaths = Counter(str(kill["victim"]) for _, kill in kills)
    past = {
        id(kill)
        for _, kill in kills
        if (
            agents.get(str(kill.get("killer") or "")),
            (kill.get("finishingDamage") or {}).get("damageItem"),
        )
        in PAST_ANY_SHIELD
    }
    return Round(
        rr,
        kills,
        {id(kill): standing(kill) for _, kill in kills},
        opening_kill(rr, kills, teams),
        stats,
        {
            who: taken
            for who, taken in hurt.items()
            if agents.get(who) not in NO_DAMAGE_TEST and deaths[who] < 2
        },
        past,
    )


class Places:
    """Riot's callouts for one map, for the distance from a side's spawn."""

    def __init__(self, entry: dict[str, Any]) -> None:
        """Index one map's callouts."""
        callouts = [
            (str(c.get("superRegionName") or ""), str(c.get("regionName") or ""), at)
            for c in entry.get("callouts") or []
            if isinstance(c, dict) and (at := xy(c.get("location"))) is not None
        ]
        self.spawn = {
            side: next((at for s, r, at in callouts if s == region and r == "Spawn"), None)
            or next((at for s, _, at in callouts if s == region), None)
            for side, region in (("attack", "Attacker Side"), ("defense", "Defender Side"))
        }

    def to_spawn(self, side: str | None, at: tuple[float, float]) -> float | None:
        """Distance from the side's own spawn."""
        spawn = self.spawn.get(side or "")
        return math.hypot(spawn[0] - at[0], spawn[1] - at[1]) if spawn else None


# The map list the places were made from, and the places.
_PLACES: dict[str, tuple[Any, dict[str, Places]]] = {}


def places_for(map_id: str) -> Places | None:
    """Return the callouts for a match's map path, made again when valorant-api's list changes."""
    maps = valapi.get("maps")
    made = _PLACES.get("made")
    if made is None or made[0] is not maps:
        by_url = {str(m.get("mapUrl") or "").rstrip("/").lower(): Places(m) for m in maps or []}
        made = _PLACES["made"] = (maps, by_url)
    return made[1].get(map_id.rstrip("/").lower()) if map_id else None


def side_on(team: str, rr: dict[str, Any]) -> str | None:
    """Return the side a team played in a round."""
    winner, role = rr.get("winningTeam"), rr.get("winningTeamRole")
    if not winner or role not in ("Attacker", "Defender"):
        return None
    if team == winner:
        return "attack" if role == "Attacker" else "defense"
    return "defense" if role == "Attacker" else "attack"


class _Reader:
    """One player's reads from one match, added up a round at a time."""

    def __init__(
        self,
        puuid: str,
        teams: dict[str, str],
        name_of: Callable[[str], str | None],
        places: Places | None,
    ) -> None:
        self.puuid, self.team, self.teams = puuid, teams[puuid], teams
        self.name_of, self.places = name_of, places
        self.sums: dict[str, list[float]] = {}
        self.buys: dict[str, dict[str, float]] = {k: {"rounds": 0.0, "spent": 0.0} for k in KINDS}
        self.second: dict[str, Counter[str]] = {
            k: Counter() for k in ("bonus", "forced", "lost", *(f"bonus|{side}" for side in SIDES))
        }
        self.figures: dict[str, dict[str, list[float]]] = {s: {} for s in SIDES}
        self.carried: Counter[str] = Counter()
        self.unresolved = 0
        self.rounds = 0
        self.hits: Counter[str] = Counter()
        # Whether they won the half's pistol, or None when that isn't known.
        self.won_pistol: bool | None = None
        self.before = -1

    def add(self, name: str, num: float, den: float) -> None:
        cur = self.sums.setdefault(name, [0.0, 0.0])
        cur[0] += num
        cur[1] += den

    def read(self, played: Round) -> None:
        """Add one round."""
        rr, opening = played.result, played.opening
        n = int(rr.get("roundNum") or 0)
        # A round dropped in between takes the pistol's result with it.
        if n - 1 != self.before:
            self.won_pistol = None
        self.before = n
        stats = played.stats.get(self.puuid)
        side = side_on(self.team, rr)
        winner = str(rr.get("winningTeam") or "")
        if side:
            self._add_opening(side, played)
            self._add_spacing(side, played)
        first = self._add_fights(played)
        if n in PISTOL_ROUNDS:
            self.won_pistol = self.team == winner if winner else None
        if stats is None:
            return
        self.rounds += 1
        for entry in stats.get("damage") or []:
            if isinstance(entry, dict):
                self.hits.update({k: int(entry.get(k) or 0) for k in HITS})
        opened = opening and self.puuid in (opening.get("killer"), opening.get("victim"))
        self.add("open_all", float(bool(opened)), 1.0)
        if side and first is not None:
            self.add(f"first_lethal_{side}", first, 1.0)
        if side == "attack":
            self.add("plant_rate", float(rr.get("bombPlanter") == self.puuid), 1.0)
        self._add_buy(n, side, stats.get("economy") or {})

    def _add_opening(self, side: str, played: Round) -> None:
        figs, opening = self.figures[side], played.opening
        killed = bool(opening and opening.get("killer") == self.puuid)
        died = bool(opening and opening.get("victim") == self.puuid)
        figs.setdefault("open_rate", []).append(float(killed or died))
        figs.setdefault("open_kill_rate", []).append(float(killed))
        figs.setdefault("open_death_rate", []).append(float(died))
        if opening is None or self.places is None:
            return
        # Where they stood at the opening kill: listed among the living, or as
        # the victim, whose spot Riot writes apart.
        at = played.spots[id(opening)].get(self.puuid)
        if at is None and died:
            at = xy(opening.get("victimLocation"))
        far = self.places.to_spawn(side, at) if at is not None else None
        if far is not None:
            figs.setdefault("forward", []).append(far)

    def _add_spacing(self, side: str, played: Round) -> None:
        """Add the round's mean distance from the middle of the team, over its kills."""
        apart = []
        for _, kill in played.kills:
            spots = played.spots[id(kill)]
            mine = spots.get(self.puuid)
            if mine is None:
                continue
            mates = [
                at
                for sub, at in spots.items()
                if sub != self.puuid and self.teams.get(sub) == self.team and at != mine
            ]
            if mates:
                cx = sum(m[0] for m in mates) / len(mates)
                cy = sum(m[1] for m in mates) / len(mates)
                apart.append(math.hypot(cx - mine[0], cy - mine[1]))
        if apart:
            self.figures[side].setdefault("separation", []).append(sum(apart) / len(apart))

    def _add_fights(self, played: Round) -> float | None:
        """Add the player's kills and deaths, and return when the first of them was."""
        first: float | None = None
        for index, (_, kill) in enumerate(played.kills):
            if not is_enemy(kill, self.teams):
                continue
            killer, victim = str(kill.get("killer") or ""), str(kill["victim"])
            if self.puuid not in (killer, victim):
                continue
            when = number(kill.get("roundTime"))
            if math.isfinite(when) and (first is None or when < first):
                first = when
            if id(kill) not in played.past:
                item = str((kill.get("finishingDamage") or {}).get("damageItem") or "")
                count_margin(
                    self.add,
                    kill,
                    victim=victim,
                    puuid=self.puuid,
                    by_player=played.stats,
                    hurt=played.hurt,
                    gun=(self.name_of(item) if item else None) or "",
                )
            if victim == self.puuid:
                if math.isfinite(when):
                    self.add("death_t", when, 1.0)
                    self.add("traded_death", float(traded(played.kills, index, self.teams)), 1.0)
            elif (kill.get("finishingDamage") or {}).get("damageType") == "Weapon":
                dist = kill_distance(kill, played.spots[id(kill)].get(killer))
                if dist is not None:
                    self.add("kill_dist_mean", dist, 1.0)
        return first

    def _add_buy(self, n: int, side: str | None, econ: dict[str, Any]) -> None:
        weapon_id = str(econ.get("weapon") or "")
        weapon = self.name_of(weapon_id) if weapon_id else ""
        if weapon is None:
            self.unresolved += 1
        elif weapon:
            self.carried[weapon] += 1
        # Credits reset in overtime, so its buys belong to no family.
        if n >= OVERTIME:
            return
        loadout = number(econ.get("loadoutValue"))
        spent = number(econ.get("spent"))
        option = weapon_option(weapon)
        shield = f"shield_{shield_name(str(econ.get('armor') or '').lower())}"
        for kind in self._kinds(n, loadout, econ):
            fam = self.buys[kind]
            fam["rounds"] += 1
            fam["spent"] += spent if math.isfinite(spent) else 0.0
            fam[option] = fam.get(option, 0.0) + 1
            fam[shield] = fam.get(shield, 0.0) + 1
        if n - 1 in PISTOL_ROUNDS and self.won_pistol is not None and econ:
            self._add_second(side, option, forced=forced_buy(loadout, weapon))

    def _kinds(self, n: int, loadout: float, econ: dict[str, Any]) -> list[str]:
        """Return the buy families of a round, of which the pistol ones need no gear value."""
        low, full = norms()["loadout_bands"]["low"], norms()["loadout_bands"]["full"]
        kinds = []
        if n in PISTOL_ROUNDS:
            kinds.append("pistol")
        elif math.isfinite(loadout):
            kinds.append("low" if loadout < low else "mid" if loadout < full else "full")
        if n - 1 in PISTOL_ROUNDS and self.won_pistol is False:
            kinds.append("after_lost_pistol")
            if econ:
                # Peers were measured by gear alone, so this stays the gear share.
                self.add("force_rate", float(loadout >= low), 1.0)
        return kinds

    def _add_second(self, side: str | None, option: str, *, forced: bool | None) -> None:
        if self.won_pistol:
            self.second["bonus"][option] += 1
            if side:
                self.second[f"bonus|{side}"][option] += 1
            return
        if forced is not None:
            self.second["lost"]["forced" if forced else "saved"] += 1
        if forced:
            self.second["forced"][option] += 1


def match_reads(
    md: dict[str, Any],
    puuid: str,
    *,
    weapon_name: Callable[[str], str | None] | None = None,
    places: Places | None = None,
    map_name: Callable[[str], str | None] | None = None,
) -> dict[str, Any] | None:
    """One player's reads from one match detail, as sums with their denominators."""
    md, _ = cleaned(md)
    info = md.get("matchInfo")
    if not isinstance(info, dict):
        return None
    players = [p for p in md.get("players") or [] if isinstance(p, dict) and p.get("subject")]
    rounds = [r for r in md.get("roundResults") or [] if isinstance(r, dict)]
    if len(players) != 10 or not rounds or str(info.get("queueID") or "") != "competitive":
        return None
    me = next((p for p in players if p.get("subject") == puuid), None)
    if me is None:
        return None
    teams = {str(p["subject"]): str(p.get("teamId") or "") for p in players}
    map_id = str(info.get("mapId") or "")
    reader = _Reader(puuid, teams, weapon_name or valapi.weapon_name, places or places_for(map_id))
    for played in rounds_of(md):
        reader.read(played)
    if total := sum(reader.hits.values()):
        reader.add("hs_pct", float(reader.hits["headshots"]), float(total))
    played_rounds = len(rounds) + int(md.get("_uneven") or 0)
    casts = (me.get("stats") or {}).get("abilityCasts")
    if reader.rounds > 0 and played_rounds > 0 and isinstance(casts, dict):
        for read, rkey in CAST_SLOTS:
            val = casts.get(rkey)
            if isinstance(val, (int, float)) and not isinstance(val, bool) and val >= 0:
                reader.add(read, float(val), float(played_rounds))
    party = me.get("partyId")
    parties = Counter(str(p.get("partyId")) for p in players if p.get("partyId"))
    return {
        "match_id": str(info.get("matchId") or ""),
        "map": str((map_name or valapi.map_by_url)(map_id) or ""),
        "agent": (resolve_agent(me.get("characterId")) or {}).get("name"),
        "tier": me.get("competitiveTier"),
        "party_size": parties[str(party)] if party else None,
        "rounds": reader.rounds,
        "carried": dict(reader.carried),
        "unresolved_weapons": reader.unresolved,
        "sums": reader.sums,
        "buys": reader.buys,
        "opening": {k: dict(v) for k, v in reader.second.items()},
        "positional": {
            s: {k: (sum(v) / len(v) if k.endswith("_rate") else median(v)) for k, v in figs.items()}
            for s, figs in reader.figures.items()
        },
        "positional_rounds": {
            s: {k: len(v) for k, v in figs.items()} for s, figs in reader.figures.items()
        },
    }


def _check_places() -> None:
    from unittest import mock

    bare = [{"mapUrl": "/Game/Maps/New/New", "callouts": []}]
    spot = {"superRegionName": "Attacker Side", "regionName": "Spawn", "location": {"x": 3, "y": 4}}
    full = [{**bare[0], "callouts": [spot]}]
    with mock.patch.object(valapi, "get", side_effect=[bare, bare, full, None]):
        path = "/Game/Maps/New/New"
        first, again, later, gone = (places_for(path) for _ in range(4))
    _PLACES.clear()
    check(first is again and first is not None and first.spawn["attack"] is None, "the same list")
    check(later is not None and later.to_spawn("attack", (0.0, 0.0)) == 5.0, "callouts came later")
    check(gone is None, "no list, no places")


def _check_rounds() -> None:
    hit = {"damage": 140, "receiver": "v"}
    md = {
        "players": [
            {"subject": "p", "characterId": "eb93336a-449b-9c1b-0a54-a891f7921d69"},
            {"subject": "v"},
            {"subject": "k", "characterId": "cc8b64c8-4b25-4ff9-6e7f-37b4da43d235"},
        ],
        "roundResults": [
            {
                "roundNum": 0,
                "playerStats": [
                    {
                        "subject": "k",
                        "damage": [hit, {"damage": 90, "receiver": "p"}],
                        "kills": [{"victim": "v"}],
                    },
                ],
            },
            {
                "roundNum": 1,
                "playerStats": [
                    {
                        "subject": "k",
                        "damage": [hit],
                        "kills": [
                            {"victim": "v", "killer": "k"},
                            {
                                "victim": "v",
                                "killer": "k",
                                "finishingDamage": {
                                    "damageType": "Ability",
                                    "damageItem": "Ultimate",
                                },
                            },
                        ],
                    },
                ],
            },
        ],
    }
    got = [r[5] for r in rounds_of(md)]
    check(got == [{"v": 140.0}, {}], got)
    named = [
        [k.get("finishingDamage") is not None for _, k in r[1] if id(k) in r[6]]
        for r in rounds_of(md)
    ]
    check(named == [[], [True]], named)


def _fixture(rounds: list[dict[str, Any]], *, stats_for: dict[int, set[str]] | None = None) -> Any:
    subjects = [f"p{i}" for i in range(10)]
    players = [
        {
            "subject": s,
            "teamId": "Red" if i < 5 else "Blue",
            "characterId": "add6443a-41bd-e414-f6ad-e58d267f4e95",
            "competitiveTier": 13,
            # Riot counts the vote that ended a drawn game as a round.
            "stats": {"roundsPlayed": len(rounds) + 1},
        }
        for i, s in enumerate(subjects)
    ]
    results = []
    for n, spec in enumerate(rounds):
        with_stats = set(subjects) if stats_for is None else stats_for.get(n, set(subjects))
        rows: dict[str, dict[str, Any]] = {
            s: {"subject": s, "kills": [], "economy": spec.get("economy", {}).get(s, {})}
            for s in subjects
            if s in with_stats
        }
        for kill in spec.get("kills", []):
            holder = kill["killer"] if kill["killer"] in rows else next(iter(rows), None)
            if holder:
                rows[holder]["kills"].append(kill)
        results.append(
            {
                "roundNum": n,
                "winningTeam": spec.get("winner", "Red"),
                "winningTeamRole": spec.get("role", "Attacker"),
                "playerStats": list(rows.values()),
                "firstBloodPlayer": spec.get("first_blood"),
            }
        )
    return {
        "matchInfo": {"matchId": "fixture", "queueID": "competitive", "mapId": "/Game/Maps/X"},
        "players": players,
        "roundResults": results,
    }


GUN_NAMES = {"gun-1": "Ghost", "gun-2": "Stinger", "gun-x": None}
SPAWN = {"superRegionName": "Attacker Side", "location": {"x": 0, "y": 0}}


def _read_of(md: Any) -> dict[str, Any]:
    reads = match_reads(
        md,
        "p0",
        weapon_name=GUN_NAMES.get,
        places=Places({"callouts": [SPAWN]}),
        map_name=lambda _: "Fixture",
    )
    return present(reads, "fixture")


def _check_reads() -> None:
    guns = {"finishingDamage": {"damageType": "Weapon"}}
    md = _fixture(
        [
            {
                "kills": [
                    {
                        "killer": "p5",
                        "victim": "p0",
                        "roundTime": 2000,
                        "victimLocation": {"x": 0, "y": 0},
                        "playerLocations": [{"subject": "p5", "location": {"x": 300, "y": 400}}],
                        **guns,
                    }
                ],
                "economy": {"p0": {"weapon": "gun-1", "loadoutValue": 800, "spent": 800}},
            },
            {
                "kills": [
                    {
                        "killer": "p5",
                        "victim": "p0",
                        "roundTime": 9000,
                        "victimLocation": {},
                        "playerLocations": [],
                        **guns,
                    }
                ],
            },
        ],
        stats_for={0: {f"p{i}" for i in range(10)}, 1: {f"p{i}" for i in range(1, 10)}},
    )
    fracture = Places(
        {
            "callouts": [
                {
                    "superRegionName": "Attacker Side",
                    "regionName": "Bridge",
                    "location": {"x": 9, "y": 9},
                },
                {
                    "superRegionName": "Attacker Side",
                    "regionName": "Spawn",
                    "location": {"x": 1, "y": 1},
                },
            ]
        }
    )
    check(fracture.spawn["attack"] == (1.0, 1.0), f"spawn picked by name: {fracture.spawn}")
    reads = _read_of(md)
    check(reads["map"] == "Fixture", "map lookup injected")
    check(reads["rounds"] == 1, "only the rounds with their stats count")
    check(reads["positional_rounds"]["attack"]["forward"] == 1, reads["positional_rounds"])
    check(reads["sums"]["open_all"] == [1.0, 1.0], reads["sums"].get("open_all"))
    check(reads["sums"]["death_t"] == [11000.0, 2.0], reads["sums"].get("death_t"))
    check(reads["positional"]["attack"]["open_rate"] == 1.0, reads["positional"])
    check(reads["positional"]["attack"]["open_death_rate"] == 1.0, "death counted without stats")
    check(reads["positional"]["attack"]["forward"] == 0.0, "victim location at the opening")
    check(
        reads["buys"]["pistol"]["ghost"] == 1 and reads["buys"]["pistol"]["rounds"] == 1,
        "pistol buy",
    )
    check(reads["unresolved_weapons"] == 0 and reads["carried"] == {"Ghost": 1}, "carried")
    md["roundResults"][0]["playerStats"][0]["economy"]["weapon"] = "gun-x"
    reads = _read_of(md)
    check(
        reads["unresolved_weapons"] == 1 and reads["buys"]["pistol"].get("unknown") == 1, "unknown"
    )
    check("none" not in reads["buys"]["pistol"], "no false no-gun")
    md["roundResults"][0]["playerStats"][0]["economy"] = {"weapon": "gun-1"}
    md["players"][0]["stats"]["abilityCasts"] = {
        "grenadeCasts": 2,
        "ability1Casts": 1,
        "ability2Casts": 4,
        "ultimateCasts": 0,
    }
    reads = _read_of(md)
    check(reads["buys"]["pistol"]["rounds"] == 1, "pistol without loadout value")
    check(reads["sums"]["casts_c"] == [2.0, 2.0], reads["sums"].get("casts_c"))
    check(reads["sums"]["casts_q"] == [1.0, 2.0], reads["sums"].get("casts_q"))
    check(reads["sums"]["casts_e"] == [4.0, 2.0], reads["sums"].get("casts_e"))
    check(reads["sums"]["casts_x"] == [0.0, 2.0], reads["sums"].get("casts_x"))


def _check_second_rounds() -> None:
    md = _fixture(
        [
            {"kills": [], "winner": "Blue"},
            {"kills": [], "economy": {"p0": {"weapon": "gun-1", "loadoutValue": 2500}}},
        ],
        stats_for={0: {f"p{i}" for i in range(1, 10)}, 1: {f"p{i}" for i in range(10)}},
    )
    reads = _read_of(md)
    check(reads["buys"]["after_lost_pistol"]["rounds"] == 1, "lost pistol known without stats")
    check(reads["sums"]["force_rate"] == [1.0, 1.0], reads["sums"].get("force_rate"))
    md = _fixture(
        [
            {"kills": [], "winner": "Red", "role": "Attacker"},
            {"kills": [], "economy": {"p0": {"weapon": "gun-1", "loadoutValue": 2500}}},
        ]
    )
    bonus = _read_of(md)["opening"]
    # Round 1 lost, round 13 dropped, and round 14 says nothing about a lost pistol.
    light = {"economy": {"p0": {"weapon": "gun-2", "loadoutValue": 1500}}}
    md = _fixture([{"winner": "Blue"}, light])
    lost = _read_of(md)
    check(lost["opening"]["lost"] == {"forced": 1}, "a Stinger and light armour is a force")
    check(lost["opening"]["forced"] == {"stinger": 1}, lost["opening"])
    check(lost["sums"]["force_rate"] == [0.0, 1.0], "peers' share is of 2,000 gear")
    md["roundResults"][1]["playerStats"][0]["economy"]["weapon"] = "gun-x"
    unsure = _read_of(md)["opening"]["lost"]
    check(not sum(unsure.values()), "a gun with no name is not a save")
    md["roundResults"][1]["roundNum"] = 13
    check(_read_of(md)["buys"]["after_lost_pistol"]["rounds"] == 0, "the pistol was dropped")
    md = _fixture([{"winner": ""}, light])
    check(_read_of(md)["buys"]["after_lost_pistol"]["rounds"] == 0, "nobody won the pistol")
    check(bonus["bonus|attack"] == {"ghost": 1} and not bonus["bonus|defense"], bonus)


def _self_check() -> None:
    check(match_reads({"matchInfo": {}, "players": [], "roundResults": []}, "a") is None, "empty")
    _check_places()
    _check_rounds()
    _check_reads()
    _check_second_rounds()
    print("match_reads self-check OK (positions, fights, buys, dropped pistols)")


if __name__ == "__main__":
    _self_check()
