# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The panel's Tendencies section, and the row tags it gives."""

from __future__ import annotations

from typing import Any

from common.check import check
from likely_buy import forecast_block
from line_picks import MIN_NOW_ROUNDS, ROUND_KINDS
from peers import curve_for, curve_shape, norms, percentile, spread, z_at
from player_lines import AXES
from wording import (
    ARMOR_WORD,
    bounded,
    count_of,
    figure_of,
    gun_items,
    label_of,
    read_key,
    read_side,
    weapon_word,
)

OTHER_ROUND = "other"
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
    "casts_c",
    "casts_q",
    "casts_e",
    "casts_x",
)
_BASIC_UTIL = frozenset({"casts_c", "casts_q", "casts_e"})
_CAST_SLOT = {
    "casts_c": ("C", "C ability"),
    "casts_q": ("Q", "Q ability"),
    "casts_e": ("E", "E ability"),
    "casts_x": ("X", "ultimate"),
}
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
    **dict.fromkeys(
        _CAST_SLOT,
        (
            "Uses {ability} more than {p} of peers",
            "Uses {ability} less than {p} of peers",
        ),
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
    **dict.fromkeys(
        _BASIC_UTIL,
        (
            "Uses {ability} heavily",
            "Rarely uses {ability}",
            "Tends to use {ability} more",
            "Tends to use {ability} less",
        ),
    ),
    "casts_x": (
        "Uses {ability} often",
        "Holds {ability}",
        "Tends to use {ability} often",
        "Tends to hold {ability}",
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
    **dict.fromkeys(_BASIC_UTIL, ("less util", "more util")),
    "casts_x": ("holds ult", "uses ult"),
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
    **dict.fromkeys(_BASIC_UTIL, ("heavy util", "light util")),
    "casts_x": ("frequent ult", "holds ult"),
}
HABIT_TAG_MEANS = "Past three in four players on the same agent at the same rank."
BLOCK_LABEL = {
    "pistol": "Pistol",
    "after_lost_pistol": "After pistol loss",
    "full": "With 3,900+ gear",
}
TOO_LITTLE = {
    "pistol": "Too little pistol history.",
    "after_lost_pistol": "Too little post-loss history.",
}
_FIRST_FIGHT = ("first_lethal_attack", "first_lethal_defense")


def _pct(row: dict[str, Any]) -> float:
    pct = row.get("pct")
    return 0.5 if pct is None else float(pct)


def _ordinal(share: float) -> str:
    n = max(1, min(99, round(share * 100)))
    teens = range(10, 21)
    suffix = "th" if n % 100 in teens else {1: "st", 2: "nd", 3: "rd"}.get(n % 10, "th")
    return f"{n}{suffix}"


def _beyond(row: dict[str, Any]) -> float:
    pct = _pct(row)
    return pct if float(row.get("z") or 0.0) > 0 else 1 - pct


def _curve_figures(row: dict[str, Any]) -> dict[str, str]:
    if (
        row["kind"] not in ("tendency", "positional")
        or row.get("sd") is None
        or row.get("peers") is None
    ):
        return {"low": "", "high": "", "own": ""}
    read, band_name = row["read"], row.get("band")
    shape = curve_shape(read, band_name)
    # A measured curve is drawn in mean z, a normal one in mean z over the spread.
    scale = 1.0 if shape["curve"] else spread(read, band_name, int(row["contributing"]))
    peers, sd = float(row["peers"]), float(row["sd"])
    low, high = (
        figure_of(read, bounded(read, peers + end * scale * sd))
        for end in (shape["lo"], shape["hi"])
    )
    return {"low": low, "high": high, "own": figure_of(read, float(row["value"]))}


def _ability_name(row: dict[str, Any], key: str) -> str:
    return str(row.get("ability") or "") if key in _CAST_SLOT else ""


def _habit_line(row: dict[str, Any], *, other: bool, is_self: bool) -> dict[str, Any]:
    read, key = row["read"], read_key(row["read"])
    z = float(row.get("z") or 0.0)
    side = read_side(read) or ""
    ability = _ability_name(row, key) or (_CAST_SLOT[key][1] if key in _CAST_SLOT else "")
    beyond = _beyond(row)
    share = f"{beyond:.0%}"
    n, positive = int(row["contributing"]), int(row.get("positive") or 0)
    same = positive if z > 0 else n - positive
    forms4 = HABIT_WORDS.get(key, (label_of(read),) * 4)
    strong = beyond >= HABIT_STRONG
    words = forms4[(0 if strong else 2) + (0 if z > 0 else 1)].format(side=side, ability=ability)
    forms = PCT_WORDS.get(key)
    evidence = (
        forms[0 if z > 0 else 1].format(p=share, side=side, ability=ability)
        if forms
        else f"{share} of peers {'below' if z > 0 else 'above'}"
    )
    if row["kind"] in ("tendency", "positional") and row.get("peers") is not None:
        evidence += (
            f" · {figure_of(read, float(row['value']))} vs {figure_of(read, float(row['peers']))}"
        )
    if row.get("flag"):
        evidence += f" · {same}/{n} games"
    suggest = str(row.get("suggest") or "") if row.get("flag") and not other and not is_self else ""
    return {
        "read": key,
        "word": HABIT_TAGS.get(key, ("", ""))[0 if z > 0 else 1] if strong else "",
        "headline": words,
        "evidence": evidence,
        "suggest": suggest,
        **_curve_figures(row),
        "peers": "",
        "share": _ordinal(_pct(row)),
        "pct": _pct(row),
        "pos": float(row.get("pos") or 0.0),
        "left": AXIS_ENDS.get(key, ("below peers", "above peers"))[0],
        "right": AXIS_ENDS.get(key, ("below peers", "above peers"))[1],
        **curve_shape(read, row.get("band")),
    }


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
    shape = curve_shape("pace", band_name)
    scale = 1.0 if shape["curve"] else spread(key, band_name, n)

    def at(end: float) -> float:
        # A sooner first fight is the aggressive side, so the share turns over.
        share = 1 - percentile(end * scale, key, band_name, n)
        times = [
            float(r["peers"])
            + z_at(share, r["read"], r.get("band"), int(r["contributing"])) * float(r["sd"])
            for r in sides
        ]
        return bounded(sides[0]["read"], sum(times) / len(times))

    def mean_of(field: str) -> float:
        return sum(float(r[field]) for r in sides) / len(sides)

    read = sides[0]["read"]
    return {
        "low": figure_of(read, at(shape["lo"])),
        "high": figure_of(read, at(shape["hi"])),
        "own": figure_of(read, mean_of("value")),
        "peers": figure_of(read, mean_of("peers")),
    }


def _tag(rows: list[dict[str, Any]]) -> dict[str, Any] | None:
    pace = next((r for r in rows if r["kind"] == "style" and r["read"] == "pace"), None)
    if pace is None:
        return None
    pct = _pct(pace)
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
        "evidence": f"{where} · {count_of(n, 'games')}",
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
        **curve_shape("pace", pace.get("band")),
    }


def _habits(rows: list[dict[str, Any]], side: str | None, *, is_self: bool) -> list[dict[str, Any]]:
    picks = []
    for row in rows:
        if row["kind"] not in ("tendency", "positional") or not row.get("persisted"):
            continue
        if read_key(row["read"]) not in HABIT_READS:
            continue
        if _beyond(row) < HABIT_MILD and not row.get("flag"):
            continue
        own = read_side(row["read"])
        other = bool(side and own and own != side)
        picks.append((not row.get("flag"), other, -abs(float(row.get("z") or 0.0)), row))
    picks.sort(key=lambda p: (p[0], p[1], p[2]))
    chosen: list[dict[str, Any]] = []
    for _, other, _, row in picks:
        key = read_key(row["read"])
        if key in _BASIC_UTIL and not _ability_name(row, key):
            continue
        chosen.append(_habit_line(row, other=other, is_self=is_self))
    return chosen


def _block(row: dict[str, Any], family: str) -> dict[str, Any]:
    """Return what they bought in the past rounds of one family."""
    expect, rounds = row["expect"], int(row["count"])
    pick = (row.get("pick") if row.get("show") else None) or {}

    def share(kind: str, option: str, count: int) -> str:
        # The gun or shield the panel shows says how far from peers it is.
        if (pick.get("kind"), pick.get("option")) != (kind, option):
            return ""
        return f" ({count / rounds:.0%}) · peers {pick['peers']:.0%}"

    gun, second = expect["weapon"], expect["second"]
    if expect["tied"]:
        each = f"{expect['tie_count']}/{rounds}"
        guns = f"{' / '.join(weapon_word(o) for o in expect['tied'])}: {each} each"
        pairs = [(o, each) for o in expect["tied"]]
    elif gun:
        pairs = [(gun, f"{expect['weapon_count']}/{rounds}")]
        guns = f"{weapon_word(gun)} {pairs[0][1]}{share('weapon', gun, expect['weapon_count'])}"
        if second:
            pairs.append((second, f"{expect['second_count']}/{rounds}"))
            guns += f" · {weapon_word(second)} {pairs[1][1]}"
    else:
        guns, pairs = f"Weapon unknown {expect['unknown']}/{rounds}", []
    held, count = expect["shield"], expect["shield_count"]
    if expect["shield_tied"]:
        first, *others = (ARMOR_WORD[a] for a in expect["shield_tied"])
        names = " / ".join([first, *(a.lower() for a in others)])
        armor = f"{names}: {count}/{rounds} each"
    else:
        armor = f"{ARMOR_WORD[held]} {count}/{rounds}{share('shield', held, count)}"
    return {
        "label": f"{BLOCK_LABEL[family]} · {rounds} past rounds",
        "guns": guns,
        "armor": armor,
        "items": gun_items(pairs),
    }


def _footer(matches: int, agent: str, on_agent: int, *, agents_known: bool) -> str:
    said = f"Last {count_of(matches, 'ranked games')}"
    if not agent or not matches or not agents_known:
        return said
    if on_agent in (0, matches):
        return f"{said} · {'all' if on_agent else 'none'} on {agent}"
    return f"{said} · {agent} {on_agent}/{matches}"


def _main(rows: list[dict[str, Any]], *, is_self: bool) -> dict[str, Any] | None:
    """Return the shown line about their gear, if there is one."""
    shown = sorted((r for r in rows if r.get("show") and "rank" in r), key=lambda r: r["rank"])
    for r in shown:
        gear = r["kind"] == "buy" and r["read"] not in ROUND_KINDS
        if gear or read_key(r["read"]) in ("carry", "force_rate"):
            return {
                "headline": r["shown"],
                "evidence": r["figure"],
                "suggest": "" if is_self else r.get("suggest") or "",
            }
    return None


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
    reading: bool,
    likely: dict[str, Any] | None,
) -> dict[str, Any]:
    """Compose the panel's Tendencies section from a player's lines."""
    min_read = int(norms()["min_read"])
    footer = _footer(matches, agent, on_agent, agents_known=agents_known)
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
        if reading:
            out["empty"] = f"Reading {'your' if is_self else 'their'} games."
            out["footer"] = footer if matches else None
        return out

    out["tag"] = _tag(rows)
    out["habits"] = _habits(rows, side, is_self=is_self)
    out["main"] = _main(rows, is_self=is_self)
    family = round_kind if round_kind in ROUND_KINDS else None
    if family is None and likely is not None and not is_self:
        out["buy"] = forecast_block(likely)
    elif round_kind == OTHER_ROUND and not after_pistol and not out["main"] and not is_self:
        family = "full"
    if family:
        row = next((r for r in rows if r["kind"] == "buy" and r["read"] == family), None)
        if row is not None and int(row["count"]) >= MIN_NOW_ROUNDS:
            out["buy"] = _block(row, family)
        elif family in TOO_LITTLE and not out["main"]:
            out["empty"] = TOO_LITTLE[family]
    if not any(out[part] for part in ("tag", "habits", "main", "buy", "empty")):
        out["empty"] = f"No strong read for {side}." if side else "No strong read."
    return out


def card_tags(card: dict[str, Any]) -> list[dict[str, str]]:
    """Return a row tag for each strong read in a Tendencies section, once per word."""
    habits: list[dict[str, Any]] = []
    has_util = False
    for found in card.get("habits") or []:
        if len(habits) >= MAX_HABITS:
            break
        key = str((found or {}).get("read") or "")
        if key in _BASIC_UTIL:
            if has_util:
                continue
            has_util = True
        habits.append(found)
    out: list[dict[str, str]] = []
    for found in [card.get("tag"), *habits]:
        word = str((found or {}).get("word") or "")
        if word and all(t["tag"] != word for t in out):
            evidence = str(found.get("evidence") or "") if found else ""
            out.append({"tag": word, "why": evidence, "means": HABIT_TAG_MEANS, "kind": "Tendency"})
    return out


def _self_check() -> None:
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
    check(_beyond({"pct": 0.0, "z": -3.0}) == 1.0, "0 is the lowest, not the middle")
    util_rows = [
        {
            "kind": "tendency",
            "read": slot,
            "persisted": True,
            "flag": True,
            "z": z,
            "pct": pct,
            "pos": z,
            "contributing": 10,
            "positive": 9,
            "value": 1.2,
            "peers": 0.8,
            "sd": 0.2,
            "band": "silver-gold",
            **({"ability": name} if name else {}),
        }
        for slot, z, pct, name in (
            ("casts_e", 1.8, 0.91, "Recon Bolt"),
            ("casts_c", 1.1, 0.82, "Owl Drone"),
            ("casts_x", -1.4, 0.14, "Hunter's Fury"),
        )
    ]
    shown = _habits(util_rows, None, is_self=False)
    check(
        [h["headline"] for h in shown]
        == ["Uses Recon Bolt heavily", "Holds Hunter's Fury", "Uses Owl Drone heavily"],
        shown,
    )
    check([h["read"] for h in shown] == ["casts_e", "casts_x", "casts_c"], shown)
    check(
        [t["tag"] for t in card_tags({"tag": None, "habits": shown})] == ["heavy util", "holds ult"]
    )
    unnamed = [{k: v for k, v in row.items() if k != "ability"} for row in util_rows]
    generic = _habits(unnamed, None, is_self=False)
    check([h["headline"] for h in generic] == ["Holds ultimate"], generic)
    print("tendency_panel self-check OK (row tags, the lowest peer, ability habits)")


if __name__ == "__main__":
    _self_check()
