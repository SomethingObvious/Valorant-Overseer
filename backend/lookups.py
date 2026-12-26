# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What every lookup shares: its threads, its waits, and how an answer is judged and kept."""

from __future__ import annotations

import itertools
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from typing import Any

from board_pulse import for_board
from common.check import check
from riot_budget import BUDGET

# How long a failed lookup waits before it is asked again. The board asks on
# every tick, and a service that is down costs 8 seconds a request.
RETRY_SECS = 60.0
# How long the board waits for a lookup it can also show without.
PATIENCE = 2.0
# How many players most of the caches here keep.
MANY = 300

# The per-player workers call kd_hs, which fans out again over match details,
# so the two need separate pools, or the outer workers can hold every thread
# while they wait on inner tasks that never get one. A lookup that isn't
# background can wait a minute for Riot's limit, so what the board waits on
# has pools of its own: PLAYER_POOL builds rows, and BACK_POOL reads their
# details, which are given up on rather than waited for. The K/D fills wait on
# FILL_POOL, and their details on DETAIL_POOL. A career goes ahead of the
# fills, so it can't queue behind them in DETAIL_POOL. They sit at
# module level so a refresh does not start threads every tick, and they are
# never used as context managers, which would shut them down after one call.
PLAYER_POOL = ThreadPoolExecutor(max_workers=8, thread_name_prefix="players", initializer=for_board)
FILL_POOL = ThreadPoolExecutor(max_workers=8, thread_name_prefix="fills")
DETAIL_POOL = ThreadPoolExecutor(max_workers=6, thread_name_prefix="details")
CAREER_POOL = ThreadPoolExecutor(max_workers=6, thread_name_prefix="careers")
BACK_POOL = ThreadPoolExecutor(max_workers=6, thread_name_prefix="deeper", initializer=for_board)

CACHE_LOCK = threading.Lock()


def cache_put(cache: dict[str, Any], cap: int, key: Any, value: Any) -> None:
    """Keep `value` in `cache`, dropping the oldest entries past `cap`."""
    with CACHE_LOCK:
        for old in list(itertools.islice(cache, max(len(cache) - cap + 1, 0))):
            cache.pop(old, None)
        # Taken out first, so that it goes to the back of the line.
        cache.pop(key, None)
        cache[key] = value


def due(at: float) -> bool:
    """Whether the time `at` has come."""
    # Riot's waits run five minutes at most, so one further off than ten is a
    # clock that was set back since, and would hold the row for the jump.
    now = time.time()
    return now >= at or at - now > 600


def deeper_at() -> float:
    """Return when the next deeper read could go out."""
    return time.time() + max(1.0, BUDGET.deep_wait())


def is_throttled(resp: Any) -> bool:
    """Whether Riot's limit is what kept an answer back."""
    return isinstance(resp, dict) and resp.get("status") == 429


def said_no(resp: Any) -> bool:
    """Whether Riot answered that there is no such thing."""
    # A 404 is Riot's word for it. Any other error, an empty answer, or none
    # at all says nothing, so it is asked again.
    return isinstance(resp, dict) and resp.get("httpStatus") == 404


def _self_check() -> None:
    check(due(time.time() - 1) and not due(time.time() + 60) and due(time.time() + 3600))
    silence: tuple[Any, ...] = ({"httpStatus": 503}, {"status": 429}, {}, [], None)
    check(said_no({"httpStatus": 404}) and not any(said_no(a) for a in silence))

    line = {"a": 1, "b": 2}
    cache_put(line, 2, "a", 3)
    cache_put(line, 2, "c", 4)
    cache_put(line, 2, "d", 5)
    check(line == {"c": 4, "d": 5}, line)
    line = {"a": 1, "b": 2}
    cache_put(line, 3, "a", 3)
    check(list(line) == ["b", "a"], "an entry put again kept its old place in line")

    # The board's own threads stay free while every fill waits on Riot.
    gate = threading.Event()
    stuck = [FILL_POOL.submit(gate.wait, 10) for _ in range(8)]
    stuck += [DETAIL_POOL.submit(gate.wait, 10) for _ in range(6)]
    check(PLAYER_POOL.submit(lambda: True).result(5) and BACK_POOL.submit(lambda: 1).result(5))
    gate.set()
    for wait in stuck:
        wait.result(10)
    print("lookups self-check OK (waits, refusals, caches, pools apart)")


if __name__ == "__main__":
    _self_check()
