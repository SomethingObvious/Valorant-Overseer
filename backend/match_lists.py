# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Which games each player has finished lately, from Riot's match history."""

from __future__ import annotations

import time
from typing import Any

from career import STANDARD_QUEUES
from common.check import check
from lookups import MANY, cache_put, is_throttled
from read_depth import DEPTH
from your_client import IN_MATCH, SEEN, SETTLE_SECS

# Everybody's match list, kept for the whole match, since nobody in it can
# finish another game until it ends. It is dropped as you get back to menus,
# when yours and your party's just grew, and in menus it is read again after
# five minutes. Reading it every minute would cost 10 or more of Riot's
# roughly 60 lookups a minute while a lobby is read back to 20 games.
# Each has the games, the queue they were read from, and when.
LISTED: dict[str, tuple[list[str], str, float]] = {}
_TTL = 300.0
# The lists of games asked for, in order, until one has a recent game. Each is
# one queue's, and the last is every queue's.
_LISTS = ("competitive", "unrated", "swiftplay", "")
_UNSETTLED_TTL = 20.0
# When each game began, in Riot's milliseconds.
STARTS: dict[str, int] = {}
STARTS_MAX = 5000


def holds(puuid: str, listed: tuple[list[str], str, float]) -> bool:
    """Whether a list read before still says what a player last played."""
    mids, read_from, read_at = listed
    now = time.time()
    if read_at > now:
        return False
    # Only a game in the list that was read, or in one asked for before it,
    # changes the answer.
    queue = SEEN["queue"]
    grew = (
        puuid in SEEN["who"]
        and queue in STANDARD_QUEUES
        and _LISTS.index(queue if queue in _LISTS else "") <= _LISTS.index(read_from)
    )
    since = read_at - SEEN["left"]
    if grew and 0 <= since < SETTLE_SECS and SEEN["last"] not in mids:
        return now - read_at < _UNSETTLED_TTL
    # A clock set back leaves the start of the match ahead of it.
    in_match = SEEN["state"] in IN_MATCH
    return read_at >= (min(SEEN["matched"], now) if in_match else now) - _TTL


def recent(mids: list[str]) -> list[str]:
    """Return the games in `mids` that are within the days being read."""
    if not DEPTH["days"]:
        return mids
    since = (time.time() - DEPTH["days"] * 86400) * 1000
    return [m for m in mids if STARTS.get(m, since) >= since]


def fresh(auth: Any, puuid: str, *, background: bool = False) -> tuple[list[str], str, bool]:
    """Return a player's games, the queue they are from, and whether Riot kept some back."""
    days = DEPTH["days"]
    kept = LISTED.get(puuid)
    if kept and holds(puuid, kept):
        return kept[0], kept[1], False
    mids: list[str] = []
    queue, unsure = "", False
    for queue in _LISTS:
        page = _page(auth, puuid, queue, background=background)
        if page is None:
            unsure = True
            break
        mids = page
        if recent(mids):
            break
    if days != DEPTH["days"]:
        # Which queue was read depends on the days.
        return [], "", True
    if not unsure:
        cache_put(LISTED, MANY, puuid, (mids, queue, time.time()))
    return mids, queue, unsure


def _page(auth: Any, puuid: str, queue: str, *, background: bool) -> list[str] | None:
    # None when Riot didn't send it.
    page = auth.pd_get(
        f"/match-history/v1/history/{puuid}?startIndex=0&endIndex=20"
        + (f"&queue={queue}" if queue else ""),
        retries=0 if background else 3,
        background=background,
    )
    listed = page.get("History") if isinstance(page, dict) else None
    if is_throttled(page) or not isinstance(listed, list):
        return None
    games = [
        e
        for e in listed
        if e.get("MatchID") and str(e.get("QueueID", "competitive")).lower() in STANDARD_QUEUES
    ]
    for e in games:
        if e.get("GameStartTime"):
            cache_put(STARTS, STARTS_MAX, e["MatchID"], int(e["GameStartTime"]))
    return [e["MatchID"] for e in games]


def _check_recent() -> None:
    now_ms = int(time.time() * 1000)
    STARTS.update(new=now_ms, old=now_ms - 40 * 86400 * 1000)
    check(recent(["new", "old", "unknown"]) == ["new", "unknown"])
    DEPTH["days"] = 0
    check(recent(["new", "old"]) == ["new", "old"])
    DEPTH["days"] = 30


def _check_holds() -> None:
    from unittest import mock

    found = time.time()
    SEEN.update(state="INGAME", matched=found)
    with mock.patch("time.time", return_value=found + 3000):
        check(holds("p", ([], "competitive", found - 60)))
        check(not holds("p", ([], "competitive", found - 600)))
    with mock.patch("time.time", return_value=found - 3000):
        check(
            not holds("p", ([], "competitive", found)),
            "a list from before the clock went back held",
        )
        check(holds("p", ([], "competitive", found - 3000)), "and so nothing held for the match")
    SEEN["state"] = "MENUS"
    now = time.time()
    check(holds("p", ([], "competitive", now - 60)), "menus")
    check(not holds("p", ([], "competitive", now - 600)), "menus")
    # Only a list the last match belongs in, of somebody who was in it, is
    # read again soon.
    for queue, who, read_from, mid, held in (
        ("competitive", "p", "competitive", "older", False),
        ("competitive", "p", "competitive", "just played", True),
        ("competitive", "stranger", "competitive", "older", True),
        ("deathmatch", "p", "competitive", "older", True),
        ("unrated", "p", "competitive", "older", True),
        ("unrated", "p", "unrated", "older", False),
        ("unrated", "p", "", "older", False),
        ("swiftplay", "p", "unrated", "older", True),
        ("premier", "p", "swiftplay", "older", True),
        ("premier", "p", "", "older", False),
    ):
        SEEN.update(left=now - 60, last="just played", queue=queue, who=["p"])
        got = holds(who, ([mid], read_from, now - 30))
        check(got == held, (queue, who, read_from, mid))
    check(holds("p", (["older"], "competitive", now)))


if __name__ == "__main__":
    _check_recent()
    _check_holds()
    print("match_lists self-check OK (days read, lists held for a match)")
