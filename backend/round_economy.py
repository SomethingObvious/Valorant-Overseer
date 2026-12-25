# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What the score says about each team's credits in the round coming."""

from __future__ import annotations

from typing import Any

from common.check import check
from shield_pick import shields

_SCORES: dict[str, dict[int, tuple[int, int]]] = {}
# The board numbers its rounds from 1.
PISTOL_ROUNDS = (1, 13)
# Swiftplay pays the same after its pistols, win or lose, so only the pistols
# themselves say what somebody will buy.
SWIFT_PISTOLS = (1, 5)
MATCH_POINT = 12
STREAK_CAP = 3


def full_halves(board: dict[str, Any]) -> bool:
    """Whether a mode has competitive's economy, with halftime after 12 and overtime after 24."""
    return bool(board.get("fullHalves"))


def pistol_rounds(board: dict[str, Any]) -> tuple[int, ...]:
    """Return the board's pistol rounds, none in the modes without them."""
    if full_halves(board):
        return PISTOL_ROUNDS
    return SWIFT_PISTOLS if board.get("mode") == "Swiftplay" else ()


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
    if n - 1 not in PISTOL_ROUNDS or not full_halves(board):
        return n, None
    before = seen.get(n - 1, (0, 0) if n == 2 else None)
    if before is None:
        return n, None
    if ally > before[0]:
        return n, "enemy"
    if enemy > before[1]:
        return n, "ally"
    return n, None


def scores_seen(board: dict[str, Any]) -> dict[int, tuple[int, int]]:
    """Return the score at each round of the board's match that has been on the board."""
    return _SCORES.get(str(board.get("matchId") or ""), {})


def _streak(results: list[bool | None]) -> str:
    """Your team's last result and losing streak this half, as the shield table names it."""
    if not results:
        return "start"
    lost = 0
    for won in reversed(results):
        if won or lost == STREAK_CAP:
            break
        if won is None:
            return "?"
        lost += 1
    return f"L{lost}" if lost else "W"


def _results(seen: dict[int, tuple[int, int]], n: int, who: str) -> list[bool | None]:
    idx = 0 if who == "ally" else 1
    start = PISTOL_ROUNDS[1] if n >= PISTOL_ROUNDS[1] else PISTOL_ROUNDS[0]
    out: list[bool | None] = []
    for k in range(start, n):
        before, after = seen.get(k), seen.get(k + 1)
        out.append(None if before is None or after is None else after[idx] > before[idx])
    return out


def money_carries(
    score: dict[str, Any], seen: dict[int, tuple[int, int]], *, full_halves: bool = True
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
    if not isinstance(n, int) or n <= 0 or not full_halves:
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


def round_ctx(seen: dict[int, tuple[int, int]], n: int, who: str) -> str | None:
    """Name the round's economy context for a team, or None when it isn't known."""
    if n in PISTOL_ROUNDS:
        return "pistol"
    # Everyone gets the same credits in overtime, whatever came before.
    if n > 2 * MATCH_POINT:
        return None
    streak = _streak(_results(seen, n, who))
    if streak in ("start", "?"):
        return None
    last = "won" if streak == "W" else "lost"
    if n - 1 in PISTOL_ROUNDS:
        return f"second|{last}"
    return f"later|{last}|{streak[1:] or 0}"


def _check_money() -> None:
    from unittest import mock

    table: dict[str, Any] = {}
    with mock.patch(f"{__name__}.shields", return_value=table):
        check(money_carries({"round": 24, "ally": 12, "enemy": 11}, {}) == 0.0, "12-11")
        check(money_carries({"round": 12, "ally": 6, "enemy": 5}, {}) == 0.0, "before halftime")
        check(money_carries({"round": 27, "ally": 13, "enemy": 13}, {}) == 0.0, "overtime")
        check(money_carries({"round": 18, "ally": 12, "enemy": 5}, {}) == 1.0, "nothing measured")
        swift = money_carries({"round": 12, "ally": 6, "enemy": 5}, {}, full_halves=False)
        check(swift == 1.0, "swiftplay")
        check(money_carries({"round": 23, "ally": 11, "enemy": 11}, {}) == 1.0, "11-11")
        check(money_carries({}, {}) == 1.0, "before the match")
        # Won rounds 1 and 2, lost 3 and 4: two losses running.
        history = {1: (0, 0), 2: (1, 0), 3: (2, 0), 4: (2, 1), 5: (2, 2)}
        check(_streak(_results(history, 5, "ally")) == "L2", _results(history, 5, "ally"))
        check(_streak(_results({5: (1, 2)}, 5, "ally")) == "?", "missed rounds")
        check(_streak([None, False, False, False]) == "L3", "three losses is the cap")
        check(_streak([None, False, False]) == "?", "the round before might be a loss too")
        check(_streak(_results({}, 13, "ally")) == "start", "a new half")
        table["money"] = {"2-2|L2": 1.8, "2-2|?": 1.2, "5|?": 0.9}
        check(money_carries({"round": 5, "ally": 2, "enemy": 2}, history) == 1.8, "measured")
        check(money_carries({"round": 5, "ally": 2, "enemy": 2}, {}) == 1.2, "streak unknown")
        check(money_carries({"round": 5, "ally": 1, "enemy": 3}, {}) == 0.9, "score unmeasured")


def _self_check() -> None:
    _check_money()
    seen = {1: (0, 0), 2: (0, 1), 3: (0, 2), 4: (1, 2), 5: (1, 3)}
    check(round_ctx(seen, 1, "ally") == "pistol", "pistol ctx")
    check(round_ctx(seen, 2, "ally") == "second|lost", round_ctx(seen, 2, "ally"))
    check(round_ctx(seen, 3, "ally") == "later|lost|2", round_ctx(seen, 3, "ally"))
    check(round_ctx({2: (0, 1), 5: (1, 3)}, 5, "ally") is None, "missed scores, no ctx")
    check(round_ctx({13: (6, 6), 14: (7, 6)}, 14, "ally") == "second|won", "second half")
    check(round_ctx({4: (0, 3), 5: (0, 4)}, 5, "ally") is None, "how many before is unknown")
    late = {21: (12, 8), 22: (12, 9), 23: (12, 10), 24: (12, 11), 25: (12, 12)}
    check(round_ctx(late, 24, "ally") == "later|lost|3", "the last round before overtime")
    check(round_ctx(late, 25, "ally") is None, "overtime pays everyone the same")
    check(
        round_context(
            {"matchId": "m1", "fullHalves": True, "score": {"ally": 0, "enemy": 1, "round": 2}}
        )
        == (2, "ally"),
        "lost",
    )
    earlier = {"matchId": "m2", "fullHalves": True, "score": {"ally": 6, "enemy": 6, "round": 13}}
    round_context(earlier)
    check(
        round_context(
            {"matchId": "m2", "fullHalves": True, "score": {"ally": 6, "enemy": 7, "round": 14}}
        )
        == (14, "ally"),
        "r14",
    )
    check(
        round_context(
            {"matchId": "m3", "fullHalves": True, "score": {"ally": 6, "enemy": 7, "round": 14}}
        )
        == (14, None),
        "unknown",
    )
    print("round_economy self-check OK (streaks, credits, lost pistols)")


if __name__ == "__main__":
    _self_check()
