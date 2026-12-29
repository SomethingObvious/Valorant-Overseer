# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""A player's K/D, form, and habits over their last games."""

from __future__ import annotations

import time
from typing import Any

import match_details
import match_lists
from board_pulse import FOR_BOARD
from career import form_streak
from common import console_logger
from common.check import check, present
from kept_matches import kept_file
from lookups import BACK_POOL, DETAIL_POOL, MANY, cache_put
from match_tally import mode_label, queue_of, standard, tally
from read_depth import DEPTH, GAMES_READ
from riot_budget import BUDGET
from rounds import habits_of

# K/D, headshot share, a status, and the rest. The status is "ok", "empty" with
# no games to read, "throttled" or "partial" when Riot's limit kept all or some
# of them back, "gaps" when some couldn't be read, or "error".
type Stats = tuple[float | None, float | None, str, dict[str, Any] | None]

# Each player's stats, the games behind them, and how many were asked for.
_STATS: dict[str, tuple[Stats, tuple[str, ...], int]] = {}

_log = console_logger("reveal")


def forget() -> None:
    """Count everybody's stats again, since the days being read changed."""
    _STATS.clear()


def _in_hand(mid: str) -> bool:
    return mid in match_details.DETAILS or kept_file(mid) is not None


def unread(puuid: str, count: int) -> int:
    """Return how many of a player's last `count` games would have to be asked for."""
    listed = match_lists.LISTED.get(puuid)
    if not listed:
        return count
    return sum(not _in_hand(mid) for mid in match_lists.recent(listed[0])[:count])


def _on_hand(auth: Any, puuid: str) -> int | None:
    # How far back a row can be read without asking for a match, None when
    # Riot didn't send the list.
    try:
        listed, _, unsure = match_lists.fresh(auth, puuid)
    except Exception as e:
        _log(f"history lookup failed for {puuid[:8]}: {type(e).__name__}: {e}")
        return None
    if unsure:
        return None
    mids = match_lists.recent(listed)[: DEPTH["games"]]
    held = next((n for n, mid in enumerate(mids) if not _in_hand(mid)), len(mids))
    if not mids:
        return 0
    if held == len(mids):
        return DEPTH["games"]
    return max((g for g in GAMES_READ if g <= held), default=0)


def read_first(auth: Any, puuid: str, least: int) -> tuple[int, Stats]:
    """Read at least `least` games and as many more as are in hand, and return how many."""
    held = _on_hand(auth, puuid)
    if held is None:
        # The list was just refused, and asking again at once uses up lookups.
        return least, (None, None, "error", None)
    count = max(held, least)
    return count, kd_hs(auth, puuid, count=count)


def kd_hs(auth: Any, puuid: str, count: int = 3, *, background: bool = False) -> Stats:
    """Return a player's stats over their last `count` matches."""
    count = max(0, min(count, GAMES_READ[-1]))
    days = DEPTH["days"]
    try:
        listed, _, short = match_lists.fresh(auth, puuid, background=background)
        mids = match_lists.recent(listed)[:count]
        if not mids:
            return None, None, ("throttled" if short else "empty"), None
        cached = _STATS.get(puuid)
        if cached and cached[2] == count and list(cached[1])[:count] == mids:
            return cached[0]
        fetched = _details(auth, mids, background=background)
        if days != DEPTH["days"]:
            # The setting changed while these were on their way.
            return None, None, "throttled", None
        short = short or "throttled" in fetched
        missing = fetched.count("failed")
        games = [(mid, md) for mid, md in zip(mids, fetched, strict=True) if standard(md, puuid)]
        total = tally([md for _, md in games], puuid)
        if total is None:
            return None, None, ("throttled" if short else "gaps" if missing else "empty"), None
        intel = _intel(puuid, games, total, asked=0 if short else count, missing=missing)
        status = "partial" if short else "gaps" if missing else "ok"
        result = (total["kd"], total["hs"], status, {**intel, "days": days})
        if days != DEPTH["days"]:
            return None, None, "throttled", None
        if status == "ok" and intel["named"]:
            cache_put(_STATS, MANY, puuid, (result, tuple(mids), count))
    except Exception as e:
        _log(f"kd lookup failed for {puuid[:8]}: {type(e).__name__}: {e}")
        return None, None, "error", None
    return result


def _details(auth: Any, mids: list[str], *, background: bool) -> list[Any]:
    pool = BACK_POOL if FOR_BOARD.get() else DETAIL_POOL
    return list(pool.map(lambda mid: match_details.detail(auth, mid, background=background), mids))


def _intel(
    puuid: str,
    games: list[tuple[str, dict[str, Any]]],
    total: dict[str, Any],
    *,
    asked: int,
    missing: int,
) -> dict[str, Any]:
    details = [md for _, md in games]
    habits = {**habits_of(details, puuid), "asked": asked, "missing": missing}
    named = match_details.names_known()
    queues = {queue_of(md) for md in details}
    reads = (match_details.measure(mid, md, puuid, named=named) for mid, md in games)
    return {
        "habits": habits,
        "read": [mid for mid, _ in games],
        "named": named,
        "reads": [read for read in reads if read],
        "topAgents": [{"agentId": a, "games": n} for a, n in total["agents"].most_common(3)],
        "form": total["form"],
        "kdTotals": [total["kills"], total["deaths"]],
        "queue": mode_label(queues.pop()) if len(queues) == 1 else None,
        "streak": form_streak(total["form"]),
        "mapWins": total["maps"],
    }


def reading(rows: list[tuple[str, int | None]]) -> dict[str, Any] | None:
    """Return how far the reading of `rows` is and when it ends, or None once it has.

    Each row has a player and how many of their games are read, None for none yet.
    """
    depth = DEPTH["games"]
    got = want = unread = guessed = 0
    missing: set[str] = set()
    for puuid, have in rows:
        hit = match_lists.LISTED.get(puuid)
        if hit is not None:
            # One Riot couldn't show isn't being waited on.
            mids = [m for m in match_lists.recent(hit[0])[:depth] if m not in match_details.FAILED]
            want += len(mids)
            for mid in mids:
                if mid in match_details.READ or mid in match_details.DETAILS:
                    got += 1
                else:
                    missing.add(mid)
            continue
        want += depth
        if have is None:
            unread += 1
        else:
            got += min(have, depth)
            guessed += depth - min(have, depth)
    left = len(missing) + guessed + unread * (depth + 1)
    if not left or not want:
        return None
    return {
        "progress": round(got / want, 3),
        "doneAt": round(time.time() + BUDGET.deep_eta(left)),
        "games": depth,
    }


class _History:
    # A Riot that lists `games`, answers for all but `broken`, and notes each call.
    puuid = "me"

    def __init__(self, *games: str) -> None:
        self.games = list(games)
        self.calls: list[str] = []
        self.listing = True
        self.broken: set[str] = set()
        self.answer: Any = {"httpStatus": 404}

    def details(self) -> list[str]:
        return [c for c in self.calls if c.startswith("/match-details")]

    def pd_get(self, path: str, **_: Any) -> Any:
        self.calls.append(path)
        if path.startswith("/match-history"):
            if not self.listing:
                return {"httpStatus": 500, "errorCode": "INTERNAL"}
            modes = {m: "deathmatch" if m.startswith("dm") else "unrated" for m in self.games}
            return {"History": [{"MatchID": m, "QueueID": q} for m, q in modes.items()]}
        mid = path.rsplit("/", 1)[-1]
        if mid in self.broken:
            if isinstance(self.answer, Exception):
                raise self.answer
            return self.answer
        me = {"subject": "me", "teamId": "Blue", "characterId": ""}
        score = {"kills": 10, "deaths": 5, "assists": 2, "score": 4000}
        return {
            "matchInfo": {"matchId": mid, "queueID": "competitive", "gameStartMillis": 1},
            "players": [{**me, "stats": score}],
            "teams": [{"teamId": "Blue", "won": True, "roundsWon": 13}],
            "roundResults": [],
        }


def _start_over() -> None:
    _STATS.clear()
    match_lists.LISTED.clear()
    match_details.DETAILS.clear()
    match_details.FAILED.clear()


def _check_unread() -> None:
    check(unread("nobody", 10) == 10)
    match_lists.LISTED["stacked"] = (["u-1", "u-2", "u-3"], "unrated", time.time())
    match_details.DETAILS.put("u-2", {"players": []})
    check(unread("stacked", 2) == 1 and unread("stacked", 10) == 2)
    _start_over()


def _check_gaps() -> None:
    from unittest import mock

    import requests

    riot = _History("f1", "f2", "f3")
    riot.listing = False
    check(kd_hs(riot, "me")[2] == "throttled")
    check("me" not in match_lists.LISTED, match_lists.LISTED)
    riot.listing, riot.broken = True, {"f2"}
    read = kd_hs(riot, "me")
    check((read[0], read[2]) == (2.0, "gaps"), read)
    check(present(read[3])["habits"]["missing"] == 1, read)
    riot.broken = set()
    riot.calls.clear()
    check(kd_hs(riot, "me")[2] == "gaps" and not riot.calls, "asked again at once")
    match_details.FAILED.clear()
    # Nobody answering isn't Riot saying that it has no such match.
    unanswered = match_details.UNANSWERED
    riot.broken = {"f2"}
    begun = time.monotonic()
    for riot.answer in (requests.ConnectionError("reset"), {"httpStatus": 503}, {}):
        unanswered.clear()
        riot.calls.clear()
        # It waits 20 seconds, then 40, then a minute, and the game still
        # counts as one to be read.
        for after, asked in ((0, 1), (4, 1), (16, 1), (24, 2), (56, 2), (68, 3), (120, 3)):
            with mock.patch.object(time, "monotonic", return_value=begun + after):
                gone = kd_hs(riot, "me")[2] == "gaps" and not match_details.FAILED
            check(gone, riot.answer)
            check(len(riot.calls) == asked, (riot.answer, after, riot.calls))
        check(present(reading([("me", 3)]))["progress"] < 1, "a game nobody sent was given up on")
    riot.broken = set()
    with mock.patch.object(time, "monotonic", return_value=begun + 200):
        check(kd_hs(riot, "me")[2] == "ok" and not unanswered)


def _check_modes() -> None:
    _start_over()
    riot = _History("f1", "dm1", "f3")
    read = kd_hs(riot, "me")
    check((read[0], read[2], len(present(read[3])["form"])) == (2.0, "ok", 2), read)
    check(present(read[3])["kdTotals"] == [20, 10], read)
    check(not any(c.endswith("/dm1") for c in riot.calls), "a deathmatch's details were fetched")
    riot.games = ["dm1"]
    match_lists.LISTED.clear()
    check(kd_hs(riot, "me")[2] == "empty")


def _check_reads() -> None:
    from unittest import mock

    import match_reads

    reads = match_details.READS

    def matches(read: Stats) -> list[str]:
        return [r["matchId"] for r in present(read[3])["reads"]]

    with mock.patch.object(
        match_reads,
        "match_reads",
        side_effect=lambda md, _: {"matchId": md["matchInfo"]["matchId"]},
    ):
        for missing in ("dm-skipped", "unavailable"):
            _start_over()
            reads.clear()
            riot = _History("probe1", missing, "probe3")
            riot.broken = {"unavailable"}
            got = kd_hs(riot, "me")
            check(matches(got) == ["probe1", "probe3"], got)
            check(f"{missing}:me" not in reads, reads)
            check(reads["probe3:me"] == {"matchId": "probe3"}, reads)
            if missing == "unavailable":
                riot.broken.clear()
                match_details.FAILED.clear()
                got = kd_hs(riot, "me")
                check(matches(got) == riot.games, got)
        _start_over()
        reads.clear()
        riot = _History(*(f"limit{i}" for i in range(30)))
        got = kd_hs(riot, "me", count=999)
        check(len(matches(got)) == 20, got)
        fetched = riot.details()
        check(len(fetched) == 20, riot.calls)
        kd_hs(riot, "me", count=999)
        check(fetched == riot.details())
        _STATS.clear()
        reads.clear()
        check(kd_hs(riot, "me", count=999) == got, "cached details changed the read")
        check(fetched == riot.details())
    reads.clear()


def _check_progress() -> None:
    _start_over()
    listed, details = match_lists.LISTED, match_details.DETAILS
    match_details.READ.clear()
    listed["a"] = ([f"g{i}" for i in range(20)], "competitive", time.time())
    listed["b"] = ([f"g{i}" for i in range(18, 38)], "competitive", time.time())
    for i in range(15):
        details.put(f"g{i}", {})
    got = present(reading([("a", 15), ("b", 5), ("c", None)]))
    check(got["progress"] == round(15 / 60, 3), got)
    check(got["games"] == 20 and got["doneAt"] > time.time(), got)
    check(reading([("a", 20)]) is not None)
    for i in range(15, 20):
        details.put(f"g{i}", {})
    check(reading([("a", 20)]) is None)


def _check_kept() -> None:
    from unittest import mock

    _start_over()
    riot = _History()
    match_lists.LISTED["me"] = (["r1"], "competitive", time.time())
    blank = {"subject": "me", "kills": None, "damage": None}
    match_details.DETAILS.put(
        "r1",
        {
            "matchInfo": {"matchId": "r1", "queueID": "competitive"},
            "players": [
                {"subject": "me", "teamId": "Red", "stats": None},
                {"subject": "foe", "teamId": "Blue"},
            ],
            "teams": [{"teamId": "Red", "won": True}],
            "roundResults": [{"playerStats": [blank]}],
        },
    )
    check(kd_hs(riot, "me")[2] == "ok", "one match with null stats lost the row its K/D")
    _STATS.clear()
    with mock.patch.object(match_details, "names_known", return_value=False):
        check(kd_hs(riot, "me")[2] == "ok" and not _STATS, "a K/D was kept without gun names")
    # Only a board's own lookups count as the board moving.
    with mock.patch(f"{__name__}.BACK_POOL") as boards:
        kd_hs(riot, "me", background=True)
        check(not boards.map.called, "a fill's lookups passed for a board's")
    _STATS.clear()

    def counted_late(*_: Any) -> dict[str, Any]:
        DEPTH["days"] = 7
        return {}

    with mock.patch(f"{__name__}.habits_of", side_effect=counted_late):
        check(kd_hs(riot, "me")[2] == "throttled" and not _STATS, "the old Within was kept")
    DEPTH["days"] = 30

    # The list a changed setting overtook is neither used nor kept.
    def overtaken(_: str, **__: Any) -> dict[str, Any]:
        DEPTH["days"] = 7
        return {"History": [{"MatchID": "g1", "QueueID": "competitive"}]}

    match_lists.LISTED.clear()
    with mock.patch.object(riot, "pd_get", side_effect=overtaken):
        check(kd_hs(riot, "me")[2] == "throttled")
    check("me" not in match_lists.LISTED, match_lists.LISTED)
    DEPTH["days"] = 30


def _self_check() -> None:
    from unittest import mock

    import encounter_log

    # Read already, since the real file is the app's.
    BUDGET.loaded = True
    with (
        mock.patch.object(encounter_log, "regulars", return_value=set()),
        mock.patch.object(match_details, "names_known", return_value=True),
    ):
        _check_unread()
        _check_gaps()
        _check_modes()
        _check_reads()
        _check_progress()
        _check_kept()
    print("player_stats self-check OK (gaps, modes, reads, progress, and what is kept)")


if __name__ == "__main__":
    _self_check()
