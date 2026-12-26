# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Guessing who queued together, from how often two accounts share a side."""

from __future__ import annotations

import math
from itertools import combinations
from typing import Any

from common.check import check

# Riot tells you the party of anyone whose presence you can see, which means
# yourself and your friends. For everyone else the lobby says nothing, so the
# only evidence is how often two accounts have turned up on the same side.
#
# Fix one player in a ten player lobby. The other takes one of the nine
# remaining slots, four of which are on that first player's team, so two
# strangers share a side four times in nine. Queueing together makes it happen
# every time. The binomial tail below says whether a run of same side meetings
# is short enough to be luck.
SAME_TEAM_ODDS = 4 / 9

# Three meetings is the fewest that can say anything at all, as all three on
# the same side gives p = 0.09. Two can never clear any threshold.
MIN_SHARED = 3

FALSE_CALL_BUDGET = 0.05


def _tail(hits: int, trials: int, odds: float) -> float:
    return sum(
        math.comb(trials, i) * odds**i * (1 - odds) ** (trials - i) for i in range(hits, trials + 1)
    )


def _pair_history(
    rosters: list[dict[str, Any]], a: str, b: str, skip: str | None
) -> tuple[int, int]:
    shared = same = 0
    for roster in rosters:
        if roster.get("matchId") == skip:
            continue
        teams = roster.get("teams") or {}
        side_a, side_b = teams.get(a), teams.get(b)
        if not side_a or not side_b:
            continue
        shared += 1
        if side_a == side_b:
            same += 1
    return shared, same


def _flagged(
    board: dict[str, Any], rosters: list[dict[str, Any]]
) -> list[tuple[str, str, int, int]]:
    """Return the pairs who share a side too often for luck, with how often they met."""
    sides: dict[str, list[str]] = {}
    for player in board.get("players") or []:
        if isinstance(player, dict) and player.get("puuid") and player.get("team"):
            sides.setdefault(player["team"], []).append(player["puuid"])
    pairs = [pair for members in sides.values() for pair in combinations(members, 2)]
    limit = FALSE_CALL_BUDGET / max(1, len(pairs))
    flagged = []
    for a, b in pairs:
        shared, same = _pair_history(rosters, a, b, board.get("matchId"))
        if same >= MIN_SHARED and _tail(same, shared, SAME_TEAM_ODDS) <= limit:
            flagged.append((a, b, shared, same))
    return flagged


def likely_stacks(
    board: dict[str, Any], rosters: list[dict[str, Any]]
) -> dict[str, dict[str, Any]]:
    """Guess who queued together, keyed by puuid."""
    groups: list[dict[str, Any]] = []
    for a, b, shared, same in _flagged(board, rosters):
        pair = {"members": {a, b}, "shared": shared, "same": same}
        touching = [g for g in groups if g["members"] & {a, b}]
        if not touching:
            groups.append(pair)
            continue
        # A pair can join two groups, which are then one.
        target, *others = touching
        for other in (*others, pair):
            target["members"] |= other["members"]
            target["shared"] = max(target["shared"], other["shared"])
            target["same"] = max(target["same"], other["same"])
        groups = [g for g in groups if g not in others]

    out: dict[str, dict[str, Any]] = {}
    for index, group in enumerate(groups):
        members = sorted(group["members"])
        # An account listed twice is no party.
        if len(members) < 2:
            continue
        for puuid in members:
            out[puuid] = {
                "id": f"guess-{index}",
                "size": len(members),
                "members": members,
                "shared": group["shared"],
                "same": group["same"],
            }
    return out


def _self_check() -> None:
    def past_lobby(n: int) -> dict[str, Any]:
        blue, red = ["me"], ["b0", "b1", "b2"]
        if n < 3:
            red.append("b3")
        if n < 6:
            red.append("b4")
        elif n < 9:
            blue.append("b4")
        blue += [f"blue{n}-{i}" for i in range(5 - len(blue))]
        red += [f"red{n}-{i}" for i in range(5 - len(red))]
        teams = dict.fromkeys(blue, "Blue")
        teams.update(dict.fromkeys(red, "Red"))
        return {"matchId": f"m{n}", "teams": teams}

    rosters = [past_lobby(n) for n in range(10)]

    def board_of(*, b1_swaps: bool = False) -> dict[str, Any]:
        blue = ["me", "a0", "a1", "a2", "a3"]
        red = ["b0", "b1", "b2", "b3", "b4"]
        if b1_swaps:
            red.remove("b1")
            blue.append("b1")
        return {
            "matchId": "now",
            "players": [{"puuid": p, "team": "Blue"} for p in blue]
            + [{"puuid": p, "team": "Red"} for p in red],
        }

    stacks = likely_stacks(board_of(), rosters)

    check(sorted(stacks) == ["b0", "b1", "b2"], stacks)
    check(stacks["b0"]["id"] == stacks["b2"]["id"], stacks)

    check("b3" not in stacks, stacks)
    check("b4" not in stacks, stacks)

    check(likely_stacks(board_of(), rosters[:5]) == {})
    check(likely_stacks(board_of(), rosters[:7]) == {})

    only_now = [{"matchId": "now", "teams": {"b0": "Red", "b1": "Red"}}]
    check(likely_stacks(board_of(), only_now) == {})

    split = likely_stacks(board_of(b1_swaps=True), rosters)
    check(sorted(split) == ["b0", "b2"], split)

    print("party_detector self-check OK (trio found, thin evidence and luck left alone)")


if __name__ == "__main__":
    _self_check()
