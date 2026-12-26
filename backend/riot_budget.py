# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""How soon each call to Riot's servers may go out, learned from what Riot allowed before."""

from __future__ import annotations

import contextlib
import heapq
import math
import threading
import time
from collections import deque
from dataclasses import dataclass, field
from typing import TYPE_CHECKING

from board_pulse import note_move
from common import console_logger, data_path, env_number, read_json, write_atomic

if TYPE_CHECKING:
    from collections.abc import Iterator

_log = console_logger("riot_client")

_MAX_RPS = env_number("RIOT_MAX_RPS", 10.0, low=0.0)
_FAMILIES = ("mmr", "names", "shared", "other", "glz")

# Riot lets about 60 match and history lookups through in any minute, then
# locks them all out for a minute (measured as 60 to 66 at any speed, then
# Retry-After 60). Staying under that never costs the lockout, so the limit is
# learned. A lockout lowers it a little under what got through and saves it.
# Below where it starts, each minute held at it without one raises it by one.
# Above that it takes ten, because probing near the real limit costs a lockout
# and a lockout costs a whole minute.
_LIMIT_MAX = 60
_LIMIT_MIN = 10
_LIMIT_START = 55
_CLEAN = 10
_WINDOW = 60.0
_FIRST_READ = 6


def family(endpoint: str) -> str:
    """Return which calls `endpoint` shares Riot's limits with."""
    # The glz server runs the match itself, so a 429 on match history must
    # not hold agent select or the in-game board.
    if endpoint.startswith("glz:"):
        return "glz"
    if endpoint.startswith("shared:"):
        return "shared"
    if endpoint.startswith("/name-service/"):
        return "names"
    return "mmr" if endpoint.startswith("/mmr/") else "other"


def _pause(seconds: float) -> None:
    note_move(seconds)
    time.sleep(seconds)


# Throttle times are monotonic, so a clock set back or forward can't stall
# lookups for the size of the jump or let a burst through.
class _Bucket:
    def __init__(self, burst: float, rps: float) -> None:
        self.burst = burst
        self.rps = rps
        self.tokens = burst
        self.at = 0.0

    def level(self, now: float) -> float:
        return min(self.burst, self.tokens + (now - (self.at or now)) * self.rps)

    def take(self, now: float) -> float:
        # Returns how long until there is a token, or 0 when this took one.
        self.tokens, self.at = self.level(now), now
        short = 1.0 - self.tokens
        if short > 0:
            return short / self.rps
        self.tokens -= 1.0
        return 0.0


@dataclass
class _Minute:
    # The match and history lookups of the last minute, and how many may go.
    limit: int = _LIMIT_START
    window: float = _WINDOW
    sent: deque[float] = field(default_factory=deque)
    locked_at: float = -math.inf
    clean: int = 0
    counted_at: float = 0.0
    waiting: int = 0
    urgent: int = 0
    reserve: int = 5

    def expire(self, now: float) -> None:
        # A long lockout stretches the window. Once one more window has gone by
        # after the lockout without another, it goes back to Riot's usual minute.
        if now - self.locked_at >= 2 * self.window:
            self.window = _WINDOW
        while self.sent and now - self.sent[0] >= self.window:
            self.sent.popleft()

    def deep_cap(self) -> int:
        # A deeper read leaves room for five players' first reads while more
        # can still arrive. Half of Riot's usual 55 a minute is three short of the
        # 30 those reads take, and the last player then waits for the next minute.
        return self.limit - min(_FIRST_READ * self.reserve, self.limit * 3 // 5)

    def room(self, now: float, *, background: bool, urgent: bool = False) -> float:
        # Seconds until a lookup can go out. A deeper read stands aside for one
        # that is waiting, so a new player's first five never queue behind it.
        self.expire(now)
        if (background and self.waiting) or (not urgent and self.urgent):
            return 1.0
        over = len(self.sent) - (self.deep_cap() if background else self.limit)
        if over < 0:
            return 0.0
        if len(self.sent) >= self.limit and now - self.counted_at >= self.window:
            self._count_clean(now)
        return max(0.05, self.sent[over] + self.window - now)

    def _count_clean(self, now: float) -> None:
        self.counted_at = now
        self.clean += 1
        need = 1 if self.limit < _LIMIT_START else _CLEAN
        if self.clean >= need and self.limit < _LIMIT_MAX:
            self.limit += 1
            self.clean = 0

    def lower(self, retry_after: float) -> None:
        self.limit = max(_LIMIT_MIN, min(self.limit, max(len(self.sent), self.limit - 6)) - 2)
        self.window = min(300.0, max(self.window, retry_after))
        self.clean = 0


class Budget:
    """What Riot allows, which one lock guards and one file keeps through a restart."""

    def __init__(self, file: str) -> None:
        """Start from the usual limits. `file` is read at the first call that needs it."""
        self.file = file
        self.lock = threading.Lock()
        self.saving = threading.Lock()
        self.loaded = False
        self.unread = False
        self.minute = _Minute()
        # A call takes a whole token, so a smaller bucket would never let one out.
        self.all_calls = _Bucket(max(1.0, _MAX_RPS), _MAX_RPS)
        self.ranks = _Bucket(24.0, 0.4)
        # A 429's Retry-After holds back every endpoint in its family until then.
        self.holds = dict.fromkeys(_FAMILIES, 0.0)

    def held_secs(self, endpoint: str) -> float:
        """Return how long Riot asked calls like `endpoint` to wait, in seconds."""
        with self.lock:
            self._load()
            return max(0.0, self.holds[family(endpoint)] - time.monotonic())

    def hold(self, endpoint: str, seconds: float) -> None:
        """Hold back calls like `endpoint` for `seconds`, as a 429 asked."""
        fam = family(endpoint)
        with self.lock:
            self._load()
            self.holds[fam] = max(self.holds[fam], time.monotonic() + seconds)
        self._save(wait=True)

    def ranks_spare(self) -> int:
        """Return how many rank lookups could go now without waiting."""
        with self.lock:
            self._load()
            return int(self.ranks.level(time.monotonic()))

    def keep_for_first_reads(self, players: int) -> None:
        """Hold room in Riot's minute back from deeper reads, for `players` yet to turn up."""
        with self.lock:
            self.minute.reserve = max(0, players)

    def take(self, *, background: bool, urgent: bool = False) -> float:
        """Count one lookup in Riot's minute, or return how long until it has room for it."""
        with self.lock:
            now = time.monotonic()
            self._load()
            wait = self.minute.room(now, background=background, urgent=urgent)
            if wait <= 0:
                self.minute.sent.append(now)
        if wait <= 0:
            self._save()
        return wait

    def deep_wait(self) -> float:
        """Return how many seconds until a deeper read could go out, 0 if one can now."""
        with self.lock:
            self._load()
            room = self.minute.room(time.monotonic(), background=True)
        return max(room, self.held_secs("/match-details/"))

    def deep_eta(self, lookups: int) -> float:
        """Return about how many seconds `lookups` deeper reads take at the pace Riot allows."""
        with self.lock:
            now = time.monotonic()
            self._load()
            self.minute.expire(now)
            window = self.minute.window
            cap = max(1, self.minute.deep_cap())
            sent = list(self.minute.sent)
        over = max(0, len(sent) - cap)
        slots = [now] * max(0, cap - len(sent)) + [at + window for at in sent[over:]]
        heapq.heapify(slots)
        last = now
        for _ in range(lookups):
            last = heapq.heappop(slots)
            heapq.heappush(slots, last + window)
        return last - now + 1.0 + self.held_secs("/match-details/")

    def lockout(self, retry_after: float) -> None:
        """Learn from a 429 on a match or history lookup."""
        # Riot counted more than this side did, so the limit drops to a little
        # under what got through, by 2 at least and 8 at most, and is kept for
        # next time. The game spends the same allowance at a match's end and on
        # its career pages, so what this side counted can be well short of
        # Riot's limit. Under half of it means the game spent the minute, and
        # then only the hold Riot asked for applies, since a cut on that takes
        # hours to climb back. The lookups in flight all come back 429
        # together, and that is one lockout.
        with self.lock:
            self._load()
            now, minute = time.monotonic(), self.minute
            if now - minute.locked_at < minute.window:
                return
            minute.locked_at = now
            got = len(minute.sent)
            if got < minute.limit // 2:
                _log(f"held back after {got} lookups in a minute, the game spent the rest")
                return
            minute.lower(retry_after)
            new = minute.limit
        self._save(wait=True)
        _log(f"locked out after {got} lookups in a minute, keeping to {new} from now on")

    def throttle(
        self,
        endpoint: str,
        *,
        budget: bool = False,
        urgent: bool = False,
        background: bool = False,
        patience: float = math.inf,
    ) -> bool:
        """Wait until a call to `endpoint` may go out, or return False past `patience` seconds."""
        if _MAX_RPS <= 0:
            return True
        if self.held_secs(endpoint) > patience:
            return False
        if not background:
            self._wait_out_hold(endpoint)
        if budget:
            while (wait := self.take(background=False, urgent=urgent)) > 0:
                patience -= wait
                if patience < 0:
                    return False
                with self._queued(urgent=urgent):
                    _pause(wait)
            # Riot can ask for a pause while this waited on the budget, and a
            # call sent into it only makes the pause longer.
            self._wait_out_hold(endpoint)
        if family(endpoint) == "mmr":
            self._draw(self.ranks)
            self._save()
        self._draw(self.all_calls)
        return True

    def _wait_out_hold(self, endpoint: str) -> None:
        while (wait := self.held_secs(endpoint)) > 0:
            _pause(wait)

    @contextlib.contextmanager
    def _queued(self, *, urgent: bool) -> Iterator[None]:
        with self.lock:
            self.minute.waiting += 1
            self.minute.urgent += urgent
        try:
            yield
        finally:
            with self.lock:
                self.minute.waiting -= 1
                self.minute.urgent -= urgent

    def _draw(self, bucket: _Bucket) -> None:
        while True:
            with self.lock:
                wait = bucket.take(time.monotonic())
            if wait <= 0:
                return
            _pause(wait)

    def _load(self) -> None:
        # Under the lock.
        if self.loaded:
            return
        self.loaded = True
        minute = self.minute
        try:
            kept = read_json(self.file, {})
            limit = int(kept.get("limit", minute.limit))
            window = float(kept.get("window", minute.window))
            locked = float(kept.get("lockedAt") or 0.0)
            sent = sorted(float(at) for at in kept.get("sent") or [])
            holds = {fam: float(end) for fam, end in (kept.get("holds") or {}).items()}
            ranks = kept.get("ranks") or {}
            spare = float(ranks.get("tokens", self.ranks.burst))
            spare_at = float(ranks.get("at") or 0.0)
        except OSError as e:
            # Another program has it open. What it holds is worth more than this
            # run's counts, so nothing is saved over it.
            self.unread = True
            _log(f"what Riot allowed last time couldn't be opened ({e!r})")
            return
        except (AttributeError, TypeError, ValueError) as e:
            _log(f"what Riot allowed last time couldn't be read ({e!r})")
            return
        minute.limit = min(_LIMIT_MAX, max(_LIMIT_MIN, limit))
        minute.window = min(300.0, max(_WINDOW, window))
        # Riot counts the lookups of the backend before this one too. The file has
        # the clock's times, since a monotonic one means nothing to another run.
        clock, now = time.time(), time.monotonic()
        if locked <= clock:
            minute.locked_at = now - (clock - locked)
        minute.sent.extendleft(
            now - (clock - at) for at in reversed(sent) if 0 <= clock - at < minute.window
        )
        for fam, end in holds.items():
            if fam in self.holds and 0 < end - clock <= 300.0:
                self.holds[fam] = max(self.holds[fam], now + end - clock)
        if 0 <= clock - spare_at < self.ranks.burst / self.ranks.rps:
            self.ranks.tokens = min(self.ranks.burst, max(0.0, spare))
            self.ranks.at = now - (clock - spare_at)

    def _save(self, *, wait: bool = False) -> None:
        # Every lookup saves on its way out, so one that finds the file busy
        # leaves it to the next. A hold has no next one to count on.
        if self.unread or not self.saving.acquire(blocking=wait):
            return
        try:
            with self.lock:
                now = time.monotonic()
                ahead = time.time() - now
                kept = {
                    "limit": self.minute.limit,
                    "window": self.minute.window,
                    "lockedAt": max(0.0, self.minute.locked_at + ahead),
                    "sent": [round(at + ahead, 2) for at in self.minute.sent],
                    "holds": {
                        fam: round(end + ahead, 2) for fam, end in self.holds.items() if end > now
                    },
                    "ranks": {
                        "tokens": round(self.ranks.tokens, 2),
                        "at": round((self.ranks.at or now) + ahead, 2),
                    },
                }
            write_atomic(self.file, kept, prefix=".riot_budget-", durable=False, wait=wait)
        finally:
            self.saving.release()


BUDGET = Budget(data_path("riot_budget.json"))


def _check_minute(file: str) -> None:
    from unittest import mock

    from common.check import check

    budget = Budget(file)
    budget.loaded = True
    minute = budget.minute
    minute.limit = 20
    now = time.monotonic()

    def sent(*times: float) -> None:
        minute.sent.clear()
        minute.sent.extend(times)

    sent(*[now - 50] * 5, *[now - 1] * 5)
    check(budget.take(background=True) > 0)
    check(budget.take(background=False) == 0)
    with mock.patch("time.monotonic", return_value=now):
        check(9 < budget.deep_wait() < 11, budget.deep_wait())
    budget.keep_for_first_reads(0)
    check(budget.deep_wait() == 0)
    budget.keep_for_first_reads(5)
    sent()
    minute.waiting = 1
    check(budget.take(background=True) > 0)
    minute.waiting = 0
    minute.urgent = 1
    check(budget.take(background=False) > 0)
    check(budget.take(background=False, urgent=True) == 0)
    minute.urgent = 0

    sent(*[now] * 18)
    budget.lockout(60.0)
    budget.lockout(60.0)
    check(minute.limit == 16, minute)
    check(read_json(file, {}).get("limit") == 16)
    again = Budget(file)
    again.held_secs("/mmr/")
    check(again.minute.limit == 16, "a saved limit wasn't read back")
    for got, before, after, why in (
        (15, 30, 22, "a lockout's cut"),
        (5, 22, 22, "the game's minute cut the limit"),
    ):
        sent(*[now] * got)
        minute.locked_at, minute.limit = -math.inf, before
        budget.lockout(60.0)
        check(minute.limit == after, (why, minute))

    for before, after in ((22, 23), (_LIMIT_START, _LIMIT_START)):
        minute.limit, minute.clean, minute.counted_at = before, 0, 0.0
        sent(*[now] * before)
        check(budget.take(background=False) > 0)
        check(minute.limit == after, minute)
    minute.limit = 14
    sent()
    budget.keep_for_first_reads(0)
    with mock.patch("time.monotonic", return_value=now):
        check(budget.deep_eta(10) < 2, budget.deep_eta(10))
        sent(*[now - 30] * 14)
        check(29 < budget.deep_eta(5) < 32, budget.deep_eta(5))
        check(89 < budget.deep_eta(20) < 92, budget.deep_eta(20))


def _check_first_reads() -> None:
    from common.check import check

    minute = _Minute()
    while minute.room(0.0, background=True) == 0:
        minute.sent.append(0.0)
    left = minute.limit - len(minute.sent)
    check(left >= _FIRST_READ * minute.reserve, f"deeper reads left {left}")


def _check_patience(file: str) -> None:
    from unittest import mock

    from common.check import check

    budget = Budget(file)
    ask = "/match-details/x"
    check(budget.throttle(ask, budget=True, urgent=True, patience=2.0), "room, and no answer")
    budget.minute.sent.extend([time.monotonic()] * budget.minute.limit)
    with mock.patch("time.sleep") as waited:
        check(not budget.throttle(ask, budget=True, urgent=True, patience=2.0))
        budget.minute.sent.clear()
        budget.hold(ask, 40.0)
        check(not budget.throttle(ask, budget=True, urgent=True, patience=2.0))
        check(not waited.called and not budget.minute.sent, "waited past its patience")


def _check_restart(file: str) -> None:
    from contextvars import copy_context
    from pathlib import Path
    from unittest import mock

    from board_pulse import board_moved, for_board
    from common.check import check

    budget = Budget(file)
    check(budget.take(background=False) == 0 and budget.take(background=False) == 0)
    budget.hold("/match-details/x", 40.0)
    budget = Budget(file)
    check(38 < budget.held_secs("/match-details/x") <= 40, "a restart forgot the hold")
    check(len(budget.minute.sent) == 2, "a restart forgot the lookups it sent")
    for _ in range(20):
        budget.throttle("/mmr/v1/players/x")
    budget = Budget(file)
    check(budget.ranks_spare() < 6, f"a restart gave {budget.ranks_spare()} rank lookups back")

    write_atomic(file, {"limit": 41}, prefix=".t-")
    with mock.patch(f"{__name__}.read_json", side_effect=OSError(1117, "bad spot")):
        check(Budget(file).take(background=False) == 0)
    check(read_json(file, {}) == {"limit": 41}, "a held file was saved over")

    budget = Budget(file)
    with Path(file).open("rb"), mock.patch("time.sleep") as waited:
        check(budget.take(background=False) == 0 and not waited.called, "a lookup waited")
        budget.hold("/match-details/x", 1.0)
        check(waited.called, "a hold wasn't kept for the next run")
    budget = Budget(file)
    with budget.saving:
        check(budget.take(background=False) == 0, "a lookup queued behind another's save")

    budget = Budget(file)
    budget.minute.sent.extend([time.monotonic()] * _LIMIT_START)
    budget.lockout(300.0)
    check(budget.minute.window == 300.0, budget.minute)
    budget = Budget(file)
    budget.deep_wait()
    check(budget.minute.window == 300.0, "a restart shortened the window")
    budget.minute.locked_at = time.monotonic() - 601
    budget.deep_wait()
    check(budget.minute.window == 60.0, "one long lockout kept the window long")
    write_atomic(file, {"limit": "x", "sent": 3}, prefix=".t-")
    budget = Budget(file)
    check(budget.held_secs("/mmr/x") == 0, "a spoilt file stopped the lookups")

    budget.all_calls = _Bucket(1.0, 0.5)
    budget.all_calls.tokens = 0.0
    with mock.patch("time.sleep"), mock.patch("time.monotonic", side_effect=range(100, 200)):
        budget.throttle("/x")
    check(board_moved() == 0, "a wait that no board makes counted as a board's")
    waiting = copy_context()
    waiting.run(for_board)
    with mock.patch("time.sleep"):
        waiting.run(_pause, 200.0)
    check(board_moved() > time.monotonic() + 190, "a board's wait wasn't noted")


def _self_check() -> None:
    import logging
    import tempfile

    logging.disable()
    _check_first_reads()
    for checks in (_check_minute, _check_patience, _check_restart):
        with tempfile.TemporaryDirectory() as tmp:
            checks(f"{tmp}/kept.json")
    print("riot_budget self-check OK (a minute's budget, first reads ahead, learned limit, kept)")


if __name__ == "__main__":
    _self_check()
