# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Tags the app works out for itself, from fields the board already has."""

from __future__ import annotations

import math
from typing import TYPE_CHECKING, Any

from common.check import check

if TYPE_CHECKING:
    from collections.abc import Iterator

WEAPONS: tuple[tuple[str, str, float, int], ...] = (
    ("Operator", "op", 0.08, 4),
    ("Outlaw", "outlaw", 0.05, 3),
    ("Marshal", "marshal", 0.15, 3),
    ("Judge", "judge", 0.15, 3),
    ("Bucky", "bucky", 0.15, 3),
    ("Odin", "odin", 0.15, 3),
    ("Ares", "ares", 0.15, 3),
    ("Spectre", "spectre", 0.30, 6),
)

ENTRY_SHARE = 0.30
# The share of lost pistol rounds they bought a gun after. At or over it they
# force and under it they save, so everybody with one on record is one or the
# other and a team's two counts add up to the team.
FORCE_SHARE = 0.5
ENOUGH_ROUNDS = 30
ONE_TRICK_SHARE = 0.75
CLUTCH_RATE = 0.4

MEANS: dict[str, str] = {
    **{
        tag: f"Carried the {weapon} in at least {round(share * 100)}% of their rounds."
        for weapon, tag, share, _ in WEAPONS
    },
    "sheriff": "At least 15% of their kills were with the Sheriff.",
    "entry": f"In the round's first fight in at least {round(ENTRY_SHARE * 100)}% of their "
    "rounds, won or lost.",
    "forces": "Bought a gun after at least half of their lost pistol rounds.",
    "saves": "Saved after more than half of their lost pistol rounds.",
    "one-trick": f"Played this agent in at least {round(ONE_TRICK_SHARE * 100)}% of their "
    "recent games.",
    "off main": "Not one of the 3 agents they played most in their recent games.",
    "hot": "Won at least their last 3 games in a row.",
    "cold": "Lost at least their last 3 games in a row.",
    "rival": "Played against you at least 3 times before.",
    "deranked": "At least 3 ranks higher last act than now.",
    "clutch": "Won at least 3 rounds as the last one alive, and 2 for every 5 recent games.",
    "aced": "Killed all 5 enemies in one round in their recent games.",
    "planter": "Planted the spike in at least 30% of their attack rounds.",
    "strong map": "Won at least 67% of at least 3 recent games on this map.",
    "teammate": "On your team at least twice before.",
}

KIND: dict[str, str] = {
    **{tag: "Weapon" for _, tag, _, _ in WEAPONS},
    "sheriff": "Weapon",
    "entry": "Duels",
    "clutch": "Duels",
    "aced": "Duels",
    "planter": "Duels",
    "forces": "Economy",
    "saves": "Economy",
    "one-trick": "Agent",
    "off main": "Agent",
    "hot": "Form",
    "cold": "Form",
    "rival": "History",
    "teammate": "History",
    "deranked": "Rank",
    "strong map": "Map",
}

_WITHOUT_READS = ("encounter", "leaderboard", "rankTier", "previousRankTier", "previousRank")

LEADERBOARD_MEANS = "Their place on the regional leaderboard."


def _tag(tag: str, why: str) -> dict[str, str]:
    ranked = tag.startswith("#")
    means = MEANS.get(tag, LEADERBOARD_MEANS if ranked else "")
    return {"tag": tag, "why": why, "means": means, "kind": KIND.get(tag, "Rank" if ranked else "")}


def _weapon_tags(h: dict[str, Any], rounds: int, last: str) -> Iterator[dict[str, str]]:
    carried = h.get("carried") or {}
    for weapon, tag, share, least in WEAPONS:
        n = int(carried.get(weapon) or 0)
        if rounds and n >= least and n / rounds >= share:
            yield _tag(tag, f"Carried the {weapon} in {n} of {rounds} rounds over {last}")
    kills = int(h.get("kills") or 0)
    sheriff = int((h.get("killsWith") or {}).get("Sheriff") or 0)
    if kills >= 20 and sheriff >= 5 and sheriff / kills >= 0.15:
        yield _tag("sheriff", f"{sheriff} of their {kills} kills with the Sheriff")


def _round_tags(h: dict[str, Any], rounds: int) -> Iterator[dict[str, str]]:
    first, died = int(h.get("firstBloods") or 0), int(h.get("firstDeaths") or 0)
    if rounds >= ENOUGH_ROUNDS and (first + died) / rounds >= ENTRY_SHARE:
        yield _tag(
            "entry",
            f"In the round's first fight {first + died} times in {rounds} rounds and won {first}",
        )
    lost, forced = int(h.get("lostPistols") or 0), int(h.get("forced") or 0)
    pistols = f"{lost} lost pistol {'round' if lost == 1 else 'rounds'}"
    if lost and forced / lost >= FORCE_SHARE:
        yield _tag("forces", f"Bought a gun after {forced} of {pistols}")
    elif lost:
        yield _tag("saves", f"Saved after {lost - forced} of {pistols}")


def _agent_tags(p: dict[str, Any], matches: int, last: str) -> Iterator[dict[str, str]]:
    agent = p.get("agent")
    top = [a for a in p.get("topAgents") or [] if isinstance(a, dict) and a.get("agent")]
    # "Unknown" is one valorant-api doesn't list yet, which can be their main.
    if not agent or agent == "Unknown" or matches < 3 or not top:
        return
    played = {str(a["agent"]): int(a.get("games") or 0) for a in top}
    on = min(played.get(agent, 0), matches)
    if on / matches >= ONE_TRICK_SHARE:
        yield _tag("one-trick", f"{agent} in {on} of {last}")
    elif agent not in played:
        yield _tag("off main", f"{agent} isn't one they play most, mostly {top[0]['agent']}")


def _standing_tags(p: dict[str, Any], enc: dict[str, Any]) -> Iterator[dict[str, str]]:
    """Give the tags for their form, your games against them, and their rank."""
    streak = p.get("streak") or {}
    run = int(streak.get("count") or 0)
    if run >= 3:
        won = str(streak.get("type") or "").upper().startswith("W")
        yield _tag("hot" if won else "cold", f"{'Won' if won else 'Lost'} their last {run} games")
    against = int(enc.get("againstCount") or 0)
    if against >= 3:
        record = f"{int(enc.get('winsAgainst') or 0)}W-{int(enc.get('lossesAgainst') or 0)}L"
        yield _tag("rival", f"Against you {against} times before, {record}")
    place = int(p.get("leaderboard") or 0)
    if place > 0:
        yield _tag(f"#{place}", f"#{place} on the leaderboard")
    now, before = int(p.get("rankTier") or 0), int(p.get("previousRankTier") or 0)
    if now >= 3 and before >= now + 3:
        yield _tag("deranked", f"Was {p.get('previousRank')} last act")


def _feat_tags(h: dict[str, Any], rounds: int, matches: int, last: str) -> Iterator[dict[str, str]]:
    clutches = int(h.get("clutches") or 0)
    if clutches >= max(3, math.ceil(matches * CLUTCH_RATE)):
        yield _tag("clutch", f"Won {clutches} clutches in {last}")
    aces = int(h.get("aces") or 0)
    if aces:
        yield _tag("aced", f"Aced {'once' if aces == 1 else f'{aces} times'} in {last}")
    plants = int(h.get("plants") or 0)
    if rounds >= ENOUGH_ROUNDS and plants >= 4 and plants / (rounds / 2) >= 0.3:
        yield _tag("planter", f"Planted the spike {plants} times in {last}")


def _map_tags(here: dict[str, Any], map_name: str | None) -> Iterator[dict[str, str]]:
    games, rate = int(here.get("games") or 0), int(here.get("winRate") or 0)
    if map_name and games >= 3 and rate >= 67:
        yield _tag("strong map", f"Won {rate}% of their last {games} games on {map_name}")


def tags_for(p: dict[str, Any], map_name: str | None) -> list[dict[str, str]]:
    """Every tag this player has earned, most useful first."""
    if p.get("readsReady") is False:
        # The rest come from their games, which aren't all read yet.
        p = {key: p.get(key) for key in _WITHOUT_READS}
    h = p.get("habits") or {}
    rounds, matches = int(h.get("rounds") or 0), int(h.get("matches") or 0)
    last = "their last game" if matches == 1 else f"their last {matches} games"
    enc = p.get("encounter") or {}
    out = [
        *_weapon_tags(h, rounds, last),
        *_round_tags(h, rounds),
        *_agent_tags(p, matches, last),
        *_standing_tags(p, enc),
        *_feat_tags(h, rounds, matches, last),
        *_map_tags(p.get("mapWinRate") or {}, map_name),
    ]
    together = int(enc.get("withCount") or 0)
    if together >= 2:
        out.append(_tag("teammate", f"On your side {together} times before"))
    return out


def attach(board: dict[str, Any]) -> dict[str, Any]:
    """Tags every player on the board, and drops the raw habits they came from."""
    for p in board.get("players") or []:
        if isinstance(p, dict):
            p["autoTags"] = tags_for(p, board.get("map"))
            p.pop("habits", None)
    return board


def _self_check() -> None:
    base: dict[str, Any] = {
        "agent": "Jett",
        "topAgents": [{"agent": "Jett", "games": 5}],
        "habits": {
            "matches": 5,
            "rounds": 110,
            "carried": {"Operator": 31, "Vandal": 60, "Outlaw": 2},
            "kills": 90,
            "killsWith": {"Operator": 30, "Vandal": 55, "Sheriff": 5},
            "lostPistols": 4,
            "forced": 3,
            "firstBloods": 24,
            "firstDeaths": 10,
            "clutches": 1,
            "aces": 0,
            "plants": 2,
        },
        "streak": {"type": "W", "count": 4},
        "encounter": {"againstCount": 5, "winsAgainst": 1, "lossesAgainst": 4},
        "mapWinRate": {"games": 3, "winRate": 67},
        "rankTier": 14,
        "previousRankTier": 18,
        "previousRank": "Platinum 3",
    }
    tags = [t["tag"] for t in tags_for(base, "Ascent")]
    check(
        tags
        == [
            "op",
            "entry",
            "forces",
            "one-trick",
            "hot",
            "rival",
            "deranked",
            "strong map",
        ],
        tags,
    )
    check("outlaw" not in tags and "sheriff" not in tags, tags)

    # Forcing and saving are an either-or once a pistol has been lost, with
    # half and over as forcing, and nothing to go on means neither.
    def econ(lost: int, forced: int) -> list[str]:
        habits = {**base["habits"], "lostPistols": lost, "forced": forced}
        tagged = tags_for({**base, "habits": habits}, None)
        return [t["why"] for t in tagged if t["tag"] in ("forces", "saves")]

    check(econ(4, 0) == ["Saved after 4 of 4 lost pistol rounds"])
    check(econ(4, 1) == ["Saved after 3 of 4 lost pistol rounds"])
    check(econ(4, 2) == ["Bought a gun after 2 of 4 lost pistol rounds"])
    check(econ(1, 1) == ["Bought a gun after 1 of 1 lost pistol round"])
    check(econ(0, 0) == [])

    off = {**base, "agent": "Sage"}
    check("off main" in [t["tag"] for t in tags_for(off, None)])
    unlisted = tags_for({**base, "agent": "Unknown"}, None)
    check(not {"off main", "one-trick"} & {t["tag"] for t in unlisted}, unlisted)
    thin = {**off, "habits": {**base["habits"], "matches": 2}}
    check("off main" not in [t["tag"] for t in tags_for(thin, None)])

    def deep(on: int, clutches: int) -> list[str]:
        habits = {**base["habits"], "matches": 20, "clutches": clutches}
        top = [{"agent": "Jett", "games": on}, {"agent": "Sova", "games": 20 - on}]
        return [t["tag"] for t in tags_for({**base, "habits": habits, "topAgents": top}, None)]

    check("one-trick" in deep(15, 3) and "one-trick" not in deep(14, 3))
    check("clutch" not in deep(15, 3) and "clutch" in deep(15, 8))

    unread = tags_for({**base, "readsReady": False}, "Ascent")
    check([t["tag"] for t in unread] == ["rival", "deranked"], unread)

    check(tags_for({}, None) == [])

    board: dict[str, Any] = {"map": "Ascent", "players": [dict(base)]}
    attach(board)
    check("habits" not in board["players"][0])
    check(board["players"][0]["autoTags"][0]["tag"] == "op")

    print("tags self-check OK (weapons, economy, duels, form, history, thin samples left alone)")


if __name__ == "__main__":
    _self_check()
