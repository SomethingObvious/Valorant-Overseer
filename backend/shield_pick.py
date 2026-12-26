# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Which shield to buy with each gun, from how often a bigger one would have saved a life."""

from __future__ import annotations

import json
import math
from collections import Counter
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Any

import overseerlog
from common.check import check
from peers import norms, shield_name
from wording import count_of

if TYPE_CHECKING:
    from collections.abc import Callable


LOG = overseerlog.get_logger("brief")
SHIELDS_PATH = Path(__file__).resolve().parent / "shields.json"
SHIELD_PRICE = {"none": 0, "light": 400, "regen": 650, "heavy": 1000}
GUN_CLASS = {
    "Vandal": "rifle",
    "Phantom": "rifle",
    "Warden": "rifle",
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
# Agents whose kits heal teammates. Heavy's worth against regen moves with
# the agent played and with a healer on either team, by the measured shifts
# in the shield table's "adjust".
HEALERS = frozenset({"Sage", "Skye", "Miks"})
# A ranked game runs about this many rounds, to put a share of a round in games.
GAME_ROUNDS = 22
_SHIELDS: dict[str, Any] = {}


def shields() -> dict[str, Any]:
    """Return the shipped shield values, read once, or nothing when the file is missing."""
    if not _SHIELDS:
        try:
            _SHIELDS.update(json.loads(SHIELDS_PATH.read_text(encoding="utf-8")))
        except (OSError, ValueError):
            LOG.warning("no shield values in %s", SHIELDS_PATH.name)
    return _SHIELDS


def count_margin(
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
    shield = shield_name(str(econ.get("armor") or "").lower()) if econ else "unknown"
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


def _every(share: float) -> str:
    games = 1 / (share * GAME_ROUNDS) if share > 0 else math.inf
    if games > 50:
        return "less than once in 50 games"
    every = round(games)
    return f"about every {every} games" if every > 1 else "about every game"


@dataclass(frozen=True)
class _Credits:
    """What credits are worth, and the share of rounds each shield comes back free."""

    rate: float
    carry: dict[str, float]

    def price(self, shield: str) -> float:
        # A shield that comes back free next round costs less than its sticker.
        return SHIELD_PRICE[shield] * (1 - float(self.carry.get(shield, 0.0)))

    def net(self, worth: dict[str, float]) -> dict[str, float]:
        return {s: w - self.rate * self.price(s) / 1000 for s, w in worth.items()}

    def best(self, worth: dict[str, float]) -> str:
        net = self.net(worth)
        return max(net, key=lambda s: net[s])


class _Margins:
    """How often your deaths and this team's kills land inside a bigger shield's margin."""

    def __init__(
        self, table: dict[str, Any], own: list[dict[str, Any]], enemies: list[list[dict[str, Any]]]
    ) -> None:
        self.usual_h, self.usual_l = float(table["save_heavy"]), float(table["save_light"])
        self.you_h, self.you_n = _margin([own], "heavy_margin_death", self.usual_h)
        self.them_h, self.them_n = _margin(enemies, "heavy_margin_kill", self.usual_h)
        self.you_l, _ = _margin([own], "light_margin_death", self.usual_l)
        self.them_l, _ = _margin(enemies, "light_margin_kill", self.usual_l)
        self.enemies = enemies
        self.by_buy = table.get("save_by_buy") or {}

    def scale(self, buy: str) -> tuple[float, float]:
        # An enemy's kills with this buy's guns, against everyone's with them,
        # leaning on their kills with every gun where they have few.
        usual = self.by_buy.get(buy) or {}
        uh = float(usual.get("heavy", self.usual_h))
        ul = float(usual.get("light", self.usual_l))
        bh = _margin(self.enemies, f"heavy_margin_kill_{buy}", self.them_h / self.usual_h * uh)[0]
        bl = _margin(self.enemies, f"light_margin_kill_{buy}", self.them_l / self.usual_l * ul)[0]
        return (
            math.sqrt(self.you_h / self.usual_h * bh / uh),
            math.sqrt(self.you_l / self.usual_l * bl / ul),
        )

    def evidence(self, *, you: bool) -> str:
        said = f"{'Your' if you else 'Their'} deaths {self.you_h:.0%}"
        if self.them_n:
            said += f" · this team {self.them_h:.0%}"
        read = count_of(self.you_n + self.them_n, "kills read")
        return f"{said} · usually {self.usual_h:.0%} · {read}"


def _guns_played(own: list[dict[str, Any]]) -> Counter[str]:
    played: Counter[str] = Counter()
    for r in own:
        for gun, n in (r.get("carried") or {}).items():
            if GUN_CLASS.get(gun) and GUN_CLASS[gun] not in SAVE_GUNS:
                played[GUN_CLASS[gun]] += int(n)
    return played


def _headline(picks: list[tuple[str, dict[str, str]]]) -> str:
    by_shield: dict[str, list[str]] = {}
    for cls, by_buy in picks:
        by_shield.setdefault(by_buy["full"], []).append(GUN_WORD[cls])
    said = ", ".join(f"{shield} with {' or '.join(guns)}" for shield, guns in by_shield.items())
    return said[:1].upper() + said[1:]


def _reason(
    worth: dict[str, float],
    best: str,
    credit: _Credits,
    *,
    agent: str,
    mine: float,
    you: bool,
    here: str,
) -> str:
    """Say why the best shield beats the one next to it, for what each wins and costs."""
    more, less = ("regen", "light") if best == "light" else ("heavy", "regen")
    gain = worth[more] - worth[less]
    kept = credit.rate * (credit.price(more) - credit.price(less)) / 1000
    cost = SHIELD_PRICE[more] - SHIELD_PRICE[less]
    whom = "you" if you else "them"
    without = {**worth, "heavy": worth["heavy"] - mine}
    if mine < 0 and best == "regen" and credit.best(without) == "heavy":
        return f"Playing {agent}, heavy wins too little to cover the {cost} more it costs."
    if best == "heavy":
        return (
            f"Heavy wins {whom} an extra round {_every(gain)}{here},"
            f" and the {cost} it costs over regen is only worth a round {_every(kept)}."
        )
    if gain <= 0:
        return (
            f"{more.capitalize()} wouldn't win {whom} any more rounds here,"
            f" and {less} is {cost} cheaper."
        )
    return (
        f"{more.capitalize()} would win {whom} an extra round"
        f" {_every(gain)}{here}, but the {cost} {'you' if you else 'they'} keep"
        f" is worth a round {_every(kept)}."
    )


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
    if not table or not own:
        return None
    credit = _Credits(float(table["going_rate"]) * money, table.get("carry") or {})
    margins = _Margins(table, own, enemies)
    adjust = table.get("adjust") or {}
    mine = float((adjust.get("agent") or {}).get(agent, 0.0))
    shift = mine
    for key, team in (("healer on your team", allies), ("healer on theirs", foes)):
        shift += float((adjust.get(key) or {}).get("yes" if HEALERS & set(team) else "no", 0.0))

    wins_by = table.get("wins") or {}
    picks: list[tuple[str, dict[str, str]]] = []
    worth_full: dict[str, float] = {}
    for cls, _ in _guns_played(own).most_common(2):
        by_buy = {}
        for buy in ("full", "half", "eco"):
            wins = wins_by.get(f"{cls} vs {buy}") or wins_by.get(cls)
            if wins:
                worth = _shield_worth(wins, *margins.scale(buy))
                worth["heavy"] += shift
                by_buy[buy] = credit.best(worth)
                if buy == "full" and not picks:
                    worth_full = worth
        if "full" in by_buy:
            picks.append((cls, by_buy))
    if not picks:
        return None
    _, by_buy = picks[0]
    best = by_buy["full"]
    if money == 0:
        reason = "Credits kept now win nothing later, so this is the shield that wins the most."
    else:
        reason = _reason(
            worth_full,
            best,
            credit,
            agent=agent,
            mine=mine,
            you=you,
            here=" against this team" if margins.them_n else "",
        )
    other = [
        f"Against {'an' if buy == 'eco' else 'a'} {buy} buy, {shield}."
        for buy, shield in by_buy.items()
        if buy != "full" and shield != best
    ]
    net = credit.net(worth_full)
    return {
        "headline": _headline(picks),
        "evidence": margins.evidence(you=you),
        "suggest": " ".join([reason, *other]).strip(),
        "pick": best,
        # Adding 0.0 turns a rounded minus zero into zero.
        "worth": [
            {"name": s, "rounds": round(net[s] * GAME_ROUNDS * 10, 1) + 0.0}
            for s in ("light", "regen", "heavy")
        ],
    }


def _check_margins() -> None:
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
        count_margin(
            add, kill, victim=victim, puuid="me", by_player=by_player, hurt={victim: taken}
        )
    count_margin(add, gun, victim="v", puuid="v", by_player=by_player, hurt={"v": 130})
    check(sums.get("heavy_margin_kill") == [1.0, 2.0], sums)
    check(sums.get("light_margin_kill") == [1.0, 1.0], sums)
    check(sums.get("heavy_margin_death") == [1.0, 1.0], sums)
    sums.clear()
    for weapon in ("Vandal", "Judge"):
        count_margin(
            add, gun, victim="v", puuid="me", by_player=by_player, hurt={"v": 140}, gun=weapon
        )
    check(sums.get("heavy_margin_kill_full") == [1.0, 1.0] and len(sums) == 2, sums)


def _check_advice() -> None:
    from unittest import mock

    wins = {
        "rifle vs full": [0.019, 0.028, 0.031],
        "rifle vs half": [0.019, 0.034, 0.05],
        "smg vs full": [0.019, 0.028, 0.031],
    }
    table: dict[str, Any] = {
        "going_rate": 0.017,
        "save_heavy": 0.25,
        "save_light": 0.45,
        "wins": wins,
    }
    with mock.patch(f"{__name__}.shields", return_value=table):
        own = [{"carried": {"Vandal": 20}, "sums": {"heavy_margin_death": [5.0, 20.0]}}]
        sprayers = [[{"sums": {"heavy_margin_kill": [40.0, 80.0]}}]]
        tappers = [[{"sums": {"heavy_margin_kill": [5.0, 80.0]}}]]
        spray = shield_advice(own, sprayers) or {}
        tap = shield_advice(own, tappers) or {}
        check(spray.get("headline") == "Heavy with a rifle", spray)
        check(tap.get("headline") == "Regen with a rifle", tap)
        check("Against a half buy, heavy." in str(tap.get("suggest")), tap)
        check("Heavy wouldn't win you any more rounds here" in str(tap.get("suggest")), tap)
        mate = shield_advice(own, tappers, you=False) or {}
        check("Heavy wouldn't win them any more rounds" in str(mate.get("suggest")), mate)
        level = shield_advice(own, [[{"sums": {"heavy_margin_kill": [20.0, 80.0]}}]]) or {}
        check("but the 350 you keep is worth a round about" in str(level.get("suggest")), level)
        last = shield_advice(own, [[{"sums": {"heavy_margin_kill": [20.0, 80.0]}}]], money=0.0)
        check((last or {}).get("pick") == "heavy", "no round after this one to save for")
        check("Credits kept now win nothing later" in str((last or {}).get("suggest")), last)
        check("the 350 it costs over regen is only worth" in str(spray.get("suggest")), spray)
        check("against this team, and the 350" in str(spray.get("suggest")), spray)
        check("against this team, but the 350" in str(level.get("suggest")), level)
        for deaths, words in ((30.0, "and the 350 it costs"), (5.0, "but the 350 you keep")):
            mine = [{**own[0], "sums": {"heavy_margin_death": [deaths, 30.0]}}]
            unread = str((shield_advice(mine, []) or {}).get("suggest"))
            check(words in unread and "this team" not in unread, unread)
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
        wins["rifle vs full"] = [0.0067, 0.0067, 0.0067]
        even_out = shield_advice(own, tappers) or {}
        figures = [str(w["rounds"]) for w in even_out["worth"]]
        check("0.0" in figures and "-0.0" not in figures, figures)
        wins["rifle vs full"] = [0.019, 0.028, 0.031]
        table["adjust"] = {"agent": {"Clove": -0.01}, "healer on theirs": {"yes": 0.01}}
        clove = shield_advice(own, sprayers, "Clove") or {}
        check(clove.get("pick") == "regen", clove)
        check("Playing Clove, heavy wins too little to cover the 350" in clove["suggest"], clove)
        even = [[{"sums": {"heavy_margin_kill": [20.0, 80.0]}}]]
        healed = shield_advice(own, even, "Jett", foes=("Sage",)) or {}
        check(healed.get("pick") == "heavy", "a healer on their team")
    # A shield that always comes back free costs nothing, so it wins.
    worth = {"none": 0.0, "regen": 0.01}
    check(_Credits(0.017, {"regen": 1.0}).best(worth) == "regen", "free")
    check(_Credits(0.017, {}).best(worth) == "none", "sticker price")


def _self_check() -> None:
    _check_margins()
    _check_advice()
    print("shield_pick self-check OK (margins, advice, prices)")


if __name__ == "__main__":
    _self_check()
