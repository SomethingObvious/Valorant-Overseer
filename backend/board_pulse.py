# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""When a board's own lookups last moved, which tells a slow build from a hung one."""

from __future__ import annotations

import threading
import time
from contextvars import ContextVar

# On in the threads a board waits on. A lookup or a wait anywhere else says
# nothing about whether the board's own build has hung.
FOR_BOARD: ContextVar[bool] = ContextVar("for_board", default=False)
_MOVED = {"at": 0.0}
_MOVING = threading.Lock()


def for_board() -> None:
    """Have the lookups of this thread count as a board's own."""
    FOR_BOARD.set(True)


def board_moved() -> float:
    """Return when a board's newest lookup or wait ended, or will, on the monotonic clock."""
    return _MOVED["at"]


def note_move(ahead: float = 0.0) -> None:
    """Note that this thread's lookup ended, or that its wait ends `ahead` seconds from now."""
    if not FOR_BOARD.get():
        return
    # A board waits on several threads at once, and the longest wait counts.
    with _MOVING:
        _MOVED["at"] = max(_MOVED["at"], time.monotonic() + ahead)


def _self_check() -> None:
    from contextvars import copy_context
    from unittest import mock

    from common.check import check

    note_move(200.0)
    check(board_moved() == 0, "a wait that no board makes counted as a board's")
    waiting = copy_context()
    waiting.run(for_board)
    clock = time.monotonic
    longer = threading.Thread(target=waiting.copy().run, args=(note_move, 200.0))

    def slowly() -> float:
        # Another thread notes a longer wait while this one notes its own.
        if threading.current_thread() is not longer and longer.ident is None:
            longer.start()
            longer.join(0.2)
        return clock()

    with mock.patch("time.monotonic", side_effect=slowly):
        waiting.run(note_move)
        longer.join()
    check(board_moved() > clock() + 190, "a longer wait was lost to a shorter one")
    print("board_pulse self-check OK")


if __name__ == "__main__":
    _self_check()
