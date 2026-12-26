# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""How far back each row is read, and how long matches are kept, as the window asks."""

from __future__ import annotations

import threading

from common.check import check

GAMES_READ = (5, 10, 20)
DEPTH = {"games": 20, "days": 30}
KEEP = {"days": 14}
# Set once the window has sent its settings, which it does when it connects.
TOLD = threading.Event()


def next_rung(have: int) -> int:
    """Return how many games a row with `have` is read back to next."""
    want = DEPTH["games"]
    return next((g for g in GAMES_READ if have < g < want), want)


def _self_check() -> None:
    check([next_rung(have) for have in (5, 10, 20)] == [10, 20, 20])
    print("read_depth self-check OK")


if __name__ == "__main__":
    _self_check()
