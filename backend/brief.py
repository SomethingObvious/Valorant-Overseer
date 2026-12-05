# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The brief on each player: players in, lines out, each with the count behind it."""

from __future__ import annotations

import json
import math
from bisect import bisect_right
from collections import Counter, defaultdict
from functools import cache
from itertools import pairwise
from pathlib import Path
from statistics import NormalDist, median
from typing import TYPE_CHECKING, Any

import overseerlog
import valapi
from agents import UUID_TO_NAME, resolve_agent
from common.check import check, present
from rounds import FORCE_VALUE

if TYPE_CHECKING:
    from collections.abc import Callable

LOG = overseerlog.get_logger("brief")
NORMS_PATH = Path(__file__).resolve().parent / "norms.json"
SHIELDS_PATH = Path(__file__).resolve().parent / "shields.json"
SPAWNS_PATH = Path(__file__).resolve().parent / "spawns.json"
# A match detail numbers its rounds from 0.
PISTOLS = (0, 12)
OVERTIME = 24
TRADE_MS = 5000
SIDES = ("attack", "defense")
KINDS = ("pistol", "after_lost_pistol", "low", "mid", "full")
# The buy families are by the equipment value Riot recorded for the round,
# which is what they held, not what they could have afforded.
KIND_WORDS = {
    "pistol": "pistol rounds",
    "after_lost_pistol": "rounds after pistol loss",
    "low": "rounds with under 2,000 gear",
    "mid": "rounds with 2,000-3,899 gear",
    "full": "rounds with 3,900+ gear",
}
POSITIONAL = ("open_rate", "open_kill_rate", "open_death_rate", "forward", "separation")
MIN_BUY_ROUNDS = 4
MIN_NOW_ROUNDS = 6
ROUND_KINDS = ("pistol", "after_lost_pistol")
OTHER_ROUND = "other"
READY20_MATCHES = 15
SIDE_OF = {"plant_rate": "attack"}
SUGGESTS = {
    ("open_all", 1): ("Stay close to trade.", "Set up a trade for the opening."),
    ("open_all", -1): ("Agree who takes first contact.", "Watch for another opener."),
    ("first_lethal_attack", -1): ("Be ready to trade early.", "Be ready for early contact."),
    ("first_lethal_attack", 1): (
        "Check their timing before you exec.",
        "Don't rule out a late fight.",
    ),
    ("first_lethal_defense", -1): (
        "Be ready to trade their early fight.",
        "Be ready for an early fight on defense.",
    ),
    ("first_lethal_defense", 1): (
        "Agree the hold before the round.",
        "Don't rule out a late fight.",
    ),
    ("kill_dist_mean", 1): (
        "Plan the long-angle hold together.",
        "Use utility before a long peek.",
    ),
    ("kill_dist_mean", -1): ("Plan the close-angle hold together.", "Clear close corners."),
    ("separation", 1): ("Check the split before you exec.", "Keep flank coverage."),
    ("separation", -1): ("Set up the trade together.", "Be ready for a second player."),
    ("plant_rate", 1): ("Offer them spike.", "Watch for their plant."),
    ("plant_rate", -1): ("Agree who plants.", ""),
    ("force_rate", 1): ("Agree the buy first.", "Don't assume an eco."),
    ("force_rate", -1): ("Agree the buy first.", ""),
    ("carry|sniper", 1): ("Ask about a sniper drop.", "Smoke or flash before peeking long."),
    ("carry|shotgun", 1): ("Plan a close hold together.", "Clear corners from range."),
    ("carry|machine gun", 1): ("Discuss a spam angle.", "Watch for spam through smokes."),
}

_NORMS: dict[str, Any] = {}


def norms() -> dict[str, Any]:
    """Return the shipped norms, read once."""
    if not _NORMS:
        _NORMS.update(json.loads(NORMS_PATH.read_text(encoding="utf-8")))
    return _NORMS


_SHIELDS: dict[str, Any] = {}


def shields() -> dict[str, Any]:
    """Return the shipped shield values, read once, or nothing when the file is missing."""
    if not _SHIELDS:
        try:
            _SHIELDS.update(json.loads(SHIELDS_PATH.read_text(encoding="utf-8")))
        except (OSError, ValueError):
            LOG.warning("no shield values in %s", SHIELDS_PATH.name)
    return _SHIELDS


_SPAWNS: dict[str, list[float]] = {}


def spawns() -> dict[str, list[float]]:
    """Return where each team spawns, by map, team and half, read once."""
    if not _SPAWNS:
        try:
            _SPAWNS.update(json.loads(SPAWNS_PATH.read_text(encoding="utf-8")))
        except (OSError, ValueError):
            LOG.warning("no spawns in %s", SPAWNS_PATH.name)
    return _SPAWNS


def band(tier: float | None) -> str | None:
    """Return the rank band a tier falls in."""
    if tier is None or not tier > 0:
        return None
    whole = math.floor(tier + 0.5)
    for lo, hi, name in norms()["bands"]:
        if lo <= whole <= hi:
            return str(name)
    return None


def _number(value: Any) -> float:
    try:
        number = float(value)
    except (TypeError, ValueError, OverflowError):
        return math.nan
    return number if math.isfinite(number) else math.nan


def _xy(location: Any) -> tuple[float, float] | None:
    if not isinstance(location, dict):
        return None
    x, y = _number(location.get("x")), _number(location.get("y"))
    return (x, y) if math.isfinite(x) and math.isfinite(y) else None


def _side(team: str, rr: dict[str, Any]) -> str | None:
    winner, role = rr.get("winningTeam"), rr.get("winningTeamRole")
    if not winner or role not in ("Attacker", "Defender"):
        return None
    if team == winner:
        return "attack" if role == "Attacker" else "defense"
    return "defense" if role == "Attacker" else "attack"


def _enemy(kill: dict[str, Any], teams: dict[str, str]) -> bool:
    killer_team = teams.get(str(kill.get("killer") or ""))
    victim_team = teams.get(str(kill.get("victim") or ""))
    return bool(killer_team and victim_team and killer_team != victim_team)


def _listed(kill: dict[str, Any]) -> dict[str, tuple[float, float]]:
    out: dict[str, tuple[float, float]] = {}
    for loc in kill.get("playerLocations") or []:
        if not isinstance(loc, dict):
            continue
        at = _xy(loc.get("location"))
        sub = str(loc.get("subject") or "")
        if sub and at is not None:
            out[sub] = at
    return out


def _distance(kill: dict[str, Any], at: tuple[float, float] | None) -> float | None:
    to = _xy(kill.get("victimLocation"))
    if at is None or to is None:
        return None
    distance = math.hypot(at[0] - to[0], at[1] - to[1])
    return distance if math.isfinite(distance) else None


def _round_kills(rr: dict[str, Any]) -> list[tuple[float, dict[str, Any]]]:
    raw = [
        kill
        for stats in rr.get("playerStats") or []
        for kill in (stats or {}).get("kills") or []
        if isinstance(kill, dict) and kill.get("victim")
    ]
    offsets = [
        _number(kill.get("gameTime")) - _number(kill.get("roundTime"))
        for kill in raw
        if math.isfinite(_number(kill.get("gameTime")))
        and math.isfinite(_number(kill.get("roundTime")))
    ]
    offset = median(offsets) if offsets else math.nan

    def clock(kill: dict[str, Any]) -> float:
        when = _number(kill.get("roundTime"))
        if math.isfinite(when):
            return when
        game = _number(kill.get("gameTime"))
        return game - offset if math.isfinite(game) and math.isfinite(offset) else math.inf

    return sorted(((clock(kill), kill) for kill in raw), key=lambda item: item[0])


def _opening(
    rr: dict[str, Any], kills: list[tuple[float, dict[str, Any]]], teams: dict[str, str]
) -> dict[str, Any] | None:
    enemy = [(when, kill) for when, kill in kills if _enemy(kill, teams)]
    if not enemy:
        return None
    if all(math.isfinite(when) for when, _ in enemy):
        return enemy[0][1]
    named = [kill for _, kill in enemy if kill.get("killer") == rr.get("firstBloodPlayer")]
    return named[0] if len(named) == 1 else None


Round = tuple[
    dict[str, Any],
    list[tuple[float, dict[str, Any]]],
    dict[int, dict[str, tuple[float, float]]],
    dict[str, Any] | None,
    dict[str, dict[str, Any]],
    dict[str, float],
    set[int],
]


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


def rounds_of(md: dict[str, Any]) -> list[Round]:
    """Each round in order with its kills, spots, opening, stats and damage taken.

    The match is read once and kept on the cleaned match, so every player's
    reads from it share the work. Spots are keyed by the kill's id, and the
    damage each player took counts overkill, as Riot does. It is left out for
    anyone killed twice in the round, after a revive, and for the agents whose
    kits heal, revive or soak damage. The last part names the kills, by id,
    that no shield could have changed.
    """
    if "_rounds" not in md:
        players = [p for p in md.get("players") or [] if isinstance(p, dict) and p.get("subject")]
        teams = {str(p["subject"]): str(p.get("teamId") or "") for p in players}
        agent = {
            str(p["subject"]): UUID_TO_NAME.get(str(p.get("characterId") or "").lower())
            for p in players
        }
        lives = {who for who, name in agent.items() if name in NO_DAMAGE_TEST}
        out: list[Round] = []
        for rr in sorted(
            (r for r in md.get("roundResults") or [] if isinstance(r, dict)),
            key=lambda r: int(r.get("roundNum") or 0),
        ):
            kills = _round_kills(rr)
            stats: dict[str, dict[str, Any]] = {}
            hurt: dict[str, float] = defaultdict(float)
            for ps in rr.get("playerStats") or []:
                if isinstance(ps, dict):
                    stats.setdefault(str(ps.get("subject") or ""), ps)
                    for d in ps.get("damage") or []:
                        if isinstance(d, dict) and math.isfinite(_number(d.get("damage"))):
                            hurt[str(d.get("receiver") or "")] += _number(d.get("damage"))
            twice = Counter(str(kill["victim"]) for _, kill in kills)
            kept = {w: d for w, d in hurt.items() if w not in lives and twice[w] < 2}
            spots = {id(kill): _listed(kill) for _, kill in kills}
            past = {
                id(kill)
                for _, kill in kills
                if (
                    agent.get(str(kill.get("killer") or "")),
                    (kill.get("finishingDamage") or {}).get("damageItem"),
                )
                in PAST_ANY_SHIELD
            }
            out.append((rr, kills, spots, _opening(rr, kills, teams), stats, kept, past))
        md["_rounds"] = out
    return md["_rounds"]


def _shield_margin(
    add: Callable[[str, float, float], None],
    kill: dict[str, Any],
    *,
    victim: str,
    puuid: str,
    by_player: dict[str, dict[str, Any]],
    hurt: dict[str, float],
    gun: str = "",
) -> None:
    """Count whether a gun or ability kill's hits fit inside a bigger shield's margin.

    A light or regen death under 150 damage taken, or a bare one under 125,
    is a death the next shield up would have lived through, for those hits.
    A death on less damage than the shield needs is missing some, to decay or
    a fall, and says nothing either way. A killer's count is kept again by
    the buy their gun belongs to, since one player's pistol and rifle land
    different hits.
    """
    if (kill.get("finishingDamage") or {}).get("damageType") not in ("Weapon", "Ability"):
        return
    econ = (by_player.get(victim) or {}).get("economy") or {}
    shield = _shield(str(econ.get("armor") or "").lower()) if econ else "unknown"
    if victim not in hurt:
        return
    taken = hurt[victim]
    whose = "death" if victim == puuid else "kill"
    buy = KILL_BUY.get(gun, KILL_BUY.get(GUN_CLASS.get(gun, ""))) if whose == "kill" else None
    names = [f"{{}}_margin_{whose}", *([f"{{}}_margin_kill_{buy}"] if buy else [])]
    if shield in ("light", "regen") and taken >= 125:
        for name in names:
            add(name.format("heavy"), float(taken < 150), 1.0)
    elif shield == "none" and taken >= 100:
        for name in names:
            add(name.format("light"), float(taken < 125), 1.0)


SHIELD_PRICE = {"none": 0, "light": 400, "regen": 650, "heavy": 1000}
GUN_CLASS = {
    "Vandal": "rifle",
    "Phantom": "rifle",
    "Bulldog": "burst rifle",
    "Guardian": "burst rifle",
    "Operator": "sniper",
    "Outlaw": "sniper",
    "Marshal": "sniper",
    "Spectre": "smg",
    "Stinger": "smg",
    "Judge": "shotgun",
    "Bucky": "shotgun",
    "Shorty": "shotgun",
    "Ares": "lmg",
    "Odin": "lmg",
    "Sheriff": "sheriff",
    "Ghost": "pistol",
    "Classic": "pistol",
    "Frenzy": "pistol",
    "Bandit": "pistol",
}
# The enemy buy a killer's gun belongs to. Shotguns are left out, since
# their pellets land unlike anything else bought beside them.
KILL_BUY = {
    "pistol": "eco",
    "sheriff": "eco",
    "smg": "half",
    "burst rifle": "half",
    "Marshal": "half",
    "rifle": "full",
    "lmg": "full",
    "Operator": "full",
    "Outlaw": "full",
}
# Guns held because nothing better was affordable. Advice is for what a
# player buys, so these never count as the gun they play.
SAVE_GUNS = frozenset({"pistol", "sheriff"})
GUN_WORD = {
    "rifle": "a rifle",
    "burst rifle": "a Bulldog or Guardian",
    "sniper": "a sniper",
    "smg": "an SMG",
    "shotgun": "a shotgun",
    "lmg": "an Odin or Ares",
    "sheriff": "a Sheriff",
    "pistol": "a pistol",
}
# How many kills of the usual share a player's own count is weighed against,
# so a handful of kills only nudges the advice.
SHIELD_PRIOR = 40.0


def _margin(lists: list[list[dict[str, Any]]], read: str, usual: float) -> tuple[float, int]:
    num = den = 0.0
    for reads in lists:
        for r in reads:
            pair = (r.get("sums") or {}).get(read) if isinstance(r, dict) else None
            if pair:
                num, den = num + float(pair[0]), den + float(pair[1])
    return (num + SHIELD_PRIOR * usual) / (den + SHIELD_PRIOR), int(den)


def _shield_worth(wins: list[float], heavy_x: float, light_x: float) -> dict[str, float]:
    light = wins[0] * light_x
    return {
        "none": 0.0,
        "light": light,
        "regen": light + wins[1] - wins[0],
        "heavy": light + (wins[2] - wins[0]) * heavy_x,
    }


def _price(shield: str, carry: dict[str, float]) -> float:
    # A shield that comes back free next round costs less than its sticker.
    return SHIELD_PRICE[shield] * (1 - float(carry.get(shield, 0.0)))


def _net(worth: dict[str, float], rate: float, carry: dict[str, float]) -> dict[str, float]:
    return {s: w - rate * _price(s, carry) / 1000 for s, w in worth.items()}


def _best_shield(worth: dict[str, float], rate: float, carry: dict[str, float]) -> str:
    net = _net(worth, rate, carry)
    return max(net, key=lambda s: net[s])


# Agents whose kits heal teammates. Heavy's worth against regen moves with
# the agent played and with a healer on either team, by the measured shifts
# in the shield table's "adjust".
HEALERS = frozenset({"Sage", "Skye", "Miks"})


# A ranked game runs about this many rounds, to put a share of a round in games.
GAME_ROUNDS = 22


def _every(share: float) -> str:
    games = 1 / (share * GAME_ROUNDS) if share > 0 else math.inf
    if games > 50:
        return "less than once in 50 games"
    return f"about every {max(round(games), 1)} games"


def shield_advice(
    own: list[dict[str, Any]],
    enemies: list[list[dict[str, Any]]],
    agent: str = "",
    *,
    allies: tuple[str, ...] = (),
    foes: tuple[str, ...] = (),
    money: float = 1.0,
    you: bool = True,
) -> dict[str, Any] | None:
    """Pick the shield to buy with each gun you play, for you against this team.

    With you False it is for a teammate, and the words say them and their.

    Shields are worth what they win in rounds, less their price at the going
    rate for credits. Heavy's edge over light is its 25 extra health, so it
    scales with how often kills land inside that margin: this team's kills,
    and your own deaths, against everyone's. A bare player's edge from light
    scales the same way. A shield's price is less the share of rounds it
    comes back free in the next, and the bars are what each one is worth
    after that price, in rounds per ten games. Money is the chance credits
    kept now get spent in a later round, so near the end of a half the price
    counts for less.
    """
    table = shields()
    wins_by = table.get("wins") or {}
    if not table or not own:
        return None
    rate = float(table["going_rate"]) * money
    carry = table.get("carry") or {}
    usual_h, usual_l = float(table["save_heavy"]), float(table["save_light"])
    you_h, you_n = _margin([own], "heavy_margin_death", usual_h)
    them_h, them_n = _margin(enemies, "heavy_margin_kill", usual_h)
    you_l, _ = _margin([own], "light_margin_death", usual_l)
    them_l, _ = _margin(enemies, "light_margin_kill", usual_l)
    by_buy_usual = table.get("save_by_buy") or {}
    adjust = table.get("adjust") or {}
    mine = float((adjust.get("agent") or {}).get(agent, 0.0))
    shift = mine
    for key, team in (("healer on your team", allies), ("healer on theirs", foes)):
        shift += float((adjust.get(key) or {}).get("yes" if HEALERS & set(team) else "no", 0.0))

    def scale(buy: str) -> tuple[float, float]:
        # An enemy's kills with this buy's guns, against everyone's with them,
        # leaning on their kills with every gun where they have few.
        usual = by_buy_usual.get(buy) or {}
        uh, ul = float(usual.get("heavy", usual_h)), float(usual.get("light", usual_l))
        bh = _margin(enemies, f"heavy_margin_kill_{buy}", them_h / usual_h * uh)[0]
        bl = _margin(enemies, f"light_margin_kill_{buy}", them_l / usual_l * ul)[0]
        return (
            math.sqrt(you_h / usual_h * bh / uh),
            math.sqrt(you_l / usual_l * bl / ul),
        )

    played: Counter[str] = Counter()
    for r in own:
        for gun, n in (r.get("carried") or {}).items():
            if GUN_CLASS.get(gun) and GUN_CLASS[gun] not in SAVE_GUNS:
                played[GUN_CLASS[gun]] += int(n)
    picks: list[tuple[str, dict[str, str]]] = []
    worth_full: dict[str, float] = {}
    for cls, _ in played.most_common(2):
        by_buy = {}
        for buy in ("full", "half", "eco"):
            wins = wins_by.get(f"{cls} vs {buy}") or wins_by.get(cls)
            if wins:
                worth = _shield_worth(wins, *scale(buy))
                worth["heavy"] += shift
                by_buy[buy] = _best_shield(worth, rate, carry)
                if buy == "full" and not picks:
                    worth_full = worth
        if "full" in by_buy:
            picks.append((cls, by_buy))
    if not picks:
        return None
    by_shield: dict[str, list[str]] = {}
    for cls, by_buy in picks:
        by_shield.setdefault(by_buy["full"], []).append(GUN_WORD[cls])
    headline = ", ".join(f"{shield} with {' or '.join(guns)}" for shield, guns in by_shield.items())
    cls, by_buy = picks[0]
    best = by_buy["full"]
    more, less = ("regen", "light") if best == "light" else ("heavy", "regen")
    gain = worth_full[more] - worth_full[less]
    kept = rate * (_price(more, carry) - _price(less, carry)) / 1000
    cost = SHIELD_PRICE[more] - SHIELD_PRICE[less]
    without = {**worth_full, "heavy": worth_full["heavy"] - mine}
    if money == 0:
        reason = "Credits don't carry past this round, so this is the shield that wins the most."
    elif mine < 0 and best == "regen" and _best_shield(without, rate, carry) == "heavy":
        reason = f"Playing {agent}, heavy has won fewer rounds than regen and costs {cost} more."
    elif best == "heavy":
        reason = (
            f"Heavy wins {'you' if you else 'them'} an extra round {_every(gain)}"
            " against this team,"
            f" and the {cost} it costs over regen is only worth a round {_every(kept)}."
        )
    elif gain <= 0:
        reason = (
            f"{more.capitalize()} wouldn't win you any more rounds here,"
            f" and {less} is {cost} cheaper."
        )
    else:
        reason = (
            f"{more.capitalize()} would win {'you' if you else 'them'} an extra round"
            f" {_every(gain)}"
            f" against this team, but the {cost} {'you' if you else 'they'} keep"
            f" is worth a round {_every(kept)}."
        )
    other = [
        f"Against {'an' if buy == 'eco' else 'a'} {buy} buy, {shield}."
        for buy, shield in by_buy.items()
        if buy != "full" and shield != by_buy["full"]
    ]
    evidence = f"{'Your' if you else 'Their'} deaths {you_h:.0%}"
    if them_n:
        evidence += f" · this team {them_h:.0%}"
    evidence += f" · usually {usual_h:.0%} · {you_n + them_n} kills read"
    net = _net(worth_full, rate, carry)
    return {
        "headline": headline[:1].upper() + headline[1:],
        "evidence": evidence,
        "suggest": " ".join([reason, *other]).strip(),
        "pick": best,
        "worth": [
            {"name": s, "rounds": round(net[s] * GAME_ROUNDS * 10, 1)}
            for s in ("light", "regen", "heavy")
        ],
    }


def _traded(kills: list[tuple[float, dict[str, Any]]], index: int, teams: dict[str, str]) -> bool:
    kill = kills[index][1]
    killer, victim = str(kill.get("killer") or ""), str(kill["victim"])
    when = _number(kill.get("roundTime"))
    if not math.isfinite(when) or killer not in teams or victim not in teams:
        return False
    for _, later in kills[index + 1 :]:
        t = _number(later.get("roundTime"))
        if str(later.get("victim")) == killer:
            return (
                math.isfinite(t)
                and t - when <= TRADE_MS
                and teams.get(str(later.get("killer") or "")) == teams[victim]
            )
        if math.isfinite(t) and t - when > TRADE_MS:
            break
    return False


class Places:
    """Riot's callouts for one map, for the distance from a side's spawn."""

    def __init__(self, entry: dict[str, Any]) -> None:
        """Index one map's callouts."""
        callouts = [
            (str(c.get("superRegionName") or ""), str(c.get("regionName") or ""), at)
            for c in entry.get("callouts") or []
            if isinstance(c, dict) and (at := _xy(c.get("location"))) is not None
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


_PLACES: dict[str, Places] = {}


def places_for(map_id: str) -> Places | None:
    """Return the callouts for a match's map path, from valorant-api, kept once read."""
    key = map_id.rstrip("/").lower()
    if key in _PLACES:
        return _PLACES[key]
    for entry in valapi.get("maps") or []:
        url = str(entry.get("mapUrl") or "").rstrip("/").lower()
        if url:
            _PLACES[url] = Places(entry)
    return _PLACES.get(key)


def _shield(armor: str) -> str:
    return str(norms()["shields"].get(armor, "unknown" if armor else "none"))


def _option(weapon: str | None) -> str:
    if weapon is None:
        return "unknown"
    if not weapon:
        return "none"
    return weapon.lower() if weapon in norms()["weapons"] else "other"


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
    half = 0 if n < 12 else 1 if n < OVERTIME else 2 + n % 2
    return f"{map_id}|{team}|{half}"


# Kill snapshots spanning this long with the player inside this distance mean
# they never moved, in Riot's map units (100 is about a metre).
STILL_MS, STILL_UNITS, SPAWN_UNITS = 20000, 100, 1000


def stood_still(rr: dict[str, Any], sub: str) -> tuple[float, float] | None:
    """Where a player stood all round, if every kill's snapshot has them in one spot."""
    seen = []
    for when, kill in _round_kills(rr):
        at = (
            _xy(kill.get("victimLocation")) if kill.get("victim") == sub else _listed(kill).get(sub)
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
    stats = [ps for ps in rr.get("playerStats") or [] if isinstance(ps, dict)]
    if any(ps.get("wasAfk") or ps.get("stayedInSpawn") for ps in stats):
        return True
    # Every kill lists where each living player stood, so somebody in none of
    # them who never killed or died was not in the game.
    snaps = [kill for _, kill in _round_kills(rr) if kill.get("playerLocations")]
    if len(snaps) >= 3:
        seen = set()
        for kill in snaps:
            seen |= set(_listed(kill)) | {
                str(kill.get("killer") or ""),
                str(kill.get("victim") or ""),
            }
        if set(teams) - seen:
            return True
    for ps in stats:
        sub = str(ps.get("subject") or "")
        spot = spawns().get(spawn_key(map_id, teams.get(sub, ""), rr))
        if not spot or any(
            _number(d.get("damage")) > 0 for d in ps.get("damage") or [] if isinstance(d, dict)
        ):
            continue
        still = stood_still(rr, sub)
        if still and math.dist(still, (spot[0], spot[1])) < SPAWN_UNITS:
            return True
    return False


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
    rounds = md.get("roundResults") or []
    filler = {
        i
        for i, r in enumerate(rounds)
        if isinstance(r, dict) and r.get("roundResult") == "Surrendered" and not _round_kills(r)
    }
    teams = {
        str(p.get("subject")): str(p.get("teamId") or "")
        for p in md.get("players") or []
        if isinstance(p, dict)
    }
    map_id = str((md.get("matchInfo") or {}).get("mapId") or "")
    uneven = {
        i
        for i, r in enumerate(rounds)
        if i not in filler and isinstance(r, dict) and _uneven_round(r, teams, map_id)
    }
    md = _unknifed(md)
    rounds = md.get("roundResults") or []
    real = [r for i, r in enumerate(rounds) if i not in filler | uneven and isinstance(r, dict)]
    return {**md, "roundResults": real, "_filler": len(filler), "_uneven": len(uneven)}, len(filler)


def match_reads(
    md: dict[str, Any],
    puuid: str,
    *,
    weapon_name: Callable[[str], str | None] | None = None,
    places: Places | None = None,
    map_name: Callable[[str], str | None] | None = None,
) -> dict[str, Any] | None:
    """One player's reads from one match detail, as sums with their denominators."""
    md, filler = cleaned(md)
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
    team = teams[puuid]
    parties = Counter(str(p.get("partyId")) for p in players if p.get("partyId"))
    low, full = norms()["loadout_bands"]["low"], norms()["loadout_bands"]["full"]
    name_of = weapon_name or valapi.weapon_name
    if places is None:
        places = places_for(str(info.get("mapId") or ""))

    sums: dict[str, list[float]] = {}

    def add(name: str, num: float, den: float) -> None:
        cur = sums.setdefault(name, [0.0, 0.0])
        cur[0] += num
        cur[1] += den

    buys: dict[str, dict[str, float]] = {k: {"rounds": 0.0, "spent": 0.0} for k in KINDS}
    second: dict[str, Counter[str]] = {
        k: Counter() for k in ("bonus", "forced", *(f"bonus|{side}" for side in SIDES))
    }
    pos: dict[str, dict[str, list[float]]] = {s: {} for s in SIDES}
    lost_pistol = False
    pistol_known = False
    carried: Counter[str] = Counter()
    unresolved = 0
    rounds_seen = 0
    shots: list[dict[str, int]] = []
    for rr, kills, spots, opening, by_player, hurt, past in rounds_of(md):
        n = int(rr.get("roundNum") or 0)
        stats = by_player.get(puuid)
        side = _side(team, rr)
        winner = str(rr.get("winningTeam") or "")
        opened = bool(opening and puuid in (opening.get("killer"), opening.get("victim")))

        if side:
            figs = pos[side]
            figs.setdefault("open_rate", []).append(float(opened))
            figs.setdefault("open_kill_rate", []).append(
                float(bool(opening and opening.get("killer") == puuid))
            )
            figs.setdefault("open_death_rate", []).append(
                float(bool(opening and opening.get("victim") == puuid))
            )
            if opening is not None and places is not None:
                # Where they stood at the opening kill: listed among the
                # living, or as the victim, whose spot Riot writes apart.
                at = spots[id(opening)].get(puuid)
                if at is None and opening.get("victim") == puuid:
                    at = _xy(opening.get("victimLocation"))
                far = places.to_spawn(side, at) if at is not None else None
                if far is not None:
                    figs.setdefault("forward", []).append(far)
            seps = []
            for _, kill in kills:
                listed = spots[id(kill)]
                mine = listed.get(puuid)
                if mine is None:
                    continue
                mates = [
                    at
                    for sub, at in listed.items()
                    if sub != puuid and teams.get(sub) == team and at != mine
                ]
                if mates:
                    cx = sum(m[0] for m in mates) / len(mates)
                    cy = sum(m[1] for m in mates) / len(mates)
                    seps.append(math.hypot(cx - mine[0], cy - mine[1]))
            if seps:
                figs.setdefault("separation", []).append(sum(seps) / len(seps))

        first: float | None = None
        for index, (_, kill) in enumerate(kills):
            if not _enemy(kill, teams):
                continue
            killer, victim = str(kill.get("killer") or ""), str(kill["victim"])
            if puuid not in (killer, victim):
                continue
            when = _number(kill.get("roundTime"))
            if math.isfinite(when) and (first is None or when < first):
                first = when
            if id(kill) not in past:
                item = str((kill.get("finishingDamage") or {}).get("damageItem") or "")
                gun = name_of(item) if item else None
                _shield_margin(
                    add,
                    kill,
                    victim=victim,
                    puuid=puuid,
                    by_player=by_player,
                    hurt=hurt,
                    gun=gun or "",
                )
            if victim == puuid:
                if math.isfinite(when):
                    add("death_t", when, 1.0)
                    add("traded_death", float(_traded(kills, index, teams)), 1.0)
            elif (kill.get("finishingDamage") or {}).get("damageType") == "Weapon":
                dist = _distance(kill, spots[id(kill)].get(killer))
                if dist is not None:
                    add("kill_dist_mean", dist, 1.0)

        if n in PISTOLS:
            lost_pistol = team != winner
            pistol_known = bool(winner)
        if stats is None:
            continue
        rounds_seen += 1
        shots.extend(
            {k: int(entry.get(k) or 0) for k in ("headshots", "bodyshots", "legshots")}
            for entry in stats.get("damage") or []
            if isinstance(entry, dict)
        )
        add("open_all", float(opened), 1.0)
        if side and first is not None:
            add(f"first_lethal_{side}", first, 1.0)
        if side == "attack":
            add("plant_rate", float(rr.get("bombPlanter") == puuid), 1.0)

        econ = stats.get("economy") or {}
        weapon_id = str(econ.get("weapon") or "")
        weapon = name_of(weapon_id) if weapon_id else ""
        if weapon is None:
            unresolved += 1
        elif weapon:
            carried[weapon] += 1
        loadout = _number(econ.get("loadoutValue"))

        # The buy families, overtime left out as credits reset there. The
        # pistol and after-lost-pistol kinds need no equipment value.
        if n < OVERTIME:
            kinds = []
            if n in PISTOLS:
                kinds.append("pistol")
            elif math.isfinite(loadout):
                kinds.append("low" if loadout < low else "mid" if loadout < full else "full")
            if n - 1 in PISTOLS and lost_pistol:
                kinds.append("after_lost_pistol")
                if pistol_known and econ:
                    forced = math.isfinite(loadout) and loadout >= FORCE_VALUE
                    add("force_rate", float(forced), 1.0)
            spent = _number(econ.get("spent"))
            option = _option(weapon)
            shield = f"shield_{_shield(str(econ.get('armor') or '').lower())}"
            for kind in kinds:
                fam = buys[kind]
                fam["rounds"] += 1
                fam["spent"] += spent if math.isfinite(spent) else 0.0
                fam[option] = fam.get(option, 0.0) + 1
                fam[shield] = fam.get(shield, 0.0) + 1
            if n - 1 in PISTOLS and pistol_known and econ:
                if not lost_pistol:
                    second["bonus"][option] += 1
                    if side:
                        second[f"bonus|{side}"][option] += 1
                elif math.isfinite(loadout) and loadout >= FORCE_VALUE:
                    second["forced"][option] += 1

    heads = sum(hits["headshots"] for hits in shots)
    total = sum(hits["headshots"] + hits["bodyshots"] + hits["legshots"] for hits in shots)
    if total:
        add("hs_pct", float(heads), float(total))
    party = me.get("partyId")
    return {
        "match_id": str(info.get("matchId") or ""),
        "map": str((map_name or valapi.map_by_url)(str(info.get("mapId") or "")) or ""),
        "agent": UUID_TO_NAME.get(str(me.get("characterId") or "").lower()),
        "tier": me.get("competitiveTier"),
        "party_size": parties[str(party)] if party else None,
        "rounds": rounds_seen
        if filler or md.get("_uneven")
        else int((me.get("stats") or {}).get("roundsPlayed") or rounds_seen),
        "carried": dict(carried),
        "unresolved_weapons": unresolved,
        "sums": sums,
        "buys": buys,
        "opening": {k: dict(v) for k, v in second.items()},
        "positional": {
            s: {k: (sum(v) / len(v) if k.endswith("_rate") else median(v)) for k, v in figs.items()}
            for s, figs in pos.items()
        },
    }


def _cell(table: dict[str, Any], agent: str | None, band_name: str | None) -> dict[str, Any]:
    if agent and f"{agent}|{band_name}" in table:
        return dict(table[f"{agent}|{band_name}"])
    if band_name and f"*|{band_name}" in table:
        return dict(table[f"*|{band_name}"])
    return {}


def _flag(z: float, matches: int) -> bool:
    rule = norms()["flag"]
    return abs(z) >= max(float(rule["z"]), float(rule["se"]) / math.sqrt(matches))


def _ready(read: str, band_name: str | None, matches: int) -> bool:
    if not band_name:
        return False
    n = norms()
    if band_name in n["ready"].get(read, []):
        return True
    return matches >= READY20_MATCHES and band_name in n.get("ready20", {}).get(read, [])


def curve_for(read: str, band_name: str | None) -> dict[str, Any] | None:
    """Return the real distribution of peers' averages for a read, in the band or ladder-wide."""
    curves = norms().get("curves") or {}
    found = curves.get(f"{read}|{band_name}") or curves.get(f"{read}|*")
    return dict(found) if found else None


def percentile(z: float, read: str, band_name: str | None, matches: int) -> float:
    """Place a player among peers, as the share of peers whose mean sits below their mean z."""
    found = curve_for(read, band_name)
    if found:
        q = [float(v) for v in found["quantiles"]]
        if z <= q[0]:
            return 0.0
        if z >= q[-1]:
            return 1.0
        i = bisect_right(q, z)
        lo, hi = q[i - 1], q[i]
        frac = (z - lo) / (hi - lo) if hi > lo else 0.0
        return (i - 1 + frac) / (len(q) - 1)
    return 0.5 * (1 + math.erf(position(z, read, band_name, matches) / math.sqrt(2)))


def position(z: float, read: str, band_name: str | None, matches: int) -> float:
    """Place a player's mean z on the curve's scale."""
    found = curve_for(read, band_name)
    if found:
        return min(max(z, float(found["lo"])), float(found["hi"]))
    return z / _spread(read, band_name, matches)


def z_at(pct: float, read: str, band_name: str | None, matches: int) -> float:
    """Return the mean z of the peer at this percentile, the inverse of `percentile`."""
    found = curve_for(read, band_name)
    if found:
        q = [float(v) for v in found["quantiles"]]
        x = min(max(pct, 0.0), 1.0) * (len(q) - 1)
        i = min(int(x), len(q) - 2)
        return q[i] + (x - i) * (q[i + 1] - q[i])
    return NormalDist().inv_cdf(min(max(pct, 1e-6), 1 - 1e-6)) * _spread(read, band_name, matches)


def _spread(read: str, band_name: str | None, matches: int) -> float:
    r = float((norms().get("persistence") or {}).get(read, {}).get(band_name or "", 0.6))
    r = min(max(r, 0.2), 0.95)
    return math.sqrt(r + (1 - r) / max(1, matches))


@cache
def _shape(read: str, band_name: str | None) -> dict[str, Any]:
    found = curve_for(read, band_name)
    if not found:
        return {"curve": [], "lo": -2.6, "hi": 2.6}
    return {"curve": _smooth(found["density"]), "lo": float(found["lo"]), "hi": float(found["hi"])}


def _blur(bins: list[float], width: float, points: int) -> list[float]:
    last = len(bins) - 1
    out = []
    for j in range(points):
        x = j * last / (points - 1)
        out.append(sum(b * math.exp(-(((x - i) / width) ** 2) / 2) for i, b in enumerate(bins)))
    return out


def _one_hump(curve: list[float]) -> bool:
    top = curve.index(max(curve))
    return all(a <= b for a, b in pairwise(curve[: top + 1])) and all(
        a >= b for a, b in pairwise(curve[top:])
    )


def _smooth(density: list[float], points: int = 49) -> list[float]:
    bins = [max(0.0, float(v)) for v in density]
    if len(bins) < 2 or max(bins) <= 0:
        return bins
    width = 2.0
    curve = _blur(bins, width, points)
    while not _one_hump(curve) and width < 6:
        width += 0.5
        curve = _blur(bins, width, points)
    peak = max(curve)
    return [round(v / peak, 4) for v in curve]


def _key(read: str) -> str:
    return "carry" if read.startswith("carry_") else read.split("|", maxsplit=1)[0]


def _pair(
    r: dict[str, Any], read: str, weapons: dict[str, str]
) -> list[float] | tuple[float, float] | None:
    if read.startswith("carry_"):
        name = weapons.get(read[len("carry_") :])
        rounds = int(r.get("rounds") or 0)
        if not name or rounds <= 0:
            return None
        return (float((r.get("carried") or {}).get(name, 0)), float(rounds))
    pair = r["sums"].get(read)
    return list(pair) if pair else None


def _suggest(read: str, z: float, *, teammate: bool) -> str:
    key = _key(read)
    if key == "carry":
        key = f"carry|{SPECIAL.get(read[len('carry_') :], '')}"
    pair = SUGGESTS.get((key, 1 if z > 0 else -1))
    return (pair[0] if teammate else pair[1]) if pair else ""


def lines_for(
    puuid: str,
    reads: list[dict[str, Any]],
    map_name: str,
    *,
    teammate: bool,
    on_side: str | None = None,
    round_kind: str | None = None,
) -> list[dict[str, Any]]:
    """Every line the brief can say about one player from their matches, most telling first."""
    reads = [r for r in reads if r]
    n = norms()
    min_read = int(n["min_read"])
    if len(reads) < min_read:
        return []
    tiers = [float(r["tier"]) for r in reads if r.get("tier") is not None]
    band_name = band(median(tiers)) if tiers else None
    agents = Counter(str(r["agent"]) for r in reads if r.get("agent"))
    out: list[dict[str, Any]] = []
    matches = len(reads)
    who = "teammate" if teammate else "opponent"

    per_match: dict[str, dict[str, float]] = {}

    def line(kind: str, read: str, **fields: Any) -> None:
        out.append(
            {
                "puuid": puuid,
                "kind": kind,
                "read": read,
                "matches": matches,
                "band": band_name,
                "for": who,
                **fields,
            }
        )

    weapons = {w.lower(): str(w) for w in n["weapons"]}
    for read, words in n["words"].items():
        if read in POSITIONAL or read.startswith("at_plant"):
            continue
        zs: list[float] = []
        num = den = peer_num = peer_den = peer_sd = 0.0
        for r in reads:
            pair = _pair(r, read, weapons)
            if not pair or pair[1] <= 0:
                continue
            value = pair[0] / pair[1]
            num += pair[0]
            den += pair[1]
            stat = _cell(n["tendencies"], r.get("agent"), band(r.get("tier"))).get(read)
            if stat:
                zs.append((value - stat[0]) / stat[1])
                per_match.setdefault(read, {})[str(r.get("match_id"))] = zs[-1]
                peer_num += stat[0] * pair[1]
                peer_sd += stat[1] * pair[1]
                peer_den += pair[1]
        if den <= 0 or (read.startswith("carry_") and num <= 0):
            continue
        value = num / den
        count = int(den)
        if len(zs) < min_read or not _ready(read, band_name, len(zs)):
            line(
                "record",
                read,
                words=words,
                value=round(value, 4),
                count=count,
                contributing=len(zs),
                positive=sum(1 for v in zs if v > 0),
                persisted=_ready(read, band_name, len(zs)),
                text=_tendency_text(read, value, count, None, z=0.0, flag=False),
            )
            continue
        z = sum(zs) / len(zs)
        flag = _flag(z, len(zs))
        peer_mean = peer_num / peer_den
        ends = [
            _bounded(read, peer_mean + z_at(p, read, band_name, len(zs)) * peer_sd / peer_den)
            for p in LADDER_ENDS
        ]
        line(
            "tendency",
            read,
            words=words,
            value=round(value, 4),
            count=count,
            contributing=len(zs),
            positive=sum(1 for v in zs if v > 0),
            peers=round(peer_mean, 4),
            sd=round(peer_sd / peer_den, 4),
            ends=[round(v, 4) for v in ends],
            z=round(z, 2),
            pct=round(percentile(z, read, band_name, len(zs)), 3),
            pos=round(position(z, read, band_name, len(zs)), 3),
            flag=flag,
            persisted=True,
            suggest=_suggest(read, z, teammate=teammate) if flag else "",
            text=_tendency_text(read, value, count, peer_num / peer_den, z=z, flag=flag),
        )

    for side in SIDES:
        rows = [r for r in reads if r["positional"].get(side)]
        for fig in POSITIONAL:
            read = f"{fig}|{side}"
            zs, here = [], []
            for r in rows:
                value = r["positional"][side].get(fig)
                if value is None:
                    continue
                key = f"{r.get('map')}|{side}|{r.get('agent')}|{band(r.get('tier'))}"
                stat = n["positional"].get(key, {}).get(fig)
                if not stat:
                    continue
                z = (value - stat[0]) / stat[1]
                zs.append(z)
                per_match.setdefault(read, {})[str(r.get("match_id"))] = z
                if r.get("map") == map_name:
                    here.append(z)
            if len(zs) < min_read or not _ready(read, band_name, len(zs)):
                continue
            pooled = sum(zs) / len(zs)
            prior = n["pool_prior"].get(read)
            if prior is not None and here:
                weight = len(here) / (len(here) + float(prior))
                pooled = weight * (sum(here) / len(here)) + (1 - weight) * pooled
            flag = _flag(pooled, len(zs))
            more = "more" if pooled > 0 else "less"
            line(
                "positional",
                read,
                side=side,
                words=n["words"][fig],
                z=round(pooled, 2),
                pct=round(percentile(pooled, read, band_name, len(zs)), 3),
                pos=round(position(pooled, read, band_name, len(zs)), 3),
                count=len(zs),
                contributing=len(zs),
                positive=sum(1 for v in zs if v > 0),
                on_map=len(here),
                flag=flag,
                persisted=True,
                suggest=_suggest(fig, pooled, teammate=teammate) if flag else "",
                text=(
                    f"{side.capitalize()}: {LABELS[fig].format(side=side)}"
                    + (f" · {more} than peers" if flag else "")
                    + f" · {len(zs)} games · {len(here)} on {map_name}"
                ),
            )

    for axis, loads in AXES.items():
        per: dict[str, list[float]] = {}
        for read, sign in loads.items():
            for mid, z in per_match.get(read, {}).items():
                per.setdefault(mid, []).append(sign * z)
        scores = [sum(v) / len(v) for v in per.values()]
        if len(scores) < min_read:
            continue
        mean = sum(scores) / len(scores)
        above = sum(1 for v in scores if v > 0)
        # Without a curve of its own the axis borrows its first read's
        # persistence. The pace reads all sit near 0.72 at ten matches in
        # every band, so that is close enough.
        key = axis if curve_for(axis, band_name) else next(iter(loads))
        pct = percentile(mean, key, band_name, len(scores))
        pos = position(mean, key, band_name, len(scores))
        if abs(mean) < STYLE_Z:
            line(
                "style",
                axis,
                panel=False,
                words="",
                value=round(mean, 2),
                count=len(scores),
                contributing=len(scores),
                positive=above,
                pct=round(pct, 3),
                pos=round(pos, 3),
                persisted=True,
                text=f"{axis.capitalize()} score {mean:+.2f}, {pct:.0%} of peers below",
            )
            continue
        way = 1 if mean > 0 else -1
        line(
            "style",
            axis,
            panel=axis in PANEL_AXES,
            words=AXIS_WORDS[axis][way],
            pct=round(pct, 3),
            pos=round(pos, 3),
            value=round(mean, 2),
            count=len(scores),
            contributing=len(scores),
            positive=above,
            persisted=True,
            text=AXIS_WORDS[axis][way],
        )

    options = [*(w.lower() for w in n["weapons"]), "other", "none", "unknown"]
    shields = [f"shield_{s}" for s in n["shield_order"]]
    for kind in KINDS:
        rounds = sum(r["buys"][kind]["rounds"] for r in reads)
        if rounds < MIN_BUY_ROUNDS:
            continue
        counts: Counter[str] = Counter()
        spent = 0.0
        peer_sum: Counter[str] = Counter()
        peer_rounds = 0.0
        for r in reads:
            fam = r["buys"][kind]
            spent += fam["spent"]
            for opt, c in fam.items():
                if opt not in ("rounds", "spent"):
                    counts[opt] += int(c)
            peer = _cell(n["buys"], r.get("agent"), band(r.get("tier"))).get(kind)
            if peer and fam["rounds"]:
                peer_rounds += fam["rounds"]
                for opt in [*options, *shields, "spent"]:
                    peer_sum[opt] += float(peer.get(opt, 0.0)) * fam["rounds"]
        peers: dict[str, float] = (
            {opt: peer_sum[opt] / peer_rounds for opt in [*options, *shields, "spent"]}
            if peer_rounds
            else {}
        )
        known = [o for o in options if o != "unknown"]
        ranked = sorted((o for o in known if counts.get(o, 0)), key=lambda o: -counts[o])
        tied = [o for o in ranked if counts[o] == counts[ranked[0]]] if ranked else []
        top_w = ranked[0] if len(tied) == 1 else None
        second = None
        if top_w and len(ranked) > 1:
            lead, runner = counts[top_w] / rounds, counts[ranked[1]] / rounds
            if lead < SECOND_LEAD or runner >= lead - SECOND_GAP:
                second = ranked[1]
        top_s = max(shields, key=lambda s: counts.get(s, 0))
        armor_tied = [s for s in shields if counts.get(s, 0) == counts.get(top_s, 0)]
        expect = {
            "unknown": counts.get("unknown", 0),
            "weapon": top_w,
            "weapon_count": counts.get(top_w, 0) if top_w else 0,
            "tied": tied if len(tied) > 1 else [],
            "tie_count": counts[tied[0]] if len(tied) > 1 else 0,
            "second": second,
            "second_count": counts.get(second, 0) if second else 0,
            "shield": top_s[len("shield_") :],
            "shield_count": counts.get(top_s, 0),
            "shield_tied": (
                [a[len("shield_") :] for a in armor_tied] if len(armor_tied) > 1 else []
            ),
        }
        line(
            "buy",
            kind,
            words=KIND_WORDS[kind],
            count=int(rounds),
            contributing=sum(1 for r in reads if r["buys"][kind]["rounds"]),
            spent=round(spent / rounds),
            peers_spent=round(peers["spent"]) if peers else None,
            weapons=[
                {
                    "option": o,
                    "count": counts.get(o, 0),
                    "share": round(counts.get(o, 0) / rounds, 3),
                    "peers": round(peers[o], 3) if peers else None,
                }
                for o in options
                if counts.get(o, 0) or peers.get(o, 0.0) >= 0.02
            ],
            shields=[
                {
                    "option": s[len("shield_") :],
                    "count": counts.get(s, 0),
                    "share": round(counts.get(s, 0) / rounds, 3),
                    "peers": round(peers[s], 3) if peers else None,
                }
                for s in shields
                if counts.get(s, 0) or peers.get(s, 0.0) >= 0.02
            ],
            expect=expect,
            unknown_weapons=counts.get("unknown", 0),
            text=_buy_text(
                kind, int(rounds), counts, spent / rounds, expect, top_s=top_s, peers=peers
            ),
        )

    unresolved = sum(int(r.get("unresolved_weapons") or 0) for r in reads)
    rounds_all = sum(r["rounds"] for r in reads)
    carried: Counter[str] = Counter()
    for r in reads:
        carried.update(r["carried"])
    if rounds_all and carried:
        top = carried.most_common(3)
        line(
            "record",
            "carried",
            words="weapon recorded for the round, share of rounds",
            count=rounds_all,
            options=[{"option": w, "count": c, "share": round(c / rounds_all, 3)} for w, c in top],
            text="Recorded weapons: "
            + ", ".join(f"{_weapon_word(w.lower())} {c / rounds_all:.0%}" for w, c in top)
            + f" · {rounds_all} rounds"
            + (f" · weapon unknown in {unresolved} rounds" if unresolved else ""),
        )
    roles: Counter[str] = Counter()
    for name, c in agents.items():
        role = (resolve_agent(name) or {}).get("role")
        if role:
            roles[str(role)] += c
    if agents:
        line(
            "record",
            "agents",
            words="agents played, share of matches",
            count=matches,
            options=[
                {"option": a, "count": c, "share": round(c / matches, 3)}
                for a, c in agents.most_common()
            ],
            roles={k: round(v / matches, 3) for k, v in roles.items()},
            text="Recent agents: "
            + ", ".join(f"{a} {c}/{matches}" for a, c in agents.most_common()),
        )
    known = [r for r in reads if r.get("party_size") is not None]
    if known:
        in_party = sum(1 for r in known if int(r["party_size"]) > 1)
        line(
            "record",
            "party",
            words="in a party, share of matches",
            count=len(known),
            value=round(in_party / len(known), 3),
            text=f"Queued with others: {in_party}/{len(known)} games",
        )
    return _present(out, map_name, side=on_side, round_kind=round_kind)


AXES = {
    "pace": {
        "open_all": 1.0,
        "first_lethal_attack": -1.0,
        "first_lethal_defense": -1.0,
        "death_t": -1.0,
        "open_rate|attack": 1.0,
        "open_rate|defense": 1.0,
    },
    "spacing": {"separation|attack": 1.0, "separation|defense": 1.0},
}
STYLE_Z = 0.5
AXIS_WORDS = {
    "pace": {1: "Opening/pace score above peers", -1: "Opening/pace score below peers"},
    "spacing": {1: "Farther from team at kills", -1: "Closer to team at kills"},
}
PANEL_AXES = ("spacing",)

LABELS = {
    "open_all": "Opening kill/death involvement",
    "first_lethal_attack": "First kill/death on attack",
    "first_lethal_defense": "First kill/death on defense",
    "death_t": "Death timing",
    "kill_dist_mean": "Gun-kill range",
    "traded_death": "Deaths traded within 5s",
    "hs_pct": "Headshot % of hits",
    "plant_rate": "Spike plants",
    "force_rate": "2,000+ gear after pistol loss",
    "carry": "Rounds with {weapon}",
    "open_rate": "Opening kill/death on {side}",
    "open_kill_rate": "First bloods on {side}",
    "open_death_rate": "First deaths on {side}",
    "forward": "Distance from spawn at first blood on {side}",
    "separation": "Team spacing at kills on {side}",
}
KIND_SHORT = {
    "pistol": "Pistol",
    "after_lost_pistol": "After pistol loss",
    "low": "Gear <2,000",
    "mid": "Gear 2,000-3,899",
    "full": "Gear 3,900+",
}
# Where a shown equipment line says it applies: the equipment value Riot
# recorded for the round, which is what they held, never their credits,
# so the tiers are named by gear, never eco, half buy or full buy.
KIND_SHOWN = {
    "pistol": "on pistol",
    "after_lost_pistol": "after pistol loss",
    "low": "with under 2,000 gear",
    "mid": "with 2,000-3,899 gear",
    "full": "with 3,900+ gear",
}
_UNITS = {
    "death_t": "deaths",
    "traded_death": "deaths",
    "kill_dist_mean": "kills",
    "hs_pct": "hits",
    "plant_rate": "attack rounds",
    "force_rate": "rounds after a lost pistol",
}


PRIORITY = {
    "carry": 3,
    "open_all": 3,
    "first_lethal_attack": 3,
    "first_lethal_defense": 3,
    "open_rate": 3,
    "open_kill_rate": 3,
    "open_death_rate": 3,
    "forward": 2,
    "separation": 2,
    "plant_rate": 2,
    "force_rate": 1,
}
THEME = {
    "carry": "equipment",
    "open_all": "opening",
    "first_lethal_attack": "opening",
    "first_lethal_defense": "opening",
    "open_rate": "opening",
    "open_kill_rate": "opening",
    "open_death_rate": "opening",
    "forward": "forward",
    "separation": "spacing",
    "plant_rate": "spike",
    "force_rate": "buy",
}
SHOWN = {
    ("open_all", 1): "In the opening kill/death more often",
    ("open_all", -1): "In the opening kill/death less often",
    ("first_lethal_attack", -1): "Earlier first kill/death on attack",
    ("first_lethal_attack", 1): "Later first kill/death on attack",
    ("first_lethal_defense", -1): "Earlier first kill/death on defense",
    ("first_lethal_defense", 1): "Later first kill/death on defense",
    ("open_rate", 1): "Opening kill/death more often on {side}",
    ("open_rate", -1): "Opening kill/death less often on {side}",
    ("open_kill_rate", 1): "More first bloods on {side}",
    ("open_kill_rate", -1): "Fewer first bloods on {side}",
    ("open_death_rate", 1): "First death more often on {side}",
    ("open_death_rate", -1): "First death less often on {side}",
    ("forward", 1): "Farther from spawn at first blood on {side}",
    ("forward", -1): "Closer to spawn at first blood on {side}",
    ("separation", 1): "Farther from team at kills on {side}",
    ("separation", -1): "Closer to team at kills on {side}",
    ("plant_rate", 1): "Plants more often",
    ("plant_rate", -1): "Plants less often",
    ("force_rate", 1): "2,000+ gear after pistol loss more often",
    ("force_rate", -1): "2,000+ gear after pistol loss less often",
    ("carry", 1): "Carries {weapon} more often",
    ("death_t", -1): "Dies earlier in the round",
    ("death_t", 1): "Dies later in the round",
    ("kill_dist_mean", 1): "Gun kills from further than peers",
    ("kill_dist_mean", -1): "Gun kills from closer than peers",
}
SPECIAL = {
    "marshal": "sniper",
    "outlaw": "sniper",
    "operator": "sniper",
    "shorty": "shotgun",
    "bucky": "shotgun",
    "judge": "shotgun",
    "stinger": "SMG",
    "spectre": "SMG",
    "ares": "machine gun",
    "odin": "machine gun",
}
PISTOL_GUNS = ("classic", "shorty", "frenzy", "ghost", "bandit", "sheriff")
MAX_SHOWN = 2
MAJORITY = 0.6
CARRY_MIN_ROUNDS = 8
SECOND_LEAD, SECOND_GAP = 0.6, 0.15
BUY_ROUNDS, BUY_MATCHES, BUY_KNOWN = 10, 5, 0.9


def _read_side(read: str) -> str | None:
    if "|" in read:
        return read.split("|")[1]
    if read in SIDE_OF:
        return SIDE_OF[read]
    for side in SIDES:
        if read.endswith(f"_{side}"):
            return side
    return None


def _behaviour_pick(
    row: dict[str, Any], side: str | None, round_kind: str | None
) -> tuple[float, str] | None:
    if not row.get("flag") or not row.get("persisted"):
        return None
    z = float(row["z"])
    key = _key(row["read"])
    priority = PRIORITY.get(key, 0)
    if key == "force_rate" and round_kind == "after_lost_pistol":
        priority = 3
    n = int(row["contributing"])
    same = int(row.get("positive") or 0) if z > 0 else n - int(row.get("positive") or 0)
    if same < MAJORITY * n:
        return None
    if key == "carry":
        family = SPECIAL.get(row["read"][len("carry_") :])
        rounds = float(row["value"]) * int(row["count"])
        if z <= 0 or family in (None, "SMG") or rounds < CARRY_MIN_ROUNDS:
            return None
    own = _read_side(row["read"])
    if side and own and own != side:
        return None
    if key == "carry" and round_kind == "pistol":
        return None
    if priority < 2:
        return None
    bar = max(float(norms()["flag"]["z"]), float(norms()["flag"]["se"]) / math.sqrt(n))
    return 10 * priority + min(2.0, abs(z) / bar), THEME[key]


def _equipment_pick(
    row: dict[str, Any], round_kind: str | None
) -> tuple[float, dict[str, Any]] | None:
    rounds = int(row["count"])
    if round_kind and row["read"] in ROUND_KINDS and row["read"] != round_kind:
        return None
    bonus = 1 if round_kind and row["read"] == round_kind else 0
    known = 1 - int(row.get("unknown_weapons") or 0) / max(1, rounds)
    if rounds < BUY_ROUNDS or int(row["contributing"]) < BUY_MATCHES or known < BUY_KNOWN:
        return None
    kind = row["read"]
    band_name, matches = row.get("band"), int(row["contributing"])
    best: tuple[float, dict[str, Any]] | None = None
    for w in row["weapons"]:
        opt, share, peers, count = w["option"], float(w["share"]), w.get("peers"), int(w["count"])
        if peers is None or not _ready(f"{kind}_{opt}", band_name, matches):
            continue
        gap = (share - float(peers)) * 100
        family = SPECIAL.get(opt)
        if family == "SMG" and kind in ("low", "mid"):
            # An SMG with under 3,900 in equipment is the ordinary half buy.
            continue
        if family:
            ok = share >= 0.15 and count >= 5 and gap >= 10 and share >= 2 * float(peers)
            priority = 3
        elif opt in PISTOL_GUNS and kind in ("pistol", "after_lost_pistol"):
            ok = share >= 0.65 and count >= 8 and gap >= 20
            priority = 3 if kind == "after_lost_pistol" else 2
        else:
            continue
        if ok:
            score = 10 * min(3, priority + bonus) + min(2.0, gap / 10)
            if best is None or score > best[0]:
                best = (
                    score,
                    {"kind": "weapon", "option": opt, "count": count, "peers": float(peers)},
                )
    for s in row["shields"]:
        share, peers, count = float(s["share"]), s.get("peers"), int(s["count"])
        if peers is None or kind == "low":
            continue
        if not _ready(f"{kind}_shield_{s['option']}", band_name, matches):
            continue
        gap = (share - float(peers)) * 100
        if share >= 0.75 and gap >= 20:
            score = 10 * min(3, 2 + bonus) + min(2.0, gap / 10)
            if best is None or score > best[0]:
                best = (
                    score,
                    {
                        "kind": "shield",
                        "option": s["option"],
                        "count": count,
                        "peers": float(peers),
                    },
                )
    return best


def _select(
    rows: list[dict[str, Any]],
    map_name: str,
    side: str | None = None,
    round_kind: str | None = None,
) -> list[dict[str, Any]]:
    picks: list[tuple[float, str, dict[str, Any]]] = []
    for row in rows:
        row["show"] = row["kind"] == "style" and bool(row.get("panel"))
        row["now"] = (
            bool(round_kind)
            and row["kind"] == "buy"
            and row["read"] == round_kind
            and int(row["count"]) >= MIN_NOW_ROUNDS
        )
        if row["kind"] in ("tendency", "positional"):
            pick = _behaviour_pick(row, side, round_kind)
            if pick:
                score, theme = pick
                read = row["read"]
                key, own_side = _key(read), _read_side(read) or ""
                z = float(row["z"])
                row["shown"] = SHOWN[(key, 1 if z > 0 else -1)].format(
                    side=own_side, weapon=_weapon_word(read[len("carry_") :])
                )
                n, positive = int(row["contributing"]), int(row.get("positive") or 0)
                same = positive if z > 0 else n - positive
                way = "above" if z > 0 else "at or below"
                if row["kind"] == "tendency" and row.get("peers") is not None:
                    own = _figure(read, float(row["value"]))
                    theirs = _figure(read, float(row["peers"]))
                    figure = (
                        f"{own} vs peers' {theirs} · {row['count']} {_UNITS.get(read, 'rounds')}"
                    )
                else:
                    figure = f"{n} games · {row.get('on_map', 0)} on {map_name}"
                row["figure"] = figure
                row["shown_evidence"] = f"{figure} · {way} peers {same}/{n} games"
                picks.append((score, theme, row))
        elif row["kind"] == "buy":
            gear = _equipment_pick(row, round_kind)
            if gear:
                score, option = gear
                rounds = int(row["count"])
                if option["kind"] == "weapon":
                    what = _weapon_word(option["option"])
                else:
                    what = _shield_word("shield_" + option["option"]).capitalize()
                row["shown"] = f"{what} {KIND_SHOWN[row['read']]}"
                rate = f"{option['count'] / rounds:.0%}"
                row["shown_evidence"] = (
                    f"{option['count']}/{rounds} rounds ({rate}) · peers {option['peers']:.0%}"
                )
                row["figure"] = row["shown_evidence"]
                row["pick"] = option
                picks.append((score, "equipment", row))
    picks.sort(key=lambda pick: -pick[0])
    themes: set[str] = set()
    shown = 0
    for _, theme, row in picks:
        if shown >= MAX_SHOWN or theme in themes:
            continue
        themes.add(theme)
        row["show"] = True
        row["rank"] = shown
        shown += 1
    rows.sort(
        key=lambda row: (
            not row["show"],
            row["kind"] != "style",
            not row.get("flag", False),
            -float(row["strength"]),
        )
    )
    return rows


def _present(
    rows: list[dict[str, Any]],
    map_name: str,
    side: str | None = None,
    round_kind: str | None = None,
) -> list[dict[str, Any]]:
    for row in rows:
        kind, read = row["kind"], row["read"]
        z = float(row.get("z") or 0.0)
        row["strength"] = round(abs(z), 2)
        if kind == "tendency":
            row["headline"] = _label(read)
            unit = _UNITS.get(read, "rounds")
            peers = row.get("peers")
            row["evidence"] = (
                _figure(read, float(row["value"]))
                + (f" vs peers' {_figure(read, float(peers))}" if peers is not None else "")
                + f" · {row['count']} {unit}"
            )
            if row.get("ends"):
                row["low"], row["high"] = (_figure(read, v) for v in row["ends"])
                row["own"] = _figure(read, float(row["value"]))
        elif kind == "positional":
            row["headline"] = _label(read)
            row["evidence"] = f"{row['count']} games · {row['on_map']} on {map_name}"
        elif kind == "buy":
            expect, rounds = row["expect"], int(row["count"])
            row["headline"] = (
                f"{KIND_SHORT[read]}: {_gun_summary(expect, rounds)}"
                f" · {_armor_summary(expect, rounds)}"
            )
            peer = next(
                (w.get("peers") for w in row["weapons"] if w["option"] == expect.get("weapon")),
                None,
            )
            if expect.get("tied"):
                row["evidence"] = _tie_text(expect, rounds)
            else:
                row["evidence"] = (
                    (
                        f"{_weapon_word(expect['weapon'])}: peers {peer:.0%} · "
                        if peer is not None
                        else ""
                    )
                    + f"avg spend {row['spent']:,}"
                    + (f" vs {row['peers_spent']:,}" if row.get("peers_spent") else "")
                )
        elif kind == "style":
            mean, n, above = float(row["value"]), int(row["count"]), int(row["positive"])
            row["strength"] = round(abs(mean), 2)
            row["headline"] = str(row["words"])
            if mean > 0:
                row["evidence"] = f"above peers {above}/{n} games"
            else:
                row["evidence"] = f"at or below peers {n - above}/{n} games"
        elif read == "carried":
            row["headline"] = "Recorded weapons: " + ", ".join(
                f"{_weapon_word(o['option'].lower())} {o['share']:.0%}" for o in row["options"]
            )
            row["evidence"] = f"{row['count']} rounds"
        elif read == "agents":
            row["headline"] = "Recent agents: " + ", ".join(
                f"{o['option']} {o['count']}/{row['count']}" for o in row["options"]
            )
            row["evidence"] = ""
        elif read == "party":
            together = round(float(row["value"]) * row["count"])
            row["headline"] = f"Queued with others: {together}/{row['count']} games"
            row["evidence"] = ""
        else:
            row["headline"] = _label(read)
            unit = _UNITS.get(read, "rounds")
            row["evidence"] = f"{_figure(read, float(row['value']))} · {row['count']} {unit}"
        row["evidence"] = row["evidence"][:1].upper() + row["evidence"][1:]
    order = {"tendency": 0, "positional": 0, "style": 1, "buy": 2, "record": 3}
    rows.sort(
        key=lambda row: (
            not row.get("flag", False),
            order[row["kind"]],
            -float(row["strength"]),
            row["kind"] == "record" and row["read"] not in ("carried", "agents", "party"),
        )
    )
    return _select(rows, map_name, side, round_kind)


def _shield_word(option: str) -> str:
    kind = option[len("shield_") :]
    if kind == "none":
        return "no armor"
    return "armor unknown" if kind == "unknown" else f"{kind} armor"


def _weapon_word(option: str) -> str:
    if option == "none":
        return "no gun recorded"
    if option == "other":
        return "other weapon"
    if option == "unknown":
        return "weapon unknown"
    return "OP" if option == "operator" else option.capitalize()


def _label(read: str) -> str:
    key = _key(read)
    return LABELS.get(key, read).format(
        side=_read_side(read) or "", weapon=_weapon_word(read[len("carry_") :])
    )


def _gun_summary(expect: dict[str, Any], rounds: int) -> str:
    if expect.get("weapon"):
        text = f"{_weapon_word(expect['weapon'])} {expect['weapon_count']}/{rounds}"
        if expect.get("second"):
            text += f" · {_weapon_word(expect['second'])} {expect['second_count']}/{rounds}"
        return text
    if expect.get("tied"):
        names = ", ".join(_weapon_word(o) for o in expect["tied"])
        return f"gun tie: {names} {expect['tie_count']}/{rounds} each"
    return f"weapon unknown {expect.get('unknown', 0)}/{rounds}"


def _armor_summary(expect: dict[str, Any], rounds: int) -> str:
    if expect.get("shield_tied"):
        names = ", ".join("none" if a == "none" else a for a in expect["shield_tied"])
        return f"armor tie: {names} {expect['shield_count']}/{rounds} each"
    return f"{_shield_word('shield_' + expect['shield'])} {expect['shield_count']}/{rounds}"


def _tie_text(expect: dict[str, Any], rounds: int) -> str:
    names = ", ".join(_weapon_word(o) for o in expect["tied"])
    return f"Gun tie: {names} ({expect['tie_count']}/{rounds} each)"


def _buy_text(
    kind: str,
    rounds: int,
    counts: Counter[str],
    spent: float,
    expect: dict[str, Any],
    *,
    top_s: str,
    peers: dict[str, float],
) -> str:
    gun = _gun_summary(expect, rounds)
    top_w = expect.get("weapon")
    if top_w and peers:
        gun += f" ({_weapon_word(top_w)} peers {peers.get(top_w, 0.0):.0%})"
    unknown = counts.get("unknown", 0)
    if unknown and top_w:
        gun += f" · weapon unknown {unknown}/{rounds}"
    armor = _armor_summary(expect, rounds)
    if peers and not expect.get("shield_tied"):
        armor += f" (peers {peers.get(top_s, 0.0):.0%})"
    text = f"{KIND_SHORT[kind]}: {gun} · {armor} · avg spend {spent:,.0f}"
    if peers:
        text += f" (peers {peers['spent']:,.0f})"
    else:
        text += " · no rank-band comparison"
    return text


# The percentiles whose figures the ladder prints at its ends. The 0th and
# 100th are single outliers, so the ends say what the 1st and 99th average.
LADDER_ENDS = (0.01, 0.99)


def _bounded(read: str, value: float) -> float:
    value = max(value, 0.0)
    return value if read in _TIMED or read == "kill_dist_mean" else min(value, 1.0)


_TIMED = ("first_lethal_attack", "first_lethal_defense", "death_t")


def _figure(read: str, value: float) -> str:
    if read in _TIMED:
        return f"{value / 1000:.0f}s"
    if read == "kill_dist_mean":
        # The game measures in centimetres, as Unreal does.
        return f"{value / 100:.0f} m"
    return f"{value:.0%}"


def _curve_figures(row: dict[str, Any]) -> dict[str, str]:
    if row["kind"] != "tendency" or row.get("sd") is None or row.get("peers") is None:
        return {"low": "", "high": "", "own": ""}
    read, band_name = row["read"], row.get("band")
    shape = _shape(read, band_name)
    # A measured curve is drawn in mean z, a normal one in mean z over the spread.
    scale = 1.0 if shape["curve"] else _spread(read, band_name, int(row["contributing"]))
    peers, sd = float(row["peers"]), float(row["sd"])
    low, high = (
        _figure(read, _bounded(read, peers + end * scale * sd))
        for end in (shape["lo"], shape["hi"])
    )
    return {"low": low, "high": high, "own": _figure(read, float(row["value"]))}


def _tendency_text(
    read: str, value: float, count: int, peers: float | None, *, z: float, flag: bool
) -> str:
    unit = _UNITS.get(read, "rounds")
    text = f"{_label(read)}: {_figure(read, value)} · {count} {unit}"
    if peers is not None:
        text += f" · peers {_figure(read, peers)}"
    if flag:
        text += f" · {'more' if z > 0 else 'less'} than peers"
    return text


_SCORES: dict[str, dict[int, tuple[int, int]]] = {}
# The board numbers its rounds from 1.
PISTOL_ROUNDS = (1, 13)


def round_context(board: dict[str, Any]) -> tuple[int | None, str | None]:
    """Return the round coming and which team lost the pistol before it, ally or enemy, if any."""
    score = board.get("score") or {}
    n = score.get("round")
    if not isinstance(n, int) or n <= 0:
        return None, None
    ally, enemy = int(score.get("ally") or 0), int(score.get("enemy") or 0)
    seen = _SCORES.setdefault(str(board.get("matchId") or ""), {})
    seen[n] = (ally, enemy)
    if n - 1 == PISTOL_ROUNDS[0]:
        seen.setdefault(PISTOL_ROUNDS[0], (0, 0))
    if n - 1 not in PISTOL_ROUNDS:
        return n, None
    before = seen.get(n - 1, (0, 0) if n == 2 else None)
    if before is None:
        return n, None
    if ally > before[0]:
        return n, "enemy"
    if enemy > before[1]:
        return n, "ally"
    return n, None


MATCH_POINT = 12


def _streak(results: list[bool | None]) -> str:
    """Your team's last result and losing streak this half, as the shield table names it."""
    if not results:
        return "start"
    lost = 0
    for won in reversed(results):
        if won is None:
            return "?"
        if won or lost == 3:
            break
        lost += 1
    return f"L{lost}" if lost else "W"


# Modes with competitive's economy: halftime after 12, overtime after 24.
TWELVE_ROUND_HALVES = frozenset({"Competitive", "Unrated", "Premier"})
# Modes where you buy a shield each round. The Range comes through as a match too.
SHIELD_MODES = TWELVE_ROUND_HALVES | {"Swiftplay", "Custom"}


def money_carries(
    score: dict[str, Any], seen: dict[int, tuple[int, int]], mode: str = "Competitive"
) -> float:
    """Return what credits kept this round are worth, against the going rate.

    The shield table measured it at each score and losing streak, from how
    much more often teams that kept more won the match, put in rounds of this
    round by how much this round decides the match. The round before
    halftime, round 24 and every overtime round reset everyone's credits, so
    keeping is worth nothing there. A pistol round has nothing to measure it
    by and keeps the going rate, and so does any mode with another economy.
    """
    n = score.get("round")
    if not isinstance(n, int) or n <= 0 or mode not in TWELVE_ROUND_HALVES:
        return 1.0
    if n == PISTOL_ROUNDS[1] - 1 or n >= 2 * MATCH_POINT:
        return 0.0
    ally, enemy = int(score.get("ally") or 0), int(score.get("enemy") or 0)
    streak = _streak(_results(seen, n, "ally"))
    table = shields().get("money") or {}
    for key in (f"{ally}-{enemy}|{streak}", f"{ally}-{enemy}|?", f"{n}|{streak}", f"{n}|?"):
        if key in table:
            return float(table[key])
    return 1.0


def _results(seen: dict[int, tuple[int, int]], n: int, who: str) -> list[bool | None]:
    idx = 0 if who == "ally" else 1
    start = PISTOL_ROUNDS[1] if n >= PISTOL_ROUNDS[1] else PISTOL_ROUNDS[0]
    out: list[bool | None] = []
    for k in range(start, n):
        before, after = seen.get(k), seen.get(k + 1)
        out.append(None if before is None or after is None else after[idx] > before[idx])
    return out


def round_ctx(seen: dict[int, tuple[int, int]], n: int, who: str) -> str | None:
    """Name the round's economy context for a team."""
    if n in PISTOL_ROUNDS:
        return "pistol"
    results = _results(seen, n, who)
    if not results or results[-1] is None:
        return None
    last = "won" if results[-1] else "lost"
    if n - 1 in PISTOL_ROUNDS:
        return f"second|{last}"
    streak = 0
    for won in reversed(results):
        if won is not False:
            break
        streak += 1
    return f"later|{last}|{min(streak, STREAK_CAP)}"


def forecast(
    rows: list[dict[str, Any]], ctx: str | None, band_name: str | None
) -> dict[str, Any] | None:
    """Forecast the gun and armor for the round coming, from the context and their tiers."""
    n = norms()
    tiers = n.get("tiers") or {}
    if not ctx or ctx == "pistol":
        return None
    share = tiers.get(f"{band_name}|{ctx}") or tiers.get(f"*|{ctx}")
    if not share:
        return None
    prior = float(n.get("forecast_prior") or 4.0)
    guns: Counter[str] = Counter()
    armor: Counter[str] = Counter()
    own_rounds = 0
    for tier, p_tier in zip(TIERS, share, strict=True):
        row = next((r for r in rows if r["kind"] == "buy" and r["read"] == tier), None)
        if row is None or p_tier <= 0:
            continue
        count = int(row["count"])
        own_rounds += count
        for key, pool in (("weapons", guns), ("shields", armor)):
            for option in row[key]:
                peer = float(option.get("peers") or 0.0)
                pool[option["option"]] += (
                    p_tier * (int(option["count"]) + prior * peer) / (count + prior)
                )
    if own_rounds < FORECAST_ROUNDS or sum(guns.values()) <= 0:
        return None

    def ranked(pool: Counter[str]) -> list[tuple[str, float]]:
        total = sum(pool.values())
        return sorted(
            ((k, round(v / total, 3)) for k, v in pool.items() if k != "unknown"),
            key=lambda kv: -kv[1],
        )

    return {"ctx": ctx, "guns": ranked(guns), "armor": ranked(armor), "rounds": own_rounds}


def attach(board: dict[str, Any]) -> dict[str, Any]:
    """Compose every player's brief for this board, and drop the raw measurements."""
    map_name = str(board.get("map") or "")
    mine = str(board.get("selfTeam") or "")
    my_side = str(board.get("side") or "").lower() or None
    other_side = {"attack": "defense", "defense": "attack"}.get(my_side or "")
    n, pistol_lost_by = round_context(board)
    seen = _SCORES.get(str(board.get("matchId") or ""), {})
    against = [
        list(p.get("reads") or [])
        for p in board.get("players") or []
        if isinstance(p, dict) and mine and str(p.get("team") or "") not in ("", mine)
    ]
    for p in board.get("players") or []:
        if not isinstance(p, dict):
            continue
        reads = p.pop("reads", None) or []
        puuid = str(p.get("puuid") or "")
        teammate = bool(mine) and str(p.get("team") or "") == mine
        side = my_side if teammate else other_side
        round_kind = OTHER_ROUND if n else None
        if n in PISTOL_ROUNDS:
            round_kind = "pistol"
        elif pistol_lost_by and (pistol_lost_by == "ally") == teammate:
            round_kind = "after_lost_pistol"
        try:
            p["brief"] = (
                lines_for(
                    puuid, reads, map_name, teammate=teammate, on_side=side, round_kind=round_kind
                )
                if puuid
                else []
            )
            agents_row: dict[str, Any] = next(
                (row for row in p["brief"] if row["read"] == "agents"), {}
            )
            options = list(agents_row.get("options") or [])
            played = [str(o["option"]) for o in options]
            agent = str(p.get("agent") or "")
            on_agent = next((int(o["count"]) for o in options if o["option"] == agent), 0)
            total = int(agents_row.get("count") or 0)
            scope = ""
            if agent and total and on_agent < total:
                scope = f"{agent}: {on_agent}/{total} games"
            if not scope and len(played) > 1:
                scope = "Includes " + ", ".join(played[:3]) + ("…" if len(played) > 3 else "")
            counted = [r.get("agent") for r in reads if r]
            ctx = round_ctx(seen, n, "ally" if teammate else "enemy") if n else None
            band_name = next((row.get("band") for row in p["brief"]), None)
            likely = forecast(p["brief"], ctx, band_name)
            if likely is not None:
                p["brief"].append(_forecast_line(likely, puuid, len(counted), scope))
            p["tendencies"] = tendencies(
                p["brief"],
                is_self=bool(p.get("isSelf")),
                side=side,
                round_kind=round_kind,
                likely=likely,
                after_pistol=n is not None and n - 1 in PISTOL_ROUNDS,
                agent=agent,
                on_agent=sum(1 for a in counted if a == agent),
                agents_known=bool(counted) and all(counted),
                matches=len(counted),
            )
            # A pistol buy is a few hundred credits with no real shield choice in it.
            pistol = n in PISTOL_ROUNDS or (n is None and board.get("state") == "PREGAME")
            buying = (
                str(board.get("mode") or "Competitive") in SHIELD_MODES
                and board.get("map") != "The Range"
            )
            if (teammate or p.get("isSelf")) and buying and not pistol:
                teams = [
                    (str(q.get("team") or "") == mine, str(q.get("agent") or ""))
                    for q in board.get("players") or []
                    if isinstance(q, dict) and q is not p
                ]
                p["tendencies"]["shields"] = shield_advice(
                    reads,
                    against,
                    agent,
                    allies=tuple(a for ours, a in teams if ours),
                    foes=tuple(a for ours, a in teams if not ours),
                    money=money_carries(
                        board.get("score") or {}, seen, str(board.get("mode") or "Competitive")
                    ),
                    you=bool(p.get("isSelf")),
                )
            for row in p["brief"]:
                row["scope"] = scope
            p["autoTags"] = list(p.get("autoTags") or []) + card_tags(p["tendencies"])
            if not teammate and not p.get("isSelf"):
                stage = opening_stage(str(board.get("state") or ""), n, ctx)
                chip = opening_tag(reads, agent, stage, side) if stage else None
                if chip:
                    p["autoTags"].insert(0, chip)
        except Exception as e:
            LOG.warning("brief not composed for %s: %r", puuid[:8], e)
            p["brief"] = []
    return board


OPENING_MIN = 4
# A pistol leans on the agent they locked, since the kit decides the pistol:
# their other agents' pistol rounds count as this many rounds on it.
AGENT_PRIOR = 2.0
NO_PICK = ("none", "other", "unknown")
OPENING_KIND = "Likely Buy"


def opening_stage(state: str, n: int | None, ctx: str | None) -> str | None:
    """Return which opening round is coming: pistol, won, lost, or None past round two."""
    if n in PISTOL_ROUNDS or (n is None and state == "PREGAME"):
        return "pistol"
    if ctx in ("second|won", "second|lost"):
        return ctx.split("|")[1]
    return None


def _guns(table: dict[str, Any]) -> Counter[str]:
    return Counter(
        {
            str(o): float(c)
            for o, c in table.items()
            if o not in ("rounds", "spent", "unknown") and not str(o).startswith("shield_")
        }
    )


def _top(pool: Counter[str]) -> str | None:
    picks = [o for o, c in pool.most_common() if o not in NO_PICK and c > 0]
    return picks[0] if picks else None


def _next(pool: Counter[str], whole: float) -> str:
    picks = [o for o, c in pool.most_common() if o not in NO_PICK and c > 0]
    if len(picks) < 2 or whole <= 0:
        return ""
    return f"\nOtherwise {_weapon_word(picks[1])} {pool[picks[1]] / whole:.0%}"


def _of(pool: Counter[str], option: str) -> str:
    return f"{_weapon_word(option)} {round(pool[option])}/{round(sum(pool.values()))}"


def opening_tag(
    reads: list[Any], agent: str, stage: str, side: str | None = None
) -> dict[str, str] | None:
    """Return the likely buy for the round coming as a row tag, or None with too little history."""
    reads = [r for r in reads if isinstance(r, dict) and r.get("buys")]
    if stage == "pistol":
        on_agent: Counter[str] = Counter()
        every: Counter[str] = Counter()
        for r in reads:
            pool = _guns(r["buys"].get("pistol") or {})
            every.update(pool)
            if agent and r.get("agent") == agent:
                on_agent.update(pool)
        total = sum(every.values())
        if total < OPENING_MIN:
            return None
        here = sum(on_agent.values())
        if not here:
            # A new agent has no kit history, so their usual pistol is the
            # best guess there is.
            gun = _top(every)
            if gun is None:
                return None
            odds = every[gun] / total
            games = len(reads)
            said = [
                f"Not on {agent} in their last {games} games" if agent else "No agent picked yet",
                f"{_of(every, gun)} on every agent",
            ]
            then = _next(every, total)
        else:
            blend = Counter(
                {
                    o: on_agent[o] + AGENT_PRIOR * every[o] / total
                    for o in set(every) | set(on_agent)
                }
            )
            gun = _top(blend)
            if gun is None:
                return None
            odds = blend[gun] / (here + AGENT_PRIOR)
            said = [f"{_of(on_agent, gun)} on {agent}"]
            if here < total:
                said.append(f"{_of(every, _top(every) or gun)} on every agent")
            then = _next(blend, here + AGENT_PRIOR)
        return {
            "tag": f"{_weapon_word(gun)} {odds:.0%}",
            "why": " · ".join(said) + then,
            "means": "What they will likely hold this pistol round. Their pistol rounds on "
            "this agent count first, since the kit decides the pistol.",
            "kind": OPENING_KIND,
        }
    if stage == "won":
        pools: dict[str, Counter[str]] = {k: Counter() for k in ("", *SIDES)}
        for r in reads:
            opening = r.get("opening") or {}
            for k, pool in pools.items():
                pool.update(_guns(opening.get(f"bonus|{k}" if k else "bonus") or {}))
        this_side, that_side = {
            "attack": ("attack", "defense"),
            "defense": ("defense", "attack"),
        }.get(side or "", ("", ""))
        if sum(pools[this_side].values()) < OPENING_MIN:
            this_side = that_side = ""
        bonus = pools[this_side]
        gun = _top(bonus)
        if gun is None or sum(bonus.values()) < OPENING_MIN:
            return None
        said = [
            f"{_of(bonus, gun)} on {this_side} after a won pistol"
            if this_side
            else f"{_of(bonus, gun)} rounds after a won pistol"
        ]
        there = _top(pools[that_side]) if that_side else None
        if there:
            said.append(f"{_of(pools[that_side], there)} on {that_side}")
        return {
            "tag": f"{_weapon_word(gun)} {bonus[gun] / sum(bonus.values()):.0%}",
            "why": " · ".join(said) + _next(bonus, sum(bonus.values())),
            "means": "What they will likely buy now their team won the pistol, from their "
            "bonus rounds on this side.",
            "kind": OPENING_KIND,
        }
    forced: Counter[str] = Counter()
    did = chances = 0.0
    for r in reads:
        forced.update(_guns((r.get("opening") or {}).get("forced") or {}))
        num, den = (r.get("sums") or {}).get("force_rate") or (0.0, 0.0)
        did += num
        chances += den
    if chances < OPENING_MIN:
        return None
    gun = _top(forced)
    rate = did / chances
    record = f"Forced {round(did)} of {round(chances)} lost pistols"
    if rate < 0.5 or gun is None:
        return {
            "tag": f"Save {1 - rate:.0%}",
            "why": record + (f" · {_of(forced, gun)} when they did" if gun else ""),
            "means": "They usually save after losing the pistol.",
            "kind": OPENING_KIND,
        }
    return {
        "tag": f"Force {_weapon_word(gun)}",
        "why": f"{record} · {_of(forced, gun)} when they did" + _next(forced, sum(forced.values())),
        "means": "They usually force after losing the pistol, and this is what they force with.",
        "kind": OPENING_KIND,
    }


def card_tags(card: dict[str, Any]) -> list[dict[str, str]]:
    """Return a row tag for each strong read in a Tendencies section, once per word."""
    out: list[dict[str, str]] = []
    for found in [card.get("tag"), *(card.get("habits") or [])]:
        word = str((found or {}).get("word") or "")
        if word and all(t["tag"] != word for t in out):
            evidence = str(found.get("evidence") or "") if found else ""
            out.append({"tag": word, "why": evidence, "means": HABIT_TAG_MEANS, "kind": "Tendency"})
    return out


TIERS = ("low", "mid", "full")
STREAK_CAP = 3
FORECAST_ROUNDS = 10
CTX_WORDS = {
    "second|won": "after a won pistol",
    "second|lost": "after a lost pistol",
    "later|won|0": "after a won round",
    "later|lost|1": "after a lost round",
    "later|lost|2": "after two lost rounds",
    "later|lost|3": "after three or more lost rounds",
}
SECOND_ODDS = 0.15


def _forecast_line(likely: dict[str, Any], puuid: str, matches: int, scope: str) -> dict[str, Any]:
    guns = ", ".join(f"{_weapon_word(g)} {p:.0%}" for g, p in likely["guns"][:3])
    armor = ", ".join(f"{_shield_word('shield_' + a)} {p:.0%}" for a, p in likely["armor"][:2])
    text = (
        f"Forecast {CTX_WORDS.get(likely['ctx'], likely['ctx'])}: {guns} · {armor}"
        f" · from {likely['rounds']} rounds and the band's tier odds in this context;"
        " right in 48% of past rounds, 59% when the odds reach a half"
    )
    return {
        "puuid": puuid,
        "kind": "forecast",
        "read": likely["ctx"],
        "matches": matches,
        "headline": "Forecast",
        "evidence": guns,
        "text": text,
        "strength": 0.0,
        "show": False,
        "now": False,
        "flag": False,
        "scope": scope,
    }


def _forecast_block(likely: dict[str, Any]) -> dict[str, Any]:
    guns = likely["guns"]
    line = f"{_weapon_word(guns[0][0])} {guns[0][1]:.0%}"
    if len(guns) > 1 and guns[1][1] >= SECOND_ODDS:
        line += f" · {_weapon_word(guns[1][0])} {guns[1][1]:.0%}"
    armor = likely["armor"]
    arm = f"{ARMOR_WORD[armor[0][0]]} {armor[0][1]:.0%}" if armor else ""
    if len(armor) > 1 and armor[1][1] >= SECOND_ODDS:
        arm += f" · {ARMOR_WORD[armor[1][0]].lower()} {armor[1][1]:.0%}"
    return {
        "label": f"Likely this round · {CTX_WORDS.get(likely['ctx'], likely['ctx'])}",
        "guns": line,
        "armor": arm,
        "items": _gun_items([(g, f"{p:.0%}") for g, p in guns if p >= SECOND_ODDS] or guns[:1]),
    }


MAX_GUN_ICONS = 3


def _gun_items(pairs: list[tuple[str, Any]]) -> list[dict[str, str]]:
    out = []
    for option, value in pairs:
        if option in ("none", "other", "unknown"):
            continue
        name = next((w for w in norms()["weapons"] if w.lower() == option), option.capitalize())
        out.append({"name": name, "value": value if isinstance(value, str) else f"{value:.0%}"})
    return out[:MAX_GUN_ICONS]


HABIT_READS = (
    "open_all",
    "first_lethal_attack",
    "first_lethal_defense",
    "plant_rate",
    "separation",
    "open_kill_rate",
    "open_death_rate",
    "death_t",
    "kill_dist_mean",
)
MAX_HABITS = 3


PCT_WORDS = {
    "open_all": (
        "In the opening fight more than {p} of peers",
        "In the opening fight less than {p} of peers",
    ),
    "first_lethal_attack": (
        "Fights later on attack than {p} of peers",
        "Fights earlier on attack than {p} of peers",
    ),
    "first_lethal_defense": (
        "Fights later on defense than {p} of peers",
        "Fights earlier on defense than {p} of peers",
    ),
    "death_t": ("Dies later than {p} of peers", "Dies earlier than {p} of peers"),
    "plant_rate": ("Plants more than {p} of peers", "Plants less than {p} of peers"),
    "kill_dist_mean": (
        "Kills from further than {p} of peers",
        "Kills from closer than {p} of peers",
    ),
    "separation": (
        "Further from the team than {p} of peers on {side}",
        "Closer to the team than {p} of peers on {side}",
    ),
    "open_kill_rate": (
        "Takes first blood more than {p} of peers on {side}",
        "Takes first blood less than {p} of peers on {side}",
    ),
    "open_death_rate": (
        "Dies first more than {p} of peers on {side}",
        "Dies first less than {p} of peers on {side}",
    ),
}
TAG_HI, TAG_LO = 0.75, 0.25
HABIT_WORDS = {
    "open_all": (
        "Takes the first fight",
        "Stays out of the first fight",
        "Tends to take the first fight",
        "Tends to stay out of the first fight",
    ),
    "first_lethal_attack": (
        "Slow to engage on attack",
        "Fast to engage on attack",
        "Tends to engage late on attack",
        "Tends to engage early on attack",
    ),
    "first_lethal_defense": (
        "Holds and waits on defense",
        "Fights early on defense",
        "Tends to hold and wait on defense",
        "Tends to fight early on defense",
    ),
    "death_t": (
        "Stays alive late into rounds",
        "Dies early in rounds",
        "Tends to stay alive late into rounds",
        "Tends to die early in rounds",
    ),
    "plant_rate": (
        "Plants the spike",
        "Leaves planting to others",
        "Tends to plant the spike",
        "Tends to leave planting to others",
    ),
    "kill_dist_mean": (
        "Fights at long range",
        "Fights up close",
        "Tends to fight at long range",
        "Tends to fight up close",
    ),
    "separation": (
        "Plays apart from the team on {side}",
        "Sticks with the team on {side}",
        "Tends to play apart from the team on {side}",
        "Tends to stick with the team on {side}",
    ),
    "open_kill_rate": (
        "Gets first bloods on {side}",
        "Rarely gets first blood on {side}",
        "Tends to get first bloods on {side}",
        "Tends not to get first blood on {side}",
    ),
    "open_death_rate": (
        "Dies first on {side}",
        "Rarely dies first on {side}",
        "Tends to die first on {side}",
        "Tends not to die first on {side}",
    ),
}
HABIT_STRONG, HABIT_MILD = 0.75, 0.6
AXIS_ENDS = {
    "open_all": ("stays out", "takes fights"),
    "first_lethal_attack": ("early", "late"),
    "first_lethal_defense": ("early", "late"),
    "death_t": ("dies early", "dies late"),
    "plant_rate": ("plants less", "plants more"),
    "kill_dist_mean": ("close", "long range"),
    "separation": ("with team", "apart"),
    "open_kill_rate": ("fewer", "more first bloods"),
    "open_death_rate": ("fewer", "more first deaths"),
}
PACE_ENDS = ("passive", "aggressive")
HABIT_TAGS = {
    "pace": ("aggressive", "passive"),
    "open_all": ("fights first", "waits"),
    "first_lethal_attack": ("slow attack", "fast attack"),
    "first_lethal_defense": ("slow defense", "fast defense"),
    "death_t": ("dies late", "dies early"),
    "plant_rate": ("plants", "rarely plants"),
    "kill_dist_mean": ("long range", "close range"),
    "separation": ("plays apart", "plays close"),
    "open_kill_rate": ("first bloods", "few first bloods"),
    "open_death_rate": ("dies first", "rarely dies first"),
}
HABIT_TAG_MEANS = "Past three in four players on the same agent at the same rank."


def _ordinal(share: float) -> str:
    n = max(1, min(99, round(share * 100)))
    teens = range(10, 21)
    suffix = "th" if n % 100 in teens else {1: "st", 2: "nd", 3: "rd"}.get(n % 10, "th")
    return f"{n}{suffix}"


def _beyond(row: dict[str, Any]) -> float:
    pct = float(row.get("pct") or 0.5)
    return pct if float(row.get("z") or 0.0) > 0 else 1 - pct


def _habit_line(row: dict[str, Any], *, other: bool, is_self: bool) -> dict[str, Any]:
    read, key = row["read"], _key(row["read"])
    z = float(row.get("z") or 0.0)
    side = _read_side(read) or ""
    beyond = _beyond(row)
    share = f"{beyond:.0%}"
    n, positive = int(row["contributing"]), int(row.get("positive") or 0)
    same = positive if z > 0 else n - positive
    forms4 = HABIT_WORDS.get(key, (_label(read),) * 4)
    strong = beyond >= HABIT_STRONG
    words = forms4[(0 if strong else 2) + (0 if z > 0 else 1)].format(side=side)
    forms = PCT_WORDS.get(key)
    evidence = (
        forms[0 if z > 0 else 1].format(p=share, side=side)
        if forms
        else f"{share} of peers {'below' if z > 0 else 'above'}"
    )
    if row["kind"] == "tendency" and row.get("peers") is not None:
        evidence += (
            f" · {_figure(read, float(row['value']))} vs {_figure(read, float(row['peers']))}"
        )
    if row.get("flag"):
        evidence += f" · {same}/{n} games"
    suggest = str(row.get("suggest") or "") if row.get("flag") and not other and not is_self else ""
    return {
        "word": HABIT_TAGS.get(key, ("", ""))[0 if z > 0 else 1] if strong else "",
        "headline": words,
        "evidence": evidence,
        "suggest": suggest,
        **_curve_figures(row),
        "peers": "",
        "share": _ordinal(float(row.get("pct") or 0.5)),
        "pct": float(row.get("pct") or 0.5),
        "pos": float(row.get("pos") or 0.0),
        "left": AXIS_ENDS.get(key, ("below peers", "above peers"))[0],
        "right": AXIS_ENDS.get(key, ("below peers", "above peers"))[1],
        **_shape(read, row.get("band")),
    }


_FIRST_FIGHT = ("first_lethal_attack", "first_lethal_defense")


def _pace_figures(rows: list[dict[str, Any]], pace: dict[str, Any]) -> dict[str, str]:
    """Return how soon peers at a pace curve's two ends, and they, first fight in a round.

    Pace is a blend of reads with no unit of its own, and the time to a first
    kill or death is the part of it a player can picture.
    """
    sides = [
        r
        for r in rows
        if r["kind"] == "tendency" and r["read"] in _FIRST_FIGHT and r.get("sd") is not None
    ]
    if not sides:
        return {"low": "", "high": "", "own": "", "peers": ""}
    band_name, n = pace.get("band"), int(pace["count"])
    key = "pace" if curve_for("pace", band_name) else next(iter(AXES["pace"]))
    shape = _shape("pace", band_name)
    scale = 1.0 if shape["curve"] else _spread(key, band_name, n)

    def at(end: float) -> float:
        # A sooner first fight is the aggressive side, so the share turns over.
        share = 1 - percentile(end * scale, key, band_name, n)
        times = [
            float(r["peers"])
            + z_at(share, r["read"], r.get("band"), int(r["contributing"])) * float(r["sd"])
            for r in sides
        ]
        return _bounded(sides[0]["read"], sum(times) / len(times))

    def mean_of(field: str) -> float:
        return sum(float(r[field]) for r in sides) / len(sides)

    read = sides[0]["read"]
    return {
        "low": _figure(read, at(shape["lo"])),
        "high": _figure(read, at(shape["hi"])),
        "own": _figure(read, mean_of("value")),
        "peers": _figure(read, mean_of("peers")),
    }


def _tag(rows: list[dict[str, Any]]) -> dict[str, Any] | None:
    pace = next((r for r in rows if r["kind"] == "style" and r["read"] == "pace"), None)
    if pace is None:
        return None
    pct = float(pace.get("pct") or 0.5)
    n = int(pace["count"])
    if pct >= TAG_HI:
        word, where = "Aggressive", f"More aggressive than {pct:.0%} of peers"
    elif pct <= TAG_LO:
        word, where = "Passive", f"More passive than {1 - pct:.0%} of peers"
    else:
        word = "Even pace"
        where = (
            f"More aggressive than {pct:.0%} of peers"
            if pct >= 0.5
            else f"More passive than {1 - pct:.0%} of peers"
        )
    figures = _pace_figures(rows, pace)
    if figures["own"]:
        where += f" · first fight {figures['own']} vs {figures['peers']}"
    return {
        "word": word.lower() if word != "Even pace" else "",
        "headline": word,
        "evidence": f"{where} · {n} games",
        "suggest": "",
        "low": figures["low"],
        "high": figures["high"],
        "own": figures["own"],
        "peers": "",
        "share": _ordinal(pct),
        "pct": pct,
        "pos": float(pace.get("pos") or 0.0),
        "left": PACE_ENDS[0],
        "right": PACE_ENDS[1],
        **_shape("pace", pace.get("band")),
    }


def _habits(rows: list[dict[str, Any]], side: str | None, *, is_self: bool) -> list[dict[str, Any]]:
    picks = []
    for row in rows:
        if row["kind"] not in ("tendency", "positional") or not row.get("persisted"):
            continue
        if _key(row["read"]) not in HABIT_READS:
            continue
        if _beyond(row) < HABIT_MILD and not row.get("flag"):
            continue
        own = _read_side(row["read"])
        other = bool(side and own and own != side)
        picks.append((not row.get("flag"), other, -abs(float(row.get("z") or 0.0)), row))
    picks.sort(key=lambda p: (p[0], p[1], p[2]))
    return [
        _habit_line(row, other=other, is_self=is_self) for _, other, _, row in picks[:MAX_HABITS]
    ]


BLOCK_LABEL = {
    "pistol": "Pistol",
    "after_lost_pistol": "After pistol loss",
    "full": "With 3,900+ gear",
}
TOO_LITTLE = {
    "pistol": "Too little pistol history.",
    "after_lost_pistol": "Too little post-loss history.",
}
ARMOR_WORD = {
    "none": "No armor",
    "light": "Light",
    "heavy": "Heavy",
    "regen": "Regen",
    "unknown": "Armor unknown",
}


def _block(row: dict[str, Any], family: str) -> dict[str, Any]:
    expect, rounds = row["expect"], int(row["count"])
    pick = row.get("pick") if row.get("show") else None
    if expect.get("tied"):
        names = " / ".join(_weapon_word(o) for o in expect["tied"])
        guns = f"{names}: {expect['tie_count']}/{rounds} each"
    elif expect.get("weapon"):
        guns = f"{_weapon_word(expect['weapon'])} {expect['weapon_count']}/{rounds}"
        if pick and pick["kind"] == "weapon" and pick["option"] == expect["weapon"]:
            guns += f" ({expect['weapon_count'] / rounds:.0%}) · peers {pick['peers']:.0%}"
        if expect.get("second"):
            guns += f" · {_weapon_word(expect['second'])} {expect['second_count']}/{rounds}"
    else:
        guns = f"Weapon unknown {expect.get('unknown', 0)}/{rounds}"
    if expect.get("shield_tied"):
        names = " / ".join(
            ARMOR_WORD[a] if i == 0 else ARMOR_WORD[a].lower()
            for i, a in enumerate(expect["shield_tied"])
        )
        armor = f"{names}: {expect['shield_count']}/{rounds} each"
    else:
        armor = f"{ARMOR_WORD[expect['shield']]} {expect['shield_count']}/{rounds}"
        if pick and pick["kind"] == "shield" and pick["option"] == expect["shield"]:
            armor += f" ({expect['shield_count'] / rounds:.0%}) · peers {pick['peers']:.0%}"
    if expect.get("tied"):
        each = f"{expect.get('tie_count') or 0}/{rounds}"
        pairs = [(o, each) for o in expect["tied"]]
    else:
        counted = {
            expect.get("weapon"): expect.get("weapon_count", 0),
            expect.get("second"): expect.get("second_count", 0),
        }
        pairs = [(o, f"{c}/{rounds}") for o, c in counted.items() if o]
    items = _gun_items(pairs)
    return {
        "label": f"{BLOCK_LABEL[family]} · {rounds} past rounds",
        "guns": guns,
        "armor": armor,
        "items": items,
    }


def tendencies(
    rows: list[dict[str, Any]],
    *,
    is_self: bool,
    side: str | None,
    round_kind: str | None,
    after_pistol: bool,
    agent: str,
    on_agent: int,
    agents_known: bool,
    matches: int,
    likely: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Compose the panel's Tendencies section from a player's lines."""
    min_read = int(norms()["min_read"])
    footer = f"Last {matches} ranked games"
    if agent and matches and agents_known:
        if on_agent == 0:
            footer += f" · none on {agent}"
        elif on_agent == matches:
            footer += f" · all on {agent}"
        else:
            footer += f" · {agent} {on_agent}/{matches}"
    out: dict[str, Any] = {
        "title": "Your history" if is_self else "Tendencies",
        "tag": None,
        "habits": [],
        "main": None,
        "buy": None,
        "style": None,
        "empty": "",
        "footer": footer,
    }
    if matches < min_read:
        out["empty"] = f"Need {min_read} ranked games for a read."
        return out

    out["tag"] = _tag(rows)
    out["habits"] = _habits(rows, side, is_self=is_self)
    shown = sorted((r for r in rows if r.get("show") and "rank" in r), key=lambda r: r["rank"])
    main = next(
        (
            r
            for r in shown
            if (r["kind"] == "buy" and r["read"] not in ROUND_KINDS)
            or _key(r["read"]) in ("carry", "force_rate")
        ),
        None,
    )
    if main is not None:
        out["main"] = {
            "headline": main["shown"],
            "evidence": main.get("figure") or main["shown_evidence"],
            "suggest": "" if is_self else main.get("suggest") or "",
        }

    family = round_kind if round_kind in ROUND_KINDS else None
    if family is None and likely is not None and not is_self:
        out["buy"] = _forecast_block(likely)
    elif family is None and round_kind == OTHER_ROUND and not after_pistol and main is None:
        family = None if is_self else "full"
    if family:
        row = next((r for r in rows if r["kind"] == "buy" and r["read"] == family), None)
        if row is not None and int(row["count"]) >= MIN_NOW_ROUNDS:
            out["buy"] = _block(row, family)
        elif family in TOO_LITTLE and main is None:
            out["empty"] = TOO_LITTLE[family]

    if (
        not out["tag"]
        and not out["habits"]
        and not out["main"]
        and not out["buy"]
        and not out["empty"]
    ):
        out["empty"] = f"No strong read for {side}." if side else "No strong read."
    return out


def _check_uneven() -> None:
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


def _check_shields() -> None:
    light = next(k for k, v in norms()["shields"].items() if v == "light")
    by_player = {"v": {"economy": {"armor": light}}, "b": {"economy": {"armor": ""}}}
    sums: dict[str, list[float]] = {}

    def add(name: str, num: float, den: float) -> None:
        cur = sums.setdefault(name, [0.0, 0.0])
        cur[0], cur[1] = cur[0] + num, cur[1] + den

    gun = {"finishingDamage": {"damageType": "Weapon"}}
    bomb = {"finishingDamage": {"damageType": "Bomb"}}
    for victim, kill, taken in (
        ("v", gun, 140),
        ("v", gun, 160),
        ("b", gun, 110),
        ("v", bomb, 100),
        ("v", gun, 90),
    ):
        _shield_margin(
            add, kill, victim=victim, puuid="me", by_player=by_player, hurt={victim: taken}
        )
    _shield_margin(add, gun, victim="v", puuid="v", by_player=by_player, hurt={"v": 130})
    check(sums.get("heavy_margin_kill") == [1.0, 2.0], sums)
    check(sums.get("light_margin_kill") == [1.0, 1.0], sums)
    check(sums.get("heavy_margin_death") == [1.0, 1.0], sums)
    sums.clear()
    for weapon in ("Vandal", "Judge"):
        _shield_margin(
            add, gun, victim="v", puuid="me", by_player=by_player, hurt={"v": 140}, gun=weapon
        )
    check(sums.get("heavy_margin_kill_full") == [1.0, 1.0] and len(sums) == 2, sums)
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

    kept = dict(_SHIELDS)
    _SHIELDS.clear()
    _SHIELDS.update(
        {
            "going_rate": 0.017,
            "save_heavy": 0.25,
            "save_light": 0.45,
            "wins": {
                "rifle vs full": [0.019, 0.028, 0.031],
                "rifle vs half": [0.019, 0.034, 0.05],
                "smg vs full": [0.019, 0.028, 0.031],
            },
        }
    )
    try:
        own = [{"carried": {"Vandal": 20}, "sums": {"heavy_margin_death": [5.0, 20.0]}}]
        sprayers = [[{"sums": {"heavy_margin_kill": [40.0, 80.0]}}]]
        tappers = [[{"sums": {"heavy_margin_kill": [5.0, 80.0]}}]]
        spray = shield_advice(own, sprayers) or {}
        tap = shield_advice(own, tappers) or {}
        check(spray.get("headline") == "Heavy with a rifle", spray)
        check(tap.get("headline") == "Regen with a rifle", tap)
        check("Against a half buy, heavy." in str(tap.get("suggest")), tap)
        check("Heavy wouldn't win you any more rounds here" in str(tap.get("suggest")), tap)
        level = shield_advice(own, [[{"sums": {"heavy_margin_kill": [20.0, 80.0]}}]]) or {}
        check("but the 350 you keep is worth a round about" in str(level.get("suggest")), level)
        last = shield_advice(own, [[{"sums": {"heavy_margin_kill": [20.0, 80.0]}}]], money=0.0)
        check((last or {}).get("pick") == "heavy", "no round after this one to save for")
        check(money_carries({"round": 24, "ally": 12, "enemy": 11}, {}) == 0.0, "12-11")
        check(money_carries({"round": 12, "ally": 6, "enemy": 5}, {}) == 0.0, "before halftime")
        check(money_carries({"round": 27, "ally": 13, "enemy": 13}, {}) == 0.0, "overtime")
        check(money_carries({"round": 18, "ally": 12, "enemy": 5}, {}) == 1.0, "nothing measured")
        swift = money_carries({"round": 12, "ally": 6, "enemy": 5}, {}, "Swiftplay")
        check(swift == 1.0, "swiftplay")
        check(money_carries({"round": 23, "ally": 11, "enemy": 11}, {}) == 1.0, "11-11")
        check(money_carries({}, {}) == 1.0, "before the match")
        # Won rounds 1 and 2, lost 3 and 4: two losses running.
        history = {1: (0, 0), 2: (1, 0), 3: (2, 0), 4: (2, 1), 5: (2, 2)}
        check(_streak(_results(history, 5, "ally")) == "L2", _results(history, 5, "ally"))
        check(_streak(_results({5: (1, 2)}, 5, "ally")) == "?", "missed rounds")
        check(_streak(_results({}, 13, "ally")) == "start", "a new half")
        _SHIELDS["money"] = {"2-2|L2": 1.8, "2-2|?": 1.2, "5|?": 0.9}
        check(money_carries({"round": 5, "ally": 2, "enemy": 2}, history) == 1.8, "measured")
        check(money_carries({"round": 5, "ally": 2, "enemy": 2}, {}) == 1.2, "streak unknown")
        check(money_carries({"round": 5, "ally": 1, "enemy": 3}, {}) == 0.9, "score unmeasured")
        del _SHIELDS["money"]
        check("the 350 it costs over regen is only worth" in str(spray.get("suggest")), spray)
        two = [{"carried": {"Vandal": 20, "Spectre": 9}}]
        check(
            (shield_advice(two, tappers) or {}).get("headline") == "Regen with a rifle or an SMG",
            "one shield, two guns",
        )
        check(shield_advice([], sprayers) is None, "no history, no advice")
        # Their rifle kills land inside heavy's margin even though their kills overall don't.
        rifles = [
            [{"sums": {"heavy_margin_kill": [5.0, 80.0], "heavy_margin_kill_full": [60.0, 80.0]}}]
        ]
        check((shield_advice(own, rifles) or {}).get("pick") == "heavy", "their rifle kills")
        saving = [{"carried": {"Classic": 40, "Vandal": 10}}]
        check(
            (shield_advice(saving, tappers) or {}).get("headline") == "Regen with a rifle",
            "a pistol held to save is not the gun they play",
        )
        check(spray.get("pick") == "heavy" and len(spray.get("worth") or []) == 3, spray)
        _SHIELDS["adjust"] = {"agent": {"Clove": -0.01}, "healer on theirs": {"yes": 0.01}}
        clove = shield_advice(own, sprayers, "Clove") or {}
        check(clove.get("pick") == "regen" and "Playing Clove" in str(clove.get("suggest")), clove)
        even = [[{"sums": {"heavy_margin_kill": [20.0, 80.0]}}]]
        healed = shield_advice(own, even, "Jett", foes=("Sage",)) or {}
        check(healed.get("pick") == "heavy", "a healer on their team")
        del _SHIELDS["adjust"]
        # A shield that always comes back free costs nothing, so it wins.
        check(_best_shield({"none": 0.0, "regen": 0.01}, 0.017, {"regen": 1.0}) == "regen", "free")
        check(_best_shield({"none": 0.0, "regen": 0.01}, 0.017, {}) == "none", "sticker price")
    finally:
        _SHIELDS.clear()
        _SHIELDS.update(kept)


def _fixture(rounds: list[dict[str, Any]], *, stats_for: dict[int, set[str]] | None = None) -> Any:
    subjects = [f"p{i}" for i in range(10)]
    players = [
        {
            "subject": s,
            "teamId": "Red" if i < 5 else "Blue",
            "characterId": "add6443a-41bd-e414-f6ad-e58d267f4e95",
            "competitiveTier": 13,
            "stats": {"roundsPlayed": len(rounds)},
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


def _check_opening() -> None:
    def read(agent: str, pistol: dict[str, int], **opening: Any) -> dict[str, Any]:
        forced = opening.pop("force", (0.0, 0.0))
        return {
            "agent": agent,
            "buys": {"pistol": {"rounds": sum(pistol.values()), **pistol, "shield_light": 2}},
            "opening": opening,
            "sums": {"force_rate": list(forced)},
        }

    reads = [
        *[read("Sage", {"classic": 2}) for _ in range(6)],
        read("Jett", {"ghost": 2}, bonus={"spectre": 1, "none": 1}, force=(1.0, 1.0)),
        read("Jett", {"ghost": 1, "classic": 1}, bonus={"spectre": 1}, forced={"bucky": 1}),
    ]
    jett = opening_tag(reads, "Jett", "pistol")
    check(jett is not None and jett["tag"] == "Ghost 56%", jett)
    check((opening_tag(reads, "Sage", "pistol") or {}).get("tag") == "Classic 97%")
    fresh = opening_tag(reads, "Omen", "pistol") or {}
    check(fresh.get("tag") == "Classic 81%", fresh)
    check(opening_tag(reads, "Jett", "won") is None, "three bonus rounds is too few")
    more = [*reads, read("Jett", {}, bonus={"spectre": 2}, force=(1.0, 2.0))]
    check((opening_tag(more, "Jett", "won") or {}).get("tag") == "Spectre 80%")
    check((opening_tag(more, "Jett", "won", "attack") or {}).get("tag") == "Spectre 80%")
    sides = [
        *more,
        read("Jett", {}, **{"bonus|attack": {"spectre": 4}, "bonus|defense": {"bulldog": 3}}),
    ]
    attack = opening_tag(sides, "Jett", "won", "attack") or {}
    check(attack.get("tag") == "Spectre 100%", attack)
    defense = opening_tag(sides, "Jett", "won", "defense") or {}
    check(defense.get("tag") == "Spectre 80%", "three defense rounds fall back on both sides")
    check(opening_tag(more, "Jett", "lost") is None, "three lost pistols is too few")
    lost = [*more, read("Jett", {}, forced={"bucky": 1}, force=(1.0, 1.0))]
    check((opening_tag(lost, "Jett", "lost") or {}).get("tag") == "Force Bucky")
    saves = [*lost, read("Jett", {}, force=(0.0, 5.0))]
    check((opening_tag(saves, "Jett", "lost") or {}).get("tag") == "Save 67%")
    check(opening_stage("PREGAME", None, None) == "pistol")
    check(opening_stage("INGAME", 13, "pistol") == "pistol")
    check(opening_stage("INGAME", 2, "second|lost") == "lost")
    check(opening_stage("INGAME", 3, "later|won|0") is None)


def _self_check() -> None:
    check(NORMS_PATH.stat().st_size <= 2 * 1024 * 1024, "peer baseline exceeds 2 MiB")
    n = norms()
    pending: list[Any] = [n]
    private_fields = {"puuid", "subject", "gameName", "tagLine", "matchId", "roundResults"}
    while pending:
        value = pending.pop()
        if isinstance(value, dict):
            check(not private_fields.intersection(value), "raw player or match data in baseline")
            pending.extend(value.values())
        elif isinstance(value, list):
            pending.extend(value)
    check(n["bands"][0][2] == "iron-bronze", n["bands"])
    card = {
        "tag": {"word": "aggressive", "evidence": "More aggressive than 86% of peers"},
        "habits": [
            {"word": "long range", "evidence": "Kills from further than 81% of peers"},
            {"word": "", "evidence": "Tends to plant"},
            {"word": "long range", "evidence": "again"},
        ],
    }
    tagged = card_tags(card)
    check([t["tag"] for t in tagged] == ["aggressive", "long range"], tagged)
    check(all(t["kind"] == "Tendency" and t["why"] and t["means"] for t in tagged), tagged)
    check(card_tags({"tag": None, "habits": []}) == [])
    check(band(13) == "silver-gold" and band(27) == "asc+" and band(None) is None, "band")
    check(band(8.5) == "silver-gold" and band(14.5) == "plat-dia", "band between tiers rounds up")
    check(
        _option("Vandal") == "vandal"
        and _option("") == "none"
        and _option("Golden Gun") == "other"
        and _option(None) == "unknown",
        "option",
    )
    check(_flag(0.6, 100) and not _flag(0.4, 100) and not _flag(0.6, 9), "flag rule")
    teams = {"a": "Red", "b": "Blue", "c": "Blue", "d": "Red", "e": "Blue"}
    kills = _round_kills(
        {
            "playerStats": [
                {
                    "subject": "a",
                    "kills": [
                        {"killer": "a", "victim": "b", "roundTime": 1000, "gameTime": 61000},
                        {"killer": "d", "victim": "e", "gameTime": 62000},
                        {"killer": "c", "victim": "a", "roundTime": 3000, "gameTime": 63000},
                        {"killer": "c", "victim": "d"},
                    ],
                }
            ]
        }
    )
    check([when for when, _ in kills] == [1000.0, 2000.0, 3000.0, math.inf], "recovered order")
    check(_traded(kills, 0, teams), "an unrelated recovered-clock kill does not end the search")
    check(not _traded(kills, 2, teams), "no trade after the last kill")
    boundary = _round_kills(
        {
            "playerStats": [
                {
                    "subject": "a",
                    "kills": [
                        {"killer": "a", "victim": "b", "roundTime": 1000, "gameTime": 61000},
                        {"killer": "d", "victim": "a", "gameTime": 61500},
                        {"killer": "c", "victim": "a", "roundTime": 2000, "gameTime": 62000},
                    ],
                }
            ]
        }
    )
    check(not _traded(boundary, 0, teams), "an untimed death of the killer ends the search")
    check(_opening({}, kills, teams) is None, "no opening without a chronology")
    check(
        _opening({"firstBloodPlayer": "a"}, kills, teams) is kills[0][1], "opening by first blood"
    )
    check(_opening({}, kills[:3], teams) is kills[0][1], "opening by clock")
    rr = {
        "playerStats": [
            {
                "subject": "a",
                "kills": [
                    {"killer": "a", "victim": "b", "gameTime": 61000},
                    {"killer": "a", "victim": "c", "gameTime": 65000, "roundTime": 5000},
                ],
            }
        ]
    }
    ordered = _round_kills(rr)
    check(
        ordered[0][0] == 1000.0 and _opening(rr, ordered, teams) is ordered[0][1], "recovered clock"
    )
    check(
        _xy({}) is None and _xy({"x": "nan", "y": 1}) is None and _xy({"x": 1, "y": 2}) == (1, 2),
        "xy",
    )
    check(match_reads({"matchInfo": {}, "players": [], "roundResults": []}, "a") is None, "empty")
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
    _check_uneven()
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
    _check_shields()
    check(lines_for("a", [], "Bind", teammate=True) == [], "too few")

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
    places = Places(
        {"callouts": [{"superRegionName": "Attacker Side", "location": {"x": 0, "y": 0}}]}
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
    names = {"gun-1": "Ghost", "gun-x": None}

    def read_fixture() -> dict[str, Any]:
        return present(
            match_reads(
                md, "p0", weapon_name=names.get, places=places, map_name=lambda _: "Fixture"
            ),
            "fixture",
        )

    reads = read_fixture()
    check(reads["map"] == "Fixture", "map lookup injected")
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
    reads = read_fixture()
    check(
        reads["unresolved_weapons"] == 1 and reads["buys"]["pistol"].get("unknown") == 1, "unknown"
    )
    check("none" not in reads["buys"]["pistol"], "no false no-gun")
    md["roundResults"][0]["playerStats"][0]["economy"] = {"weapon": "gun-1"}
    reads = read_fixture()
    check(reads["buys"]["pistol"]["rounds"] == 1, "pistol without loadout value")
    unknown_only = {k: {"rounds": 0.0, "spent": 0.0} for k in KINDS}
    unknown_only["pistol"] = {"rounds": 5.0, "spent": 0.0, "unknown": 5.0, "shield_none": 5.0}
    rows = [
        {**reads, "sums": {}, "positional": {s: {} for s in SIDES}, "buys": unknown_only}
        for _ in range(5)
    ]
    buy = next(row for row in lines_for("p0", rows, "Bind", teammate=True) if row["kind"] == "buy")
    check(buy["expect"]["weapon"] is None and "weapon unknown 25/25" in buy["text"], buy["text"])
    md = _fixture(
        [
            {"kills": [], "winner": "Blue"},
            {"kills": [], "economy": {"p0": {"weapon": "gun-1", "loadoutValue": 2500}}},
        ],
        stats_for={0: {f"p{i}" for i in range(1, 10)}, 1: {f"p{i}" for i in range(10)}},
    )
    reads = read_fixture()
    check(reads["buys"]["after_lost_pistol"]["rounds"] == 1, "lost pistol known without stats")
    check(reads["sums"]["force_rate"] == [1.0, 1.0], reads["sums"].get("force_rate"))
    md = _fixture(
        [
            {"kills": [], "winner": "Red", "role": "Attacker"},
            {"kills": [], "economy": {"p0": {"weapon": "gun-1", "loadoutValue": 2500}}},
        ]
    )
    bonus = read_fixture()["opening"]
    check(bonus["bonus|attack"] == {"ghost": 1} and not bonus["bonus|defense"], bonus)
    tie = {k: {"rounds": 0.0, "spent": 0.0} for k in KINDS}
    tie["pistol"] = {"rounds": 4.0, "spent": 0.0, "ghost": 2.0, "sheriff": 2.0, "shield_none": 4.0}
    tie_rows = [
        {**reads, "sums": {}, "positional": {s: {} for s in SIDES}, "buys": tie} for _ in range(5)
    ]
    buy = next(
        row for row in lines_for("p0", tie_rows, "Bind", teammate=True) if row["kind"] == "buy"
    )
    check(buy["expect"]["weapon"] is None and buy["expect"]["tied"] == ["ghost", "sheriff"], buy)
    check("gun tie: Ghost, Sheriff 10/20 each" in buy["text"], buy["text"])
    rows = [
        {
            **reads,
            "match_id": f"m{i}",
            "map": "Bind",
            "sums": {"open_all": [8.0, 20.0], "first_lethal_attack": [324000.0, 12.0]},
            "buys": unknown_only,
        }
        for i in range(6)
    ]
    board: dict[str, Any] = {
        "map": "Bind",
        "selfTeam": "Red",
        "players": [
            {"puuid": "p0", "team": "Red", "reads": rows},
            {"puuid": "p5", "team": "Blue", "reads": rows},
            {"puuid": "p6", "team": "Blue", "reads": rows[:2]},
            {"puuid": "p7", "team": "Blue"},
        ],
    }
    attach(board)
    players: dict[str, dict[str, Any]] = {p["puuid"]: p for p in board["players"]}
    check(all("reads" not in p for p in players.values()), "raw measurements dropped")
    check(players["p6"]["brief"] == [] and players["p7"]["brief"] == [], "too few, no lines")
    check(players["p0"]["brief"] and players["p5"]["brief"], "lines for the readable players")
    laddered = [r for r in players["p0"]["brief"] if r["kind"] == "tendency"]
    check(
        bool(laddered) and all(r.get("low") and r.get("high") and r.get("own") for r in laddered),
        "every tendency row has its ladder figures",
    )
    styles = [row for row in players["p0"]["brief"] if row["kind"] == "style"]
    check([row["read"] for row in styles] == ["pace"], styles)
    check(styles[0]["count"] == 6 and 0 < float(styles[0]["pct"]) < 1, styles[0])
    check(not styles[0]["show"], "the pace score stays off the panel")
    check(
        all(abs(float(row["value"])) >= STYLE_Z or not row["words"] for row in styles), "no typical"
    )
    carries = [row for row in players["p0"]["brief"] if row["read"].startswith("carry_")]
    check([row["read"] for row in carries] == ["carry_ghost"], carries)
    check(carries[0]["headline"] == "Rounds with Ghost", carries[0]["headline"])
    round_one: dict[str, Any] = {
        **board,
        "matchId": "m1",
        "score": {"ally": 0, "enemy": 0, "round": 1},
    }
    round_one["players"] = [{"puuid": "p0", "team": "Red", "reads": rows}]
    attach(round_one)
    check(
        any(r.get("now") and r["read"] == "pistol" for r in round_one["players"][0]["brief"]),
        "pistol now",
    )
    round_five: dict[str, Any] = {
        **board,
        "matchId": "m1",
        "score": {"ally": 2, "enemy": 2, "round": 5},
    }
    round_five["players"] = [{"puuid": "p0", "team": "Red", "reads": rows}]
    attach(round_five)
    five = round_five["players"][0]["brief"]
    check(not any(r.get("now") for r in five), "no family is round five's")
    check(not any(r.get("show") and r["read"] in ROUND_KINDS for r in five), "pistol yields")
    check(all("scope" in r for r in five), "scope on every line")
    rows_lost = [{**r, "buys": tie} for r in rows]
    round_two: dict[str, Any] = {
        **board,
        "matchId": "m1",
        "score": {"ally": 0, "enemy": 1, "round": 2},
        "players": [{"puuid": "p0", "team": "Red", "reads": rows_lost, "agent": "Jett"}],
    }
    attach(round_two)
    sc = round_two["players"][0]["tendencies"]
    check(sc["title"] == "Tendencies" and sc["footer"] == "Last 6 ranked games · all on Jett", sc)
    check(sc["buy"] is None and sc["empty"] == "Too little post-loss history.", sc)
    _check_opening()
    check(sc["main"] is None and sc["habits"], sc)
    check(all("of peers" in h["evidence"] for h in sc["habits"]), sc["habits"])
    check(
        all(_one_hump(_smooth(c["density"])) for c in (norms().get("curves") or {}).values()),
        "every bundled curve draws as one hump",
    )
    check(
        all(0 < h["pct"] < 1 and (h["pos"] > 0) == (h["pct"] > 0.5) for h in sc["habits"]), "curve"
    )
    check(percentile(0.0, "open_all", "silver-gold", 10) > 0.4, "the median sits near the middle")
    check(percentile(9.0, "open_all", "silver-gold", 10) == 1.0, "beyond every peer")
    check(abs(percentile(0.0, "no_such_read", "silver-gold", 10) - 0.5) < 1e-9, "normal median")
    check(percentile(1.0, "no_such_read", "silver-gold", 10) > 0.85, "a sd above is well up")
    for read in ("open_all", "no_such_read"):
        back = percentile(z_at(0.3, read, "silver-gold", 10), read, "silver-gold", 10)
        check(abs(back - 0.3) < 0.01, f"z_at inverts percentile for {read}: {back}")
    tie_lost = dict(tie)
    tie_lost["after_lost_pistol"] = {
        "rounds": 2.0,
        "spent": 0.0,
        "ghost": 1.0,
        "sheriff": 1.0,
        "shield_none": 2.0,
    }
    round_two["players"] = [
        {"puuid": "p0", "team": "Red", "reads": [{**r, "buys": tie_lost} for r in rows]}
    ]
    attach(round_two)
    sc = round_two["players"][0]["tendencies"]
    check(sc["buy"]["label"] == "After pistol loss · 12 past rounds", sc["buy"])
    check(sc["buy"]["guns"] == "Ghost / Sheriff: 6/12 each", sc["buy"])
    check(sc["buy"]["armor"].startswith("No armor 12/12"), sc["buy"])
    check(sc["empty"] == "", sc)
    round_one["players"] = [{"puuid": "p0", "team": "Red", "reads": rows_lost, "isSelf": True}]
    attach(round_one)
    sc = round_one["players"][0]["tendencies"]
    check(sc["title"] == "Your history" and sc["buy"]["label"] == "Pistol · 24 past rounds", sc)
    check(sc["buy"]["guns"] == "Ghost / Sheriff: 12/24 each" and sc["habits"], sc)
    check("shields" not in sc, "no shield card on a pistol")
    round_five["players"] = [{"puuid": "p0", "team": "Red", "reads": rows_lost, "isSelf": True}]
    attach(round_five)
    sc = round_five["players"][0]["tendencies"]
    check(sc["buy"] is None and sc["empty"] == "" and sc["main"] is None, sc)
    check(sc["habits"] and all(not h["suggest"] for h in sc["habits"]), "no coaching on own card")
    real = globals()["shield_advice"]
    globals()["shield_advice"] = lambda *_a, **k: {"you": k["you"]}
    for where, want in (({}, [True, False, None]), ({"map": "The Range"}, [None] * 3)):
        lobby = {**round_five, **where, "selfTeam": "Red"}
        lobby["players"] = [
            {"puuid": "p0", "team": "Red", "reads": rows, "isSelf": True},
            {"puuid": "p1", "team": "Red", "reads": rows},
            {"puuid": "p2", "team": "Blue", "reads": rows},
        ]
        attach(lobby)
        got = [(q["tendencies"].get("shields") or {}).get("you") for q in lobby["players"]]
        check(got == want, (where, got))
    globals()["shield_advice"] = real
    seen = {1: (0, 0), 2: (0, 1), 3: (0, 2), 4: (1, 2), 5: (1, 3)}
    check(round_ctx(seen, 1, "ally") == "pistol", "pistol ctx")
    check(round_ctx(seen, 2, "ally") == "second|lost", round_ctx(seen, 2, "ally"))
    check(round_ctx(seen, 3, "ally") == "later|lost|2", round_ctx(seen, 3, "ally"))
    check(round_ctx({2: (0, 1), 5: (1, 3)}, 5, "ally") is None, "missed scores, no ctx")
    check(round_ctx({13: (6, 6), 14: (7, 6)}, 14, "ally") == "second|won", "second half")
    buys_full = {k: {"rounds": 0.0, "spent": 0.0} for k in KINDS}
    buys_full["full"] = {"rounds": 4.0, "spent": 0.0, "vandal": 4.0, "shield_heavy": 4.0}
    full_rows = [{**r, "buys": buys_full} for r in rows]
    lines = lines_for("p0", full_rows, "Bind", teammate=True)
    likely = forecast(lines, "later|won|0", "silver-gold")
    check(likely is not None and likely["guns"][0][0] == "vandal", likely)
    check(likely is not None and likely["armor"][0][0] == "heavy", likely)
    check(forecast(lines, "pistol", "silver-gold") is None, "no forecast on the pistol")
    check(forecast(lines, None, "silver-gold") is None, "no forecast without a context")
    _SCORES["m7"] = {1: (0, 0), 2: (1, 0), 3: (2, 0), 4: (3, 0)}
    round_five_won: dict[str, Any] = {
        **board,
        "matchId": "m7",
        "score": {"ally": 4, "enemy": 0, "round": 5},
        "players": [{"puuid": "p5", "team": "Blue", "reads": full_rows}],
    }
    attach(round_five_won)
    sc = round_five_won["players"][0]["tendencies"]
    check(sc["buy"]["label"] == "Likely this round · after three or more lost rounds", sc["buy"])
    check(sc["buy"]["guns"].startswith("Vandal"), sc["buy"])
    check(any(r["kind"] == "forecast" for r in round_five_won["players"][0]["brief"]), "line")
    few = {**board, "players": [{"puuid": "p6", "team": "Blue", "reads": rows[:2]}]}
    attach(few)
    sc = few["players"][0]["tendencies"]
    check(sc["empty"] == "Need 5 ranked games for a read." and "Last 2" in sc["footer"], sc)
    check(
        round_context({"matchId": "m1", "score": {"ally": 0, "enemy": 1, "round": 2}})
        == (2, "ally"),
        "lost",
    )
    _SCORES["m2"] = {13: (6, 6)}
    check(
        round_context({"matchId": "m2", "score": {"ally": 6, "enemy": 7, "round": 14}})
        == (14, "ally"),
        "r14",
    )
    check(
        round_context({"matchId": "m3", "score": {"ally": 6, "enemy": 7, "round": 14}})
        == (14, None),
        "unknown",
    )
    shown_rows = [row for row in players["p0"]["brief"] if row.get("show")]
    check(len([r for r in shown_rows if r["kind"] != "style"]) <= MAX_SHOWN, "at most two shown")
    check(
        all(row["matches"] >= int(norms()["min_read"]) for row in players["p0"]["brief"]),
        "enough behind every line",
    )
    check(
        all(row["for"] == "teammate" for row in players["p0"]["brief"])
        and all(row["for"] == "opponent" for row in players["p5"]["brief"]),
        "composed for this side of the lobby",
    )


if __name__ == "__main__":
    _self_check()
