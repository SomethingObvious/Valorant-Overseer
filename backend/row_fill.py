# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Fills in a match's rows in the background, from a first few games back to all of them."""

from __future__ import annotations

import threading
import time
from functools import partial
from typing import TYPE_CHECKING, Any

import match_lists
import match_rows
import refresh
import requests
from common import console_logger
from common.check import check, until
from lookups import FILL_POOL, MANY, RETRY_SECS, cache_put, deeper_at, due
from player_stats import Stats, kd_hs, read_first, unread
from read_depth import DEPTH, next_rung
from riot_budget import BUDGET
from vconstants import rr_moved

if TYPE_CHECKING:
    from collections.abc import Callable

_LOCK = threading.Lock()
# The players being read on some thread, by match.
_BUSY: dict[str, set[str]] = {}
_STEP_LOCK = threading.Lock()
_STEP_TRIES = 5
# What each player's last ranked match gave them, the match, and how far their
# rating really moved.
_RATINGS: dict[str, tuple[Any, ...]] = {}
# How often a rating that Riot hasn't posted is asked for in one match.
_RATING_TRIES = 5

_log = console_logger("reveal")


def spawn(auth: Any, match_id: str, puuids: list[str]) -> None:
    """Fill in the rows of `puuids` on a thread of its own, each player on one at a time."""
    with _LOCK:
        busy = _BUSY.setdefault(match_id, set())
        puuids = [p for p in puuids if p not in busy]
        if not puuids:
            return
        busy.update(puuids)
    fill = _Fill(auth, match_id, puuids)
    threading.Thread(target=fill.run, daemon=True, name=f"kd-fill-{match_id[:8]}").start()


class _Fill:
    # One thread, and the players it took on.
    def __init__(self, auth: Any, match_id: str, puuids: list[str]) -> None:
        self.auth = auth
        self.match_id = match_id
        self.puuids = puuids
        self.mine = set(puuids)
        self.refused: dict[str, int] = {}

    def run(self) -> None:
        try:
            list(FILL_POOL.map(partial(self._dated, self._read_first), self.puuids))
            left = [p for p in self.puuids if p in self.mine]
            list(FILL_POOL.map(partial(self._dated, self._top_up), left))
            # Once everybody has five games, the row read from the fewest
            # takes the next step back, one at a time across every fill of
            # the match. The rows fill out together without a burst that
            # Riot would throttle. The enemies are listed a minute after
            # your team, and this way they are not left at five while your
            # team goes to twenty. A step held back waits for room here,
            # because the board's next build is up to 15 seconds away in a
            # match.
            while (wait := self._step()) is not None:
                if wait and not self._over():
                    time.sleep(wait)
        finally:
            with _LOCK:
                busy = _BUSY.get(self.match_id, set())
                busy.difference_update(self.mine)
                if not busy:
                    _BUSY.pop(self.match_id, None)

    def _over(self) -> bool:
        return self.match_id in match_rows.ENDED

    def _row(self, puuid: str) -> dict[str, Any] | None:
        return match_rows.row(self.match_id, puuid)

    def _release(self, puuid: str) -> None:
        # Not busy, so the next board asks for this player again.
        with _LOCK:
            self.mine.discard(puuid)
            _BUSY.get(self.match_id, set()).discard(puuid)

    def _dated[T](self, read: Callable[[str], T], puuid: str) -> T:
        # Within can change as a read ends, and its marks then cover the ones
        # that had the row read again.
        days = DEPTH["days"]
        got = read(puuid)
        if days != DEPTH["days"] and (entry := self._row(puuid)) is not None:
            match_rows.read_again(entry)
        return got

    def _read_first(self, puuid: str) -> None:
        entry = self._row(puuid)
        if entry is None or entry.get("kd_done") or self._over():
            return
        count, (kd, hs, status, intel) = read_first(self.auth, puuid, 3)
        if kd is not None:
            entry["kd"], entry["hs"] = kd, hs
            entry["intel"] = intel
            entry["kd_done"] = True
            if count > 5 and status == "ok":
                entry["deep"] = count
            refresh.soon()
            return
        _log(f"kd-fill {puuid[:8]} status={status}")
        if status == "empty":
            entry["kd_done"] = True
        self._release(puuid)

    def _top_up(self, puuid: str) -> None:
        entry = self._row(puuid)
        if entry is None or entry.get("kd") is None or self._over():
            return
        _read_rating(self.auth, entry, puuid)
        if entry.get("kd_full"):
            return
        if entry.get("deep", 5) > 5:
            entry["kd_full"] = True
            return
        if self._over():
            return
        count, got = read_first(self.auth, puuid, 5)
        _show(entry, got)
        if got[2] == "ok":
            entry["deep"] = count
        elif got[2] != "empty":
            # Short of its five, so the steps back start with them.
            entry["deep"] = 0
        entry["kd_full"] = True
        if got[2] == "empty":
            self._release(puuid)

    def _step(self) -> float | None:
        # Take one row a step back, and return how long to wait before the
        # next, or None once there is nothing left to do.
        with _STEP_LOCK:
            if self._over():
                return None
            owed = [row for row in self._owed() if self.refused.get(row[2], 0) < _STEP_TRIES]
            if not owed:
                return None
            waits = {puuid: self._waits_until(puuid, deep) for deep, _, puuid in owed}
            ready = [row for row in owed if due(waits[row[2]])]
            if ready:
                puuid = min(ready)[2]
                why = self._dated(self._deepen, puuid)
        if not ready:
            return max(0.1, min(waits.values()) - time.time())
        if why is None:
            self.refused.pop(puuid, None)
        if why in (None, "gaps", "rated"):
            return 0.0
        until = deeper_at()
        # Only Riot's own refusals count towards giving up, and
        # not a wait behind this app's other lookups.
        if why == "error" or BUDGET.held_secs("/match-details/") > 0:
            self.refused[puuid] = self.refused.get(puuid, 0) + 1
        if self.refused.get(puuid, 0) >= _STEP_TRIES:
            (self._row(puuid) or {})["deep_stopped"] = why
            refresh.soon()
        return max(0.1, until - time.time())

    def _owed(self) -> list[tuple[int, int, str]]:
        with _LOCK:
            rows = sorted(_BUSY.get(self.match_id, ()))
        owed = []
        for puuid in rows:
            entry = self._row(puuid)
            if entry and entry.get("kd_full") and entry.get("kd") is not None:
                deep = entry.get("deep", 5)
                if not entry.get("rr_done") and due(entry.get("rr_wait", 0.0)):
                    # Ahead of the others, since it is one lookup.
                    owed.append((-1, 0, puuid))
                elif deep != DEPTH["games"]:
                    owed.append((deep, unread(puuid, next_rung(deep)), puuid))
        return owed

    def _waits_until(self, puuid: str, deep: int) -> float:
        return 0.0 if deep < 0 else (self._row(puuid) or {}).get("deep_wait", 0.0)

    def _deepen(self, puuid: str) -> str | None:
        # Read a row's next step back, and return what kept it from that.
        entry = self._row(puuid)
        if entry is None or not entry.get("kd_full") or entry.get("kd") is None:
            return None
        _read_rating(self.auth, entry, puuid)
        if entry.get("deep", 5) == DEPTH["games"] or not due(entry.get("deep_wait", 0.0)):
            return "rated"
        count = next_rung(entry.get("deep", 5))
        if unread(puuid, count) and BUDGET.deep_wait() > 0:
            # Not worth unpacking the matches in hand to be refused the rest.
            entry["deep_wait"] = deeper_at()
            return "throttled"
        got = kd_hs(self.auth, puuid, count=count, background=True)
        status = got[2]
        if status in ("throttled", "partial", "error"):
            entry["deep_wait"] = deeper_at()
            return status
        _show(entry, got)
        entry.pop("deep_stopped", None)
        if status == "gaps" and count == DEPTH["games"]:
            entry["deep_wait"] = time.time() + RETRY_SECS
            # Short of any choice of Games, so the row stays owed, and a
            # later board takes it up instead of this fill staying for it.
            entry["deep"] = count - 1
            self._release(puuid)
            return "gaps"
        entry["deep"] = count
        if status == "empty":
            self._release(puuid)
        return None


def _show(entry: dict[str, Any], got: Stats) -> None:
    # A read that found no games to count takes the old figures away.
    kd, hs, status, intel = got
    now = {"kd": kd, "hs": hs, "intel": intel}
    if (kd is not None or status == "empty") and now != {k: entry.get(k) for k in now}:
        entry.update(now)
        refresh.soon()


def _read_rating(auth: Any, entry: dict[str, Any], puuid: str) -> None:
    # Apart from the games, so that a lookup Riot refused is asked again
    # without reading those again.
    if entry.get("rr_done") or not due(entry.get("rr_wait", 0.0)):
        return
    entry["rr_wait"] = time.time() + RETRY_SECS
    try:
        mids, queue, unsure = match_lists.fresh(auth, puuid, background=True)
        if unsure:
            return
        newest = mids[0] if queue == "competitive" else "nocomp"
        hit = _RATINGS.get(puuid)
        if hit and hit[1] == newest:
            entry.update(rr_earned=hit[0], rr_actual=hit[2], rr_done=True)
            return
        answer = auth.pd_get(
            f"/mmr/v1/players/{puuid}/competitiveupdates?startIndex=0&endIndex=5&queue=competitive",
            background=True,
        )
    except Exception as e:
        _log(f"rating change failed for {puuid[:8]}: {type(e).__name__}: {e}")
        return
    updates = answer.get("Matches") if isinstance(answer, dict) else None
    if not isinstance(updates, list):
        return
    # A dodge is an update too, with no map, and Riot can post the last
    # match's after it lists the match.
    last = next(
        (u for u in updates if u.get("MapID") and newest in ("nocomp", u.get("MatchID"))), None
    )
    entry["rr_tries"] = entry.get("rr_tries", 0) + 1
    if last is None and newest != "nocomp" and entry["rr_tries"] < _RATING_TRIES:
        return
    entry["rr_done"] = True
    if last:
        entry["rr_earned"] = last.get("RankedRatingEarned")
        entry["rr_actual"] = rr_moved(last)
        refresh.soon()
    now = (entry.get("rr_earned"), newest, entry.get("rr_actual"))
    cache_put(_RATINGS, MANY, puuid, now)


def _join() -> None:
    for t in threading.enumerate():
        if t.name.startswith("kd-fill-"):
            t.join(10)


def _fill(auth: Any, match_id: str, *puuids: str) -> None:
    spawn(auth, match_id, list(puuids or ("p",)))
    _join()


def _put(name: str, **entry: Any) -> dict[str, Any]:
    match_id, puuid = name.split(":")
    match_rows.put_row(match_id, puuid, entry)
    return entry


def _bare() -> Any:
    from unittest import mock

    return mock.Mock(puuid="me")


# A row with every game read, and only its rating left.
_READ_WHOLE = {"kd": 1.0, "kd_done": True, "kd_full": True, "deep": 20}
_EMPTY: Stats = (None, None, "empty", None)


def _check_started_once() -> None:
    from unittest import mock

    waiting, release = threading.Event(), threading.Event()
    asked: list[str] = []

    def slow(_auth: Any, puuid: str, **_: Any) -> Stats:
        asked.append(puuid)
        if puuid == "ally":
            waiting.set()
            release.wait(10)
        return 1.0, None, "ok", {}

    _put("both:ally", kd=None, kd_done=False)
    enemy = _put("both:enemy", kd=None, kd_done=False)
    with (
        mock.patch(f"{__name__}.kd_hs", side_effect=slow),
        mock.patch(f"{__name__}.read_first", side_effect=lambda a, p, n: (n, slow(a, p))),
        mock.patch.object(match_lists, "fresh", return_value=([], "", False)),
    ):
        spawn(_bare(), "both", ["ally"])
        check(waiting.wait(10), "the first fill never started")
        spawn(_bare(), "both", ["ally", "enemy"])
        until(lambda: "enemy" in asked)
        check(asked[:2] == ["ally", "enemy"] and asked.count("ally") == 1, asked)
        release.set()
        _join()
    check(not _BUSY, _BUSY)
    check(enemy["kd"] == 1.0, enemy)


def _check_even() -> None:
    from unittest import mock

    started, go_on = threading.Event(), threading.Event()
    steps: list[tuple[str, int]] = []

    def deeper(_auth: Any, puuid: str, count: int, **_: Any) -> Stats:
        steps.append((puuid, count))
        if (puuid, count) == ("a", 10):
            started.set()
            go_on.wait(10)
        return 1.0, None, "ok", {}

    rows = [_put(f"even:{p}", **{**_READ_WHOLE, "deep": 5}, rr_done=True) for p in ("a", "b")]
    with mock.patch(f"{__name__}.kd_hs", side_effect=deeper):
        spawn(_bare(), "even", ["a"])
        check(started.wait(10), "the first row never stepped back")
        spawn(_bare(), "even", ["b"])
        go_on.set()
        _join()
    check(steps == [("a", 10), ("b", 10), ("a", 20), ("b", 20)], steps)
    check([r["deep"] for r in rows] == [20, 20])


def _check_top_up() -> None:
    from unittest import mock

    history = {"History": [{"MatchID": m, "QueueID": "unrated"} for m in ("m1", "m2")]}
    score = {"kills": 10, "deaths": 5}
    game = {
        "matchInfo": {"queueID": "competitive"},
        "players": [{"subject": "me", "teamId": "Blue", "characterId": "", "stats": score}],
        "teams": [{"teamId": "Blue", "won": True}],
        "roundResults": [],
    }

    def served(path: str, **_: Any) -> Any:
        return history if path.startswith("/match-history") else game

    def reset(path: str, **kw: Any) -> Any:
        if "competitiveupdates" in path:
            msg = "connection reset"
            raise requests.ConnectionError(msg)
        return served(path, **kw)

    auth = _bare()
    entry = _put("topup:me", kd=1.0, hs=None, rr_earned=None, kd_done=True)
    auth.pd_get.side_effect = reset
    with mock.patch.object(threading, "excepthook") as crashed:
        _fill(auth, "topup", "me")
    check(not crashed.called, crashed.call_args)
    check(entry["kd_full"] and not entry.get("rr_done"), entry)
    del entry["kd_full"], entry["deep"]
    entry.update(kd=1.0, hs=None, intel=None)
    match_rows.ENDED.add("topup")
    auth.pd_get.reset_mock()
    _fill(auth, "topup", "me")
    check(not auth.pd_get.called, auth.pd_get.call_args)
    match_rows.ENDED.discard("topup")
    auth.pd_get.side_effect = served
    with mock.patch.object(refresh, "soon") as woke:
        _fill(auth, "topup", "me")
    check(entry["kd_full"] and entry["kd"] == 2.0, entry)
    check(woke.called, "a finished top up didn't wake the board loop")
    check(entry.get("deep") == 20, entry)
    DEPTH["games"] = 5
    _fill(auth, "topup", "me")
    check(entry.get("deep") == 5, entry)
    DEPTH["games"] = 20
    del entry["kd_full"], entry["deep"]
    counts: list[int] = []

    def in_hand(_auth: Any, _puuid: str, least: int) -> tuple[int, Stats]:
        count = max(20, least)
        counts.append(count)
        return count, (2.0, None, "ok", {})

    first = mock.patch(f"{__name__}.read_first", side_effect=in_hand)
    with first, mock.patch(f"{__name__}.kd_hs") as again:
        _fill(auth, "topup", "me")
    check(not again.called, "games in hand were read a second time")
    check(counts == [20] and entry["deep"] == 20 and entry["kd_full"], (counts, entry))


def _check_unfinished() -> None:
    from unittest import mock

    auth = _bare()
    auth.pd_get.return_value = {"Matches": [{"MapID": ""}, {"MapID": "m", "RankedRatingEarned": 9}]}
    waiting, go_on = threading.Event(), threading.Event()

    def first_read(_auth: Any, puuid: str, _least: int) -> tuple[int, Stats]:
        if puuid == "slow":
            waiting.set()
            go_on.wait(10)
            return 20, (1.0, None, "ok", {})
        return 20, (None, None, "error", None)

    slow = _put("free:slow", kd=None, kd_done=False)
    _put("free:fails", kd=None, kd_done=False)
    unlisted = mock.patch.object(match_lists, "fresh", return_value=([], "", False))
    with mock.patch(f"{__name__}.read_first", side_effect=first_read), unlisted:
        spawn(auth, "free", ["slow", "fails"])
        check(waiting.wait(10), "the fill never started")
        until(lambda: "fails" not in _BUSY["free"])
        check(_BUSY["free"] == {"slow"}, "a failed first read stayed busy")
        go_on.set()
        _join()
    check(slow["rr_earned"] == 9, "a dodge read as the last match")
    check(not _BUSY, _BUSY)

    # A top up that falls short leaves the row owed its five, and a step that
    # works forgets the refusals before it.
    DEPTH["games"] = 5
    short = _put("short:p", kd=1.0, kd_done=True)
    with (
        mock.patch(f"{__name__}.read_first", return_value=(5, (1.0, None, "partial", {}))),
        mock.patch(f"{__name__}.kd_hs", return_value=(1.1, None, "ok", {})),
        unlisted,
    ):
        _fill(auth, "short")
    check((short["kd"], short["deep"]) == (1.1, 5), short)
    DEPTH["games"] = 20

    refused: list[Any] = [(None, None, "throttled", None)] * 6 + [(1.2, None, "ok", {})] * 2
    row = _put("queue:p", kd=1.0, kd_done=True, kd_full=True, rr_done=True)
    with (
        mock.patch(f"{__name__}.kd_hs", side_effect=refused),
        mock.patch(f"{__name__}.deeper_at", side_effect=time.time),
        mock.patch.object(BUDGET, "held_secs", return_value=0.0),
    ):
        _fill(auth, "queue")
    check(row["deep"] == 20 and "deep_stopped" not in row, "gave up behind its own queue")


def _check_rating() -> None:
    from unittest import mock

    # A failed first read is never the last one, and its rating is asked for
    # until Riot has the last match's.
    auth = _bare()
    match_lists.LISTED["p"] = (["g2", "g1"], "competitive", time.time())
    _RATINGS.clear()
    row = _put("fails:p", kd=None, kd_done=False)
    with mock.patch(f"{__name__}.read_first", return_value=(3, (None, None, "error", None))):
        for _ in range(8):
            _fill(auth, "fails")
    check(match_rows.kd_owed(row), "a row was given up on for the whole match")
    row.update(_READ_WHOLE)
    old = {"MatchID": "g1", "MapID": "m", "RankedRatingEarned": 21}
    new = {"MatchID": "g2", "MapID": "m", "RankedRatingEarned": -17}
    down = {"httpStatus": 503}
    answers: tuple[tuple[Any, int | None], ...] = (
        (down, None),
        ({"Matches": [old]}, None),
        ({"Matches": [new, old]}, -17),
    )
    for answer, earned in answers:
        auth.pd_get.return_value = answer
        row["rr_wait"] = 0.0
        _fill(auth, "fails")
        check(row.get("rr_earned") == earned, (answer, row))
    asked = auth.pd_get.call_count
    row["rr_wait"] = 0.0
    _fill(auth, "fails")
    check(auth.pd_get.call_count == asked, "a rating in hand was asked for again")

    # A list that Riot refuses is asked for once in each try.
    refused = _put("refused:p", kd=None, kd_done=False)
    match_lists.LISTED.pop("p")
    auth.pd_get.reset_mock()
    auth.pd_get.return_value = down
    _fill(auth, "refused")
    check(auth.pd_get.call_count == 1, auth.pd_get.call_args_list)
    check(match_rows.kd_owed(refused), "a refused list ended the row")


def _check_gap() -> None:
    from unittest import mock

    # A game that Riot can't send doesn't keep the fill going, and the row
    # stays owed when Games is lowered.
    gap = _put("gap:p", **{**_READ_WHOLE, "deep": 10}, rr_done=True)
    with mock.patch(f"{__name__}.kd_hs", return_value=(1.5, None, "gaps", {})) as read:
        _fill(_bare(), "gap")
        check("gap" not in _BUSY and not match_rows.kd_owed(gap), (_BUSY, gap))
        DEPTH["games"] = 10
        gap["deep_wait"] = 0.0
        check(match_rows.kd_owed(gap), "a row with a gap counted as finished")
        read.return_value = (0.9, None, "ok", {})
        _fill(_bare(), "gap")
        check((read.call_args.kwargs["count"], gap["kd"]) == (10, 0.9), (read.call_args, gap))
        check(not match_rows.kd_owed(gap), gap)
    DEPTH["games"] = 20

    # No room for lookups means nothing is read, and a new setting that leaves
    # no games takes the old ones away.
    full = _put("full:p", kd=1.0, kd_done=True, kd_full=True, rr_done=True)
    waits = iter([1.0, 1.0, 0.0])
    with (
        mock.patch.object(BUDGET, "deep_wait", side_effect=lambda: next(waits, 0.0)),
        mock.patch(f"{__name__}.deeper_at", side_effect=time.time),
        mock.patch(f"{__name__}.kd_hs", return_value=_EMPTY) as read,
    ):
        _fill(_bare(), "full")
    check(read.call_count == 1 and full["kd"] is None, (read.call_count, full))
    check(next(waits, None) is None, "a read was started with no room for its lookups")


def _check_within_changed() -> None:
    from unittest import mock

    # Within changes just as each read of a row ends, which once left it with
    # the figures of the old setting.
    def moved(got: Any) -> Any:
        def read(*_: Any, **__: Any) -> Any:
            if DEPTH["days"] == 30:
                DEPTH["days"] = 7
                match_rows.read_all_again()
                return got
            return _EMPTY if isinstance(got[0], float) else (5, _EMPTY)

        return read

    old: Stats = (1.0, None, "ok", {})
    rows: dict[str, dict[str, Any]] = {
        "first": {"kd": None, "kd_done": False},
        "top": {"kd": 1.0, "kd_done": True},
        "step": {**_READ_WHOLE, "deep": 10},
    }
    for name, had in rows.items():
        row = _put(f"{name}:p", **had, rr_done=True)
        with (
            mock.patch(f"{__name__}.read_first", side_effect=moved((20, old))),
            mock.patch(f"{__name__}.kd_hs", side_effect=moved(old)),
        ):
            _fill(_bare(), name)
        DEPTH["days"] = 30
        check(row["kd"] is None, f"{name}: the old Within stayed on show")


def _check_busy() -> None:
    from unittest import mock

    # While one row is still read, a row that lost its games to a shorter
    # Within can be asked for again, and a finished one asks for its rating.
    gate = threading.Event()

    def deeper(_auth: Any, puuid: str, **_: Any) -> Stats:
        if puuid == "slow":
            gate.wait(10)
            return 1.0, None, "ok", {}
        return _EMPTY

    _put("busy:gone", **{**_READ_WHOLE, "deep": 5}, rr_done=True)
    _put("busy:top", kd=1.0, kd_done=True, rr_done=True)
    slow = _put("busy:slow", **{**_READ_WHOLE, "deep": 10}, rr_done=True)
    unrated = _put("busy:unrated", **_READ_WHOLE, rr_wait=time.time() + 0.2)
    order: list[str] = []

    def rating(_auth: Any, entry: dict[str, Any], puuid: str) -> None:
        if not entry.get("rr_done") and due(entry["rr_wait"]):
            order.append(puuid)
            entry["rr_done"] = True

    with (
        mock.patch(f"{__name__}.kd_hs", side_effect=deeper),
        mock.patch(f"{__name__}.read_first", return_value=(5, _EMPTY)),
        mock.patch(f"{__name__}._read_rating", side_effect=rating),
    ):
        spawn(_bare(), "busy", ["gone", "top", "slow", "unrated"])
        until(lambda: not {"gone", "top"} & _BUSY["busy"])
        check(_BUSY["busy"] == {"slow", "unrated"}, _BUSY)
        slow["deep"] = 5
        time.sleep(0.3)
        gate.set()
        _join()
    check(order == ["unrated"] and unrated["rr_done"], "a rating waited for the next fill")

    _put("over:p", kd=1.0, kd_done=True, kd_full=True)
    with mock.patch(f"{__name__}.kd_hs", return_value=_EMPTY) as read:
        with _STEP_LOCK:
            spawn(_bare(), "over", ["p"])
            time.sleep(0.05)
            match_rows.ENDED.add("over")
        _fill(_bare(), "over")
    check(not read.called, "a match that is over was still read")


def _self_check() -> None:
    from unittest import mock

    import encounter_log

    # Read already, since the real file is the app's.
    BUDGET.loaded = True
    with (
        mock.patch.object(encounter_log, "regulars", return_value=set()),
        mock.patch("match_details.names_known", return_value=True),
    ):
        _check_started_once()
        _check_even()
        _check_top_up()
        _check_unfinished()
        _check_rating()
        _check_gap()
        _check_within_changed()
        _check_busy()
    print("row_fill self-check OK (one read each, even steps, gaps, refusals, and ratings)")


if __name__ == "__main__":
    _self_check()
