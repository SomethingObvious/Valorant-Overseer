# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The words and figures the lines about a player are written with."""

from __future__ import annotations

from typing import Any

from common.check import check
from peers import norms
from rounds import SIDES

SIDE_OF = {"plant_rate": "attack"}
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
    "casts_c": "C ability casts",
    "casts_q": "Q ability casts",
    "casts_e": "E ability casts",
    "casts_x": "Ultimate casts",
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
UNITS = {
    "death_t": "deaths",
    "traded_death": "deaths",
    "kill_dist_mean": "kills",
    "hs_pct": "hits",
    "plant_rate": "attack rounds",
    "force_rate": "rounds after a lost pistol",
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
ARMOR_WORD = {
    "none": "No armor",
    "light": "Light",
    "heavy": "Heavy",
    "regen": "Regen",
    "unknown": "Armor unknown",
}
MAX_GUN_ICONS = 3
_TIMED = ("first_lethal_attack", "first_lethal_defense", "death_t")
_DISTANCES = ("kill_dist_mean", "forward", "separation")
CAST_READS = ("casts_c", "casts_q", "casts_e", "casts_x")


def read_key(read: str) -> str:
    """Return a read's name without its weapon or side."""
    return "carry" if read.startswith("carry_") else read.split("|", maxsplit=1)[0]


def read_side(read: str) -> str | None:
    """Return the side that a read is about, if it is about one."""
    if "|" in read:
        return read.split("|")[1]
    if read in SIDE_OF:
        return SIDE_OF[read]
    for side in SIDES:
        if read.endswith(f"_{side}"):
            return side
    return None


def count_of(n: int, unit: str) -> str:
    """Say a number with its plural unit, made singular for one."""
    # The first s, as in "rounds after a lost pistol".
    return f"{n} {unit.replace('s', '', 1) if n == 1 else unit}"


def shield_word(option: str) -> str:
    """Say a shield option."""
    kind = option[len("shield_") :]
    if kind == "none":
        return "no armor"
    return "armor unknown" if kind == "unknown" else f"{kind} armor"


def weapon_word(option: str) -> str:
    """Say a weapon option."""
    if option == "none":
        return "no gun recorded"
    if option == "other":
        return "other weapon"
    if option == "unknown":
        return "weapon unknown"
    return "OP" if option == "operator" else option.capitalize()


def label_of(read: str) -> str:
    """Return a read's label."""
    key = read_key(read)
    return LABELS.get(key, read).format(
        side=read_side(read) or "", weapon=weapon_word(read[len("carry_") :])
    )


def bounded(read: str, value: float) -> float:
    """Keep a figure inside what its read can be."""
    key = read_key(read)
    value = max(value, 0.0)
    return value if key in _TIMED or key in _DISTANCES or key in CAST_READS else min(value, 1.0)


def figure_of(read: str, value: float) -> str:
    """Say a read's value in its own unit, to one decimal place."""
    key = read_key(read)
    if key in _TIMED:
        return f"{value / 1000:.1f}s"
    if key in _DISTANCES:
        # The game measures in centimetres, as Unreal does.
        return f"{value / 100:.1f} m"
    if key in CAST_READS:
        return f"{value:.1f}/rd"
    return f"{value:.1%}"


def gun_summary(expect: dict[str, Any], rounds: int) -> str:
    """Say the gun they buy most, or the tie for it."""
    if expect.get("weapon"):
        text = f"{weapon_word(expect['weapon'])} {expect['weapon_count']}/{rounds}"
        if expect.get("second"):
            text += f" · {weapon_word(expect['second'])} {expect['second_count']}/{rounds}"
        return text
    if expect.get("tied"):
        names = ", ".join(weapon_word(o) for o in expect["tied"])
        return f"gun tie: {names} {expect['tie_count']}/{rounds} each"
    return f"weapon unknown {expect.get('unknown', 0)}/{rounds}"


def armor_summary(expect: dict[str, Any], rounds: int) -> str:
    """Say the shield they buy most, or the tie for it."""
    if expect.get("shield_tied"):
        names = ", ".join("none" if a == "none" else a for a in expect["shield_tied"])
        return f"armor tie: {names} {expect['shield_count']}/{rounds} each"
    return f"{shield_word('shield_' + expect['shield'])} {expect['shield_count']}/{rounds}"


def tie_text(expect: dict[str, Any], rounds: int) -> str:
    """Say which guns are tied."""
    names = ", ".join(weapon_word(o) for o in expect["tied"])
    return f"Gun tie: {names} ({expect['tie_count']}/{rounds} each)"


def gun_items(pairs: list[tuple[str, Any]]) -> list[dict[str, str]]:
    """Return the guns to draw with their figures."""
    out = []
    for option, value in pairs:
        if option in ("none", "other", "unknown"):
            continue
        name = next((w for w in norms()["weapons"] if w.lower() == option), option.capitalize())
        out.append({"name": name, "value": value if isinstance(value, str) else f"{value:.0%}"})
    return out[:MAX_GUN_ICONS]


def _self_check() -> None:
    check(count_of(1, "ranked games") == "1 ranked game", "one game")
    check(count_of(1, "kills read") == "1 kill read", "one kill")
    check(count_of(1, "attack rounds") == "1 attack round", "one attack round")
    check(count_of(1, UNITS["force_rate"]) == "1 round after a lost pistol", "one round")
    check(count_of(2, "rounds") == "2 rounds", "two rounds")
    check(bounded("casts_e", 2.2) == 2.2 and bounded("casts_e", -0.5) == 0.0)
    check(
        bounded("forward|defense", 3920.0) == 3920.0 and bounded("separation|attack", -5.0) == 0.0
    )
    check(figure_of("casts_e", 1.85) == "1.9/rd" and figure_of("casts_x", 0.12) == "0.1/rd")
    check(
        figure_of("carry_bulldog", 0.0023) == "0.2%"
        and figure_of("forward|defense", 3920.0) == "39.2 m"
    )
    check(figure_of("first_lethal_defense", 33620.0) == "33.6s")
    print("wording self-check OK (counts)")


if __name__ == "__main__":
    _self_check()
