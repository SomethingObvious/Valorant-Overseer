# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The kills of one round in order, and where everybody stood at each."""

from __future__ import annotations

import math
from statistics import median
from typing import Any

from common.check import check

TRADE_MS = 5000


def number(value: Any) -> float:
    """Return a finite number, or NaN for anything else."""
    try:
        number = float(value)
    except (TypeError, ValueError, OverflowError):
        return math.nan
    return number if math.isfinite(number) else math.nan


def xy(location: Any) -> tuple[float, float] | None:
    """Return a spot on the map, or None for one that Riot left out."""
    if not isinstance(location, dict):
        return None
    x, y = number(location.get("x")), number(location.get("y"))
    return (x, y) if math.isfinite(x) and math.isfinite(y) else None


def is_enemy(kill: dict[str, Any], teams: dict[str, str]) -> bool:
    """Whether a kill was across teams, with both players known."""
    killer_team = teams.get(str(kill.get("killer") or ""))
    victim_team = teams.get(str(kill.get("victim") or ""))
    return bool(killer_team and victim_team and killer_team != victim_team)


def standing(kill: dict[str, Any]) -> dict[str, tuple[float, float]]:
    """Return where each player listed at a kill stood."""
    out: dict[str, tuple[float, float]] = {}
    for loc in kill.get("playerLocations") or []:
        if not isinstance(loc, dict):
            continue
        at = xy(loc.get("location"))
        sub = str(loc.get("subject") or "")
        if sub and at is not None:
            out[sub] = at
    return out


def kill_distance(kill: dict[str, Any], at: tuple[float, float] | None) -> float | None:
    """Return how far a kill was from a spot."""
    to = xy(kill.get("victimLocation"))
    if at is None or to is None:
        return None
    distance = math.hypot(at[0] - to[0], at[1] - to[1])
    return distance if math.isfinite(distance) else None


def round_kills(rr: dict[str, Any]) -> list[tuple[float, dict[str, Any]]]:
    """Return a round's kills in order with their times, working out any that Riot left out."""
    raw = [
        kill
        for stats in rr.get("playerStats") or []
        for kill in (stats or {}).get("kills") or []
        if isinstance(kill, dict) and kill.get("victim")
    ]
    offsets = [
        number(kill.get("gameTime")) - number(kill.get("roundTime"))
        for kill in raw
        if math.isfinite(number(kill.get("gameTime")))
        and math.isfinite(number(kill.get("roundTime")))
    ]
    offset = median(offsets) if offsets else math.nan

    def clock(kill: dict[str, Any]) -> float:
        when = number(kill.get("roundTime"))
        if math.isfinite(when):
            return when
        game = number(kill.get("gameTime"))
        return game - offset if math.isfinite(game) and math.isfinite(offset) else math.inf

    return sorted(((clock(kill), kill) for kill in raw), key=lambda item: item[0])


def opening_kill(
    rr: dict[str, Any], kills: list[tuple[float, dict[str, Any]]], teams: dict[str, str]
) -> dict[str, Any] | None:
    """Return the round's first kill across teams, or None when the order isn't known."""
    enemy = [(when, kill) for when, kill in kills if is_enemy(kill, teams)]
    if not enemy:
        return None
    if all(math.isfinite(when) for when, _ in enemy):
        return enemy[0][1]
    named = [kill for _, kill in enemy if kill.get("killer") == rr.get("firstBloodPlayer")]
    return named[0] if len(named) == 1 else None


def traded(kills: list[tuple[float, dict[str, Any]]], index: int, teams: dict[str, str]) -> bool:
    """Whether the victim's team killed the killer within the trade window."""
    kill = kills[index][1]
    killer, victim = str(kill.get("killer") or ""), str(kill["victim"])
    when = number(kill.get("roundTime"))
    if not math.isfinite(when) or killer not in teams or victim not in teams:
        return False
    for _, later in kills[index + 1 :]:
        t = number(later.get("roundTime"))
        if str(later.get("victim")) == killer:
            return (
                math.isfinite(t)
                and t - when <= TRADE_MS
                and teams.get(str(later.get("killer") or "")) == teams[victim]
            )
        if math.isfinite(t) and t - when > TRADE_MS:
            break
    return False


def _self_check() -> None:
    teams = {"a": "Red", "b": "Blue", "c": "Blue", "d": "Red", "e": "Blue"}
    kills = round_kills(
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
    check(traded(kills, 0, teams), "an unrelated recovered-clock kill does not end the search")
    check(not traded(kills, 2, teams), "no trade after the last kill")
    boundary = round_kills(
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
    check(not traded(boundary, 0, teams), "an untimed death of the killer ends the search")
    check(opening_kill({}, kills, teams) is None, "no opening without a chronology")
    check(
        opening_kill({"firstBloodPlayer": "a"}, kills, teams) is kills[0][1],
        "opening by first blood",
    )
    check(opening_kill({}, kills[:3], teams) is kills[0][1], "opening by clock")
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
    ordered = round_kills(rr)
    check(
        ordered[0][0] == 1000.0 and opening_kill(rr, ordered, teams) is ordered[0][1],
        "recovered clock",
    )
    check(
        xy({}) is None and xy({"x": "nan", "y": 1}) is None and xy({"x": 1, "y": 2}) == (1, 2),
        "xy",
    )
    print("kill_log self-check OK (lost clocks, trades, openings)")


if __name__ == "__main__":
    _self_check()
