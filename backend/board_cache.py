# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The last boards built, for a tick that needn't build another or can't."""

from __future__ import annotations

import time
from typing import Any

# How long the last board stands in when Riot stops answering.
HOLD_SECS = 90.0
_LOBBY_SECS = 20.0

LOBBY: dict[str, Any] = {"key": None, "at": 0.0, "board": None, "turn": 0}
LAST: dict[str, Any] = {"board": None, "at": 0.0}


def drop_lobby() -> None:
    """Have the next tick in the menus build its board again."""
    # A board that was already being built sees the turn change, and isn't kept.
    LOBBY.update(board=None, turn=LOBBY["turn"] + 1)


def lobby(key: tuple[Any, ...], now: float) -> dict[str, Any] | None:
    """Return the lobby's last board while it is still good for the same party and map."""
    fresh = LOBBY["key"] == key and 0 <= now - LOBBY["at"] < _LOBBY_SECS
    return LOBBY["board"] if fresh else None


def held() -> dict[str, Any] | None:
    """Return the match's last board, unless it is too old to stand in."""
    fresh = 0 <= time.time() - LAST["at"] < HOLD_SECS
    return LAST["board"] if fresh else None
