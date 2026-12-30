# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Each line's headline and evidence, and which few lines the panel shows."""

from __future__ import annotations

from typing import Any

from likely_buy import BUY_KNOWN
from peers import flag_bar, is_ready
from rounds import SIDEARMS
from wording import (
    KIND_SHORT,
    SPECIAL,
    UNITS,
    armor_summary,
    count_of,
    figure_of,
    gun_summary,
    label_of,
    read_key,
    read_side,
    shield_word,
    tie_text,
    weapon_word,
)

ROUND_KINDS = ("pistol", "after_lost_pistol")
MIN_NOW_ROUNDS = 6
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
    "casts_c": 2,
    "casts_q": 2,
    "casts_e": 2,
    "casts_x": 2,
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
    "casts_c": "utility",
    "casts_q": "utility",
    "casts_e": "utility",
    "casts_x": "ultimate",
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
    ("casts_c", 1): "Uses {ability} more than peers",
    ("casts_c", -1): "Uses {ability} less than peers",
    ("casts_q", 1): "Uses {ability} more than peers",
    ("casts_q", -1): "Uses {ability} less than peers",
    ("casts_e", 1): "Uses {ability} more than peers",
    ("casts_e", -1): "Uses {ability} less than peers",
    ("casts_x", 1): "Uses {ability} more than peers",
    ("casts_x", -1): "Holds {ability} longer than peers",
}
_CAST_FALLBACK = {
    "casts_c": "C ability",
    "casts_q": "Q ability",
    "casts_e": "E ability",
    "casts_x": "ultimate",
}
PISTOL_GUNS = frozenset(gun.lower() for gun in SIDEARMS)
MAX_SHOWN = 2
MAJORITY = 0.6
CARRY_MIN_ROUNDS = 8
BUY_ROUNDS, BUY_MATCHES = 10, 5


def _agreeing(row: dict[str, Any]) -> int:
    """Return how many games put a player on the side of their peers that the read does."""
    n, positive = int(row["contributing"]), int(row.get("positive") or 0)
    return positive if float(row["z"]) > 0 else n - positive


def _behaviour_pick(
    row: dict[str, Any], side: str | None, round_kind: str | None
) -> tuple[float, str] | None:
    """Return how much a habit is worth showing and its theme, or None for one left out."""
    if not row.get("flag") or not row.get("persisted"):
        return None
    z, n, key = float(row["z"]), int(row["contributing"]), read_key(row["read"])
    own = read_side(row["read"])
    if _agreeing(row) < MAJORITY * n or (side and own and own != side):
        return None
    if key == "carry":
        family = SPECIAL.get(row["read"][len("carry_") :])
        rounds = float(row["value"]) * int(row["count"])
        if z <= 0 or family in (None, "SMG") or rounds < CARRY_MIN_ROUNDS or round_kind == "pistol":
            return None
    priority = PRIORITY.get(key, 0)
    if key == "force_rate" and round_kind == "after_lost_pistol":
        priority = 3
    if priority < 2:
        return None
    return 10 * priority + min(2.0, abs(z) / flag_bar(n)), THEME[key]


def _equipment_pick(
    row: dict[str, Any], round_kind: str | None
) -> tuple[float, dict[str, Any]] | None:
    """Return how much a buy is worth showing, with the gun or shield that stands out."""
    kind, rounds, matches = row["read"], int(row["count"]), int(row["contributing"])
    if round_kind and kind in ROUND_KINDS and kind != round_kind:
        return None
    known = 1 - int(row.get("unknown_weapons") or 0) / max(1, rounds)
    if rounds < BUY_ROUNDS or matches < BUY_MATCHES or known < BUY_KNOWN:
        return None
    best: tuple[float, dict[str, Any]] | None = None
    for what, options in (("weapon", row["weapons"]), ("shield", row["shields"])):
        for o in options:
            if o.get("peers") is None:
                continue
            read = f"{kind}_{o['option']}" if what == "weapon" else f"{kind}_shield_{o['option']}"
            priority = (_gun_priority if what == "weapon" else _shield_priority)(kind, o)
            if not priority or not is_ready(read, row.get("band"), matches):
                continue
            if kind == round_kind:
                priority = min(3, priority + 1)
            score = 10 * priority + min(2.0, _gap(o) / 10)
            if best is None or score > best[0]:
                pick = {"option": o["option"], "count": int(o["count"]), "peers": float(o["peers"])}
                best = score, {"kind": what, **pick}
    return best


def _gap(option: dict[str, Any]) -> float:
    return (float(option["share"]) - float(option["peers"])) * 100


def _gun_priority(kind: str, gun: dict[str, Any]) -> int:
    """Rank a gun carried far more than peers do, or 0 for one that isn't."""
    share, count, family = float(gun["share"]), int(gun["count"]), SPECIAL.get(gun["option"])
    if family == "SMG" and kind in ("low", "mid"):
        # An SMG with under 3,900 in equipment is the ordinary half buy.
        return 0
    if family:
        odd = share >= 0.15 and count >= 5 and _gap(gun) >= 10
        return 3 if odd and share >= 2 * float(gun["peers"]) else 0
    if gun["option"] in PISTOL_GUNS and kind in ROUND_KINDS:
        odd = share >= 0.65 and count >= 8 and _gap(gun) >= 20
        return (3 if kind == "after_lost_pistol" else 2) if odd else 0
    return 0


def _shield_priority(kind: str, shield: dict[str, Any]) -> int:
    return 2 if kind != "low" and float(shield["share"]) >= 0.75 and _gap(shield) >= 20 else 0


def on_map_text(count: int, map_name: str) -> str:
    """Format an optional map-match count suffix when a map name is known."""
    return f" · {count} on {map_name}" if map_name else ""


def _positional_evidence(row: dict[str, Any], map_name: str) -> str:
    read = row["read"]
    parts = []
    if row.get("value") is not None:
        val = figure_of(read, float(row["value"]))
        peers = row.get("peers")
        parts.append(
            f"{val} vs peers' {figure_of(read, float(peers))}" if peers is not None else val
        )
    parts.append(count_of(int(row.get("contributing") or row.get("count") or 0), "games"))
    return " · ".join(parts) + on_map_text(int(row.get("on_map") or 0), map_name)


def _show_behaviour(row: dict[str, Any], map_name: str) -> None:
    """Write a habit's words for the panel."""
    read = row["read"]
    key = read_key(read)
    row["shown"] = SHOWN[(key, 1 if float(row["z"]) > 0 else -1)].format(
        side=read_side(read) or "",
        weapon=weapon_word(read[len("carry_") :]),
        ability=str(row.get("ability") or _CAST_FALLBACK.get(key, "")),
    )
    if row["kind"] == "tendency" and row.get("peers") is not None:
        row["figure"] = _against_peers(row)
    else:
        row["figure"] = _positional_evidence(row, map_name)


def _against_peers(row: dict[str, Any]) -> str:
    read, peers = row["read"], row.get("peers")
    return (
        figure_of(read, float(row["value"]))
        + (f" vs peers' {figure_of(read, float(peers))}" if peers is not None else "")
        + f" · {count_of(row['count'], UNITS.get(read, 'rounds'))}"
    )


def _show_equipment(row: dict[str, Any], pick: dict[str, Any]) -> None:
    """Write a buy's words for the panel."""
    if pick["kind"] == "weapon":
        what = weapon_word(pick["option"])
    else:
        what = shield_word("shield_" + pick["option"]).capitalize()
    rounds = int(row["count"])
    row["shown"] = f"{what} {KIND_SHOWN[row['read']]}"
    row["figure"] = (
        f"{pick['count']}/{rounds} rounds ({pick['count'] / rounds:.0%})"
        f" · peers {pick['peers']:.0%}"
    )
    row["pick"] = pick


def _select(
    rows: list[dict[str, Any]], map_name: str, side: str | None, round_kind: str | None
) -> None:
    """Mark the few lines the panel shows, at most one to a theme."""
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
            if pick := _behaviour_pick(row, side, round_kind):
                _show_behaviour(row, map_name)
                picks.append((*pick, row))
        elif row["kind"] == "buy" and (gear := _equipment_pick(row, round_kind)):
            _show_equipment(row, gear[1])
            picks.append((gear[0], "equipment", row))
    picks.sort(key=lambda pick: -pick[0])
    themes: set[str] = set()
    for _, theme, row in picks:
        if len(themes) < MAX_SHOWN and theme not in themes:
            row["show"], row["rank"] = True, len(themes)
            themes.add(theme)


def _headline(row: dict[str, Any], map_name: str) -> tuple[str, str]:
    """Return a line's headline and the evidence under it."""
    kind, read = row["kind"], row["read"]
    if kind == "positional":
        return label_of(read), _positional_evidence(row, map_name)
    if kind == "buy":
        return _buy_headline(row)
    if kind == "style":
        way, same = "above", int(row["positive"])
        if float(row["value"]) <= 0:
            way, same = "at or below", int(row["count"]) - same
        base = f"{way} peers {same}/{count_of(int(row['count']), 'games')}"
        unit_read = row.get("unitRead")
        if unit_read and row.get("displayValue") is not None and row.get("peers") is not None:
            own = figure_of(str(unit_read), float(row["displayValue"]))
            peers = figure_of(str(unit_read), float(row["peers"]))
            prefix = (
                f"first fight {own} vs {peers}" if read == "pace" else f"{own} vs peers' {peers}"
            )
            base = f"{prefix} · {base}"
        return str(row["words"]), base
    if read == "carried":
        guns = (f"{weapon_word(o['option'].lower())} {o['share']:.0%}" for o in row["options"])
        return "Recorded weapons: " + ", ".join(guns), count_of(row["count"], "rounds")
    if read == "agents":
        played = (f"{o['option']} {o['count']}/{row['count']}" for o in row["options"])
        return "Recent agents: " + ", ".join(played), ""
    if read == "party":
        together = round(float(row["value"]) * row["count"])
        return f"Queued with others: {together}/{count_of(row['count'], 'games')}", ""
    if row.get("ability"):
        return f"{row['ability']} casts", _against_peers(row)
    return label_of(read), _against_peers(row)


def _buy_headline(row: dict[str, Any]) -> tuple[str, str]:
    expect, rounds = row["expect"], int(row["count"])
    headline = (
        f"{KIND_SHORT[row['read']]}: {gun_summary(expect, rounds)}"
        f" · {armor_summary(expect, rounds)}"
    )
    if expect["tied"]:
        return headline, tie_text(expect, rounds)
    gun = expect["weapon"]
    peer = next((w["peers"] for w in row["weapons"] if w["option"] == gun), None)
    evidence = f"{weapon_word(gun)}: peers {peer:.0%} · " if peer is not None else ""
    evidence += f"avg spend {row['spent']:,}"
    return headline, evidence + (f" vs {row['peers_spent']:,}" if row["peers_spent"] else "")


def present_lines(
    rows: list[dict[str, Any]], map_name: str, *, side: str | None, round_kind: str | None
) -> list[dict[str, Any]]:
    """Write each line's headline and evidence, and put the ones to show first."""
    for row in rows:
        size = row["value"] if row["kind"] == "style" else row.get("z") or 0.0
        row["strength"] = round(abs(float(size)), 2)
        headline, evidence = _headline(row, map_name)
        row["headline"], row["evidence"] = headline, evidence[:1].upper() + evidence[1:]
        if row.get("ends"):
            if row["kind"] == "style":
                unit_read = row.get("unitRead")
                if unit_read and row.get("displayValue") is not None:
                    row["low"], row["high"] = (figure_of(str(unit_read), v) for v in row["ends"])
                    row["own"] = figure_of(str(unit_read), float(row["displayValue"]))
                else:
                    row["low"], row["high"] = (f"{float(v):+.1f} SD" for v in row["ends"])
                    row["own"] = f"{float(row['value']):+.1f} SD"
            else:
                row["low"], row["high"] = (figure_of(row["read"], v) for v in row["ends"])
                row["own"] = figure_of(row["read"], float(row["value"]))
    order = {"tendency": 0, "positional": 0, "style": 1, "buy": 2, "record": 3}
    rows.sort(
        key=lambda row: (
            not row.get("flag", False),
            order[row["kind"]],
            -float(row["strength"]),
            row["kind"] == "record" and row["read"] not in ("carried", "agents", "party"),
        )
    )
    _select(rows, map_name, side, round_kind)
    rows.sort(
        key=lambda row: (
            not row["show"],
            row["kind"] != "style",
            not row.get("flag", False),
            -float(row["strength"]),
        )
    )
    return rows
