# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Finished matches and each player's read of them, asked of Riot once and kept in memory."""

from __future__ import annotations

import contextlib
import math
import threading
import time
from functools import partial
from typing import TYPE_CHECKING, Any

import clean_match
import match_reads
import requests
import valapi
from agents import resolve_agent
from common import console_logger
from common.check import check, present, until
from kept_matches import keep_known, kept_detail, slim
from lookups import CACHE_LOCK, PATIENCE, RETRY_SECS, cache_put, is_throttled, said_no
from match_cache import MatchCache
from match_tally import player_in, standard

if TYPE_CHECKING:
    from collections.abc import Iterator

# These are compressed, so the spatial data the Tendencies section reads stays without hundreds
# of parsed object trees in memory. Only the compressed payloads count toward the 16 MiB, and
# workers still decode the matches they are measuring.
DETAILS = MatchCache(max_entries=200, max_bytes=16 * 1024 * 1024)
# Every match read since the last clear-out, for the count of games still to come.
READ: set[str] = set()
_READ_MAX = 20_000
READS: dict[str, dict[str, Any] | None] = {}
_READS_MAX = 4000
_MOST_NOTED = 5000
# Matches Riot said it doesn't have, and when. One it hasn't posted yet, or
# can't show, is left alone for a minute at a time.
FAILED: dict[str, float] = {}
# Matches nobody answered for, when, and how long to leave them alone. That
# starts short, since a connection can be back in seconds, and doubles up to a
# minute, since asking at every board would use up Riot's limit.
UNANSWERED: dict[str, tuple[float, float]] = {}
_UNANSWERED_SECS = 20.0

# Match details being fetched right now, so two rows reading a game they
# played together ask Riot for it once.
# Whether one of them may be waiting out Riot's limit is kept beside the lock.
_FETCHING: dict[str, tuple[threading.Lock, int, bool]] = {}
_FETCHING_LOCK = threading.Lock()

_log = console_logger("reveal")


@contextlib.contextmanager
def fetching(mid: str, *, background: bool = False) -> Iterator[bool]:
    """Have one thread at a time read `mid`, giving whether this one may."""
    # Counted, since a lock dropped while a thread still waits on it lets the
    # next one make a new lock and fetch alongside that thread. A background
    # read gets False when somebody else has the match for longer than it waits.
    with _FETCHING_LOCK:
        lock, users, patient = _FETCHING.get(mid, (threading.Lock(), 0, False))
        _FETCHING[mid] = (lock, users + 1, patient or not background)
    mine = lock.acquire(timeout=(0 if patient else PATIENCE) if background else -1)
    try:
        yield mine
    finally:
        if mine:
            lock.release()
        with _FETCHING_LOCK:
            lock, users, patient = _FETCHING[mid]
            if users > 1:
                _FETCHING[mid] = (lock, users - 1, patient)
            else:
                del _FETCHING[mid]


def names_known() -> bool:
    """Whether valorant-api's lists of guns and maps have arrived."""
    # A game read before valorant-api's lists arrive has no gun names and no
    # distance from spawn, so nothing keeps that read.
    return bool(valapi.weapons() and valapi.get("maps"))


def trim_read() -> None:
    """Forget which matches were read once there are too many."""
    # About 200 ids a match, for days on end. Forgetting them only makes
    # the next progress line count a few games as unread.
    if len(READ) > _READ_MAX:
        READ.clear()


def _unplaced(md: dict[str, Any]) -> dict[str, Any]:
    def kill(k: Any) -> Any:
        if not isinstance(k, dict):
            return k
        return {f: v for f, v in k.items() if f not in ("playerLocations", "victimLocation")}

    def stats(ps: Any) -> Any:
        if not isinstance(ps, dict) or not ps.get("kills"):
            return ps
        return {**ps, "kills": [kill(k) for k in ps["kills"]]}

    def played(i: int, rr: Any) -> Any:
        if not isinstance(rr, dict):
            return rr
        lean = {**rr, "playerStats": [stats(ps) for ps in rr.get("playerStats") or []]}
        return {**lean, "_uneven": True} if i in uneven else lean

    if "roundResults" not in md:
        return md
    # Marked while the positions that show them are still there.
    uneven = clean_match.uneven_rounds(md)
    return {**md, "roundResults": [played(i, rr) for i, rr in enumerate(md["roundResults"] or [])]}


def remember(mid: str, md: dict[str, Any]) -> dict[str, Any]:
    """Measure a match for everybody in it, and keep it without its positions."""
    clean: dict[str, Any] | None = None
    # Asked once, since the lists can arrive while the players are measured.
    named = names_known()
    for player in md.get("players") or []:
        sub = str(player.get("subject") or "") if isinstance(player, dict) else ""
        if sub and standard(md, sub):
            if clean is None:
                # Cleaned once, so all ten players share one reading of the rounds.
                try:
                    clean = clean_match.cleaned(md)[0]
                except Exception as e:
                    _log(f"brief could not clean {mid[:8]}: {type(e).__name__}: {e}")
                    clean = md
            measure(mid, clean, sub, named=named)
    FAILED.pop(mid, None)
    UNANSWERED.pop(mid, None)
    # One read without the names is measured again, and needs its positions.
    lean = md
    if named:
        try:
            lean = _unplaced(md)
        except Exception as e:
            _log(f"couldn't take the positions out of {mid[:8]}: {type(e).__name__}: {e}")
    DETAILS.put(mid, lean)
    return lean


def measure(mid: str, md: dict[str, Any], puuid: str, *, named: bool) -> dict[str, Any] | None:
    """Return the Tendencies read of one match for `puuid`, from the one in hand if there is one."""
    key = f"{mid}:{puuid}"
    read: dict[str, Any] | None = None
    with CACHE_LOCK:
        known = key in READS
        if known:
            # Used again, so it goes to the back of the line to be dropped.
            read = READS[key] = READS.pop(key)
    if not known:
        try:
            read = match_reads.match_reads(md, puuid)
        except Exception as e:
            _log(f"brief could not read {mid[:8]} for {puuid[:8]}: {type(e).__name__}: {e}")
        if named:
            cache_put(READS, _READS_MAX, key, read)
    if read and not read.get("agent"):
        # Read before valorant-api listed the agent.
        agent = resolve_agent((player_in(md, puuid) or {}).get("characterId"))
        if agent:
            read["agent"] = agent["name"]
    return read


def played(auth: Any, mid: str, *, retries: int = 0, patience: float = math.inf) -> Any:
    """Return a finished match's details, from the ones in hand before Riot's.

    With `patience`, a match that takes longer than that to ask for is left out.
    """
    with fetching(mid, background=patience < math.inf) as mine:
        md: Any = DETAILS.get(mid)
        if not mine:
            return md or {"status": 429}
        if md is not None:
            return md
        md = kept_detail(mid)
        if md is not None:
            keep_known(mid, md, getattr(auth, "puuid", None))
            return md
        md = auth.pd_get(
            f"/match-details/v1/matches/{mid}", retries=retries, urgent=True, patience=patience
        )
        if not isinstance(md, dict) or "players" not in md:
            return md
        md = slim(md)
        keep_known(mid, md, getattr(auth, "puuid", None))
        READ.add(mid)
        remember(mid, md)
        return md


def detail(auth: Any, mid: str, *, background: bool) -> Any:
    """Return a match, or "throttled" or "failed" when there are no details of it."""
    with fetching(mid, background=background) as mine:
        if not mine:
            return DETAILS.get(mid) or "throttled"
        if (hit := DETAILS.get(mid)) is not None:
            return hit
        if (kept := kept_detail(mid)) is None:
            failed = FAILED.get(mid)
            if failed is not None and time.monotonic() - failed < RETRY_SECS:
                return "failed"
            asked, wait = UNANSWERED.get(mid, (0.0, 0.0))
            if wait and time.monotonic() - asked < wait:
                return "failed"
            got: Any = None
            try:
                got = auth.pd_get(
                    f"/match-details/v1/matches/{mid}",
                    retries=0 if background else 3,
                    background=background,
                )
            except requests.RequestException as e:
                _log(f"match {mid[:8]} failed: {type(e).__name__}: {e}")
            if is_throttled(got):
                return "throttled"
            if not isinstance(got, dict) or "players" not in got:
                if said_no(got):
                    cache_put(FAILED, _MOST_NOTED, mid, time.monotonic())
                else:
                    wait = min(RETRY_SECS, 2 * wait or _UNANSWERED_SECS)
                    cache_put(UNANSWERED, _MOST_NOTED, mid, (time.monotonic(), wait))
                return "failed"
            kept = slim(got)
        # While its positions are still there, since the copy in memory has none.
        keep_known(mid, kept, auth.puuid)
        READ.add(mid)
        return remember(mid, kept)


def _check_fetching() -> None:
    inside, most = [0], [0]

    def one_fetch(delay: float) -> None:
        time.sleep(delay)
        with fetching("same"):
            inside[0] += 1
            most[0] = max(most[0], inside[0])
            time.sleep(0.03)
            inside[0] -= 1

    fetches = [threading.Thread(target=one_fetch, args=(n * 0.01,)) for n in range(8)]
    for fetch in fetches:
        fetch.start()
    for fetch in fetches:
        fetch.join()
    check(most[0] == 1 and not _FETCHING, (most, _FETCHING))

    # Two background reads of one match share it, and one doesn't wait for a
    # lookup that can wait a minute.
    for background, shared in ((True, True), (False, False)):
        with fetching("shared", background=background):
            taken: list[bool] = []

            def second(seen: list[bool] = taken) -> None:
                with fetching("shared", background=True) as mine:
                    seen.append(mine)

            other = threading.Thread(target=second)
            other.start()
            if shared:
                until(lambda: _FETCHING["shared"][1] == 2)
            else:
                other.join(1)
            waiting = other.is_alive()
        other.join(10)
        check((waiting, taken) == (shared, [shared]), (background, waiting, taken))


def _check_played() -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    import encounter_log
    import kept_matches

    mid = "12345678-1234-1234-1234-123456789abc"
    game = {"players": [{"subject": "me"}], "matchInfo": {"gameStartMillis": time.time() * 1000}}
    asked: list[str] = []
    answers: list[Any] = [{"errorCode": "DOWN"}, game]

    def riot(path: str, **_: Any) -> Any:
        asked.append(path)
        return answers.pop(0)

    mine = mock.Mock(pd_get=riot, puuid="me")
    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch.object(kept_matches, "_DIR", Path(tmp)),
        mock.patch.object(encounter_log, "regulars", return_value={"often"}),
    ):
        check(played(mine, mid) == {"errorCode": "DOWN"} and mid not in DETAILS)
        first = played(mine, mid)
        check(first["players"] == [{"subject": "me"}] and played(mine, mid) == first, first)
        kept = (Path(tmp) / f"{mid}.json.gz").exists()
        check(len(asked) == 2 and kept, (asked, kept))
        DETAILS.clear()
        check(played(mine, mid) == first and len(asked) == 2, "not read from disk")
        # A regular's game is kept for a month whoever it is read for first, and
        # so is one that was kept for less before you met them that often.
        reads: tuple[Any, ...] = (played, partial(detail, background=True))
        for number, read in enumerate(reads, 2):
            other = f"{number}{mid[1:]}"
            met = {**game, "players": [{"subject": "stranger"}, {"subject": "often"}]}
            kept_matches.keep_detail(other, met) if number == 2 else answers.append(met)
            read(mine, other)
            check((Path(tmp) / f"{other}.month.json.gz").exists(), number)
        DETAILS.clear()


def _check_measured() -> None:
    from unittest import mock

    with mock.patch.object(match_reads, "match_reads", return_value={}):
        measure("nameless", {}, "p", named=False)
    check(not READS, "a read without gun names was kept")

    # valorant-api lists the agent only after the match was measured.
    new = {"name": "Newcomer", "color": "#123456"}
    game = {"players": [{"subject": "me", "characterId": "new"}]}
    with mock.patch.object(match_reads, "match_reads", return_value={"matchId": "n1"}):
        measure("n1", game, "me", named=True)
        with mock.patch(f"{__name__}.resolve_agent", return_value=new):
            check(present(measure("n1", game, "me", named=True))["agent"] == "Newcomer")
    READS.clear()


def _check_shots_unplaced() -> None:
    # Hits on yourself and your team don't count, and neither does a round
    # somebody sat out, whether or not the positions are still there.
    from match_tally import shots_by_player

    def hit(receiver: str, heads: int) -> dict[str, Any]:
        return {"receiver": receiver, "headshots": heads, "bodyshots": 1, "damage": 50}

    names = [f"p{n}" for n in range(10)]

    def kill(standing: list[str]) -> dict[str, Any]:
        stood = [{"subject": s, "location": {"x": 1, "y": 1}} for s in standing]
        return {"killer": "p0", "victim": "p5", "playerLocations": stood}

    even = {
        "subject": "p0",
        "kills": [kill(names)] * 3,
        "damage": [hit("p5", 1), hit("p1", 0), hit("p0", 0)],
    }
    away = {"subject": "p0", "kills": [kill(names[:9])] * 3, "damage": [hit("p6", 9)]}
    whole: dict[str, Any] = {
        "matchInfo": {},
        "players": [
            {"subject": s, "teamId": "Red" if n < 5 else "Blue"} for n, s in enumerate(names)
        ],
        "roundResults": [
            {"roundNum": 0, "playerStats": [even]},
            {"roundNum": 1, "playerStats": [away]},
        ],
    }
    shots = shots_by_player(whole)
    check(shots == {"p0": (1, 2)} and shots_by_player(_unplaced(whole)) == shots, shots)
    alone = {**whole, "roundResults": [{"roundNum": 0, "playerStats": [away]}]}
    check(shots_by_player(alone) == {"p0": (9, 10)}, "with no even round left, none counted")
    left_early = {**whole, "roundResults": [*whole["roundResults"], whole["roundResults"][1]]}
    check(shots_by_player(left_early) == {"p0": (19, 22)}, "one even round of three stood for all")


def _placed_match(mid: str) -> dict[str, Any]:
    kill = {
        "killer": "p0",
        "victim": "p5",
        "roundTime": 1000,
        "finishingDamage": {"damageType": "Weapon"},
        "victimLocation": {"x": 0, "y": 0},
        "playerLocations": [
            {"subject": "p0", "location": {"x": 300, "y": 400}},
            {"subject": "p1", "location": {"x": 0, "y": 0}},
        ],
    }
    started = {"queueID": "competitive", "gameStartMillis": time.time() * 1000}
    return {
        "matchInfo": {"matchId": mid, **started},
        "players": [{"subject": f"p{i}", "teamId": "Red" if i < 5 else "Blue"} for i in range(10)],
        "roundResults": [
            {
                "roundNum": 0,
                "winningTeam": "Red",
                "winningTeamRole": "Attacker",
                "playerStats": [{"subject": "p0", "kills": [kill]}],
            }
        ],
    }


def _check_positions() -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    import kept_matches

    mid = "12345678-1234-1234-1234-123456789abc"
    md = _placed_match(mid)
    places = match_reads.Places(
        {"callouts": [{"superRegionName": "Attacker Side", "location": {"x": 0, "y": 0}}]}
    )
    whole = match_reads.match_reads

    def offline(detail: dict[str, Any], who: str) -> dict[str, Any] | None:
        return whole(
            detail, who, places=places, weapon_name=lambda _: None, map_name=lambda _: "Fixture"
        )

    def read(detail: dict[str, Any] | None) -> dict[str, Any]:
        return present(offline(detail or {}, "p0"), "fixture must have a Tendencies read")

    expected = read(md)
    check(expected["sums"]["kill_dist_mean"] == [500.0, 1.0], expected)
    check(expected["positional"]["attack"]["forward"] == 500.0, expected)
    check(expected["positional"]["attack"]["separation"] == 500.0, expected)
    slimmed = slim(md)
    check(read(slimmed) == expected, "slimming changed Tendencies")
    cache = MatchCache(max_entries=1, max_bytes=1024 * 1024)
    cache.put(mid, slimmed)
    check(cache.get(mid) == slimmed, "memory cache changed match details")
    check(read(cache.get(mid)) == expected, "the memory cache changed Tendencies")
    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch.object(kept_matches, "_DIR", Path(tmp)),
    ):
        kept_matches.keep_detail(mid, slimmed)
        check(read(kept_detail(mid)) == expected, "the disk cache changed Tendencies")
    with mock.patch.object(match_reads, "match_reads", side_effect=offline):
        lean = remember(mid, {**slimmed, "teams": [{"teamId": "Red", "won": True}]})
    kills = [k for rr in lean["roundResults"] for ps in rr["playerStats"] for k in ps["kills"]]
    check(kills and not any("playerLocations" in k for k in kills), "cached without positions")
    check(DETAILS.get(mid) == lean, "the lean copy is what is cached")
    check(READS[f"{mid}:p0"] == expected, "measured before the positions went")
    check(slimmed["roundResults"][0]["playerStats"][0]["kills"][0]["playerLocations"], "kept whole")


def _self_check() -> None:
    from unittest import mock

    with mock.patch(f"{__name__}.names_known", return_value=True):
        _check_fetching()
        _check_played()
        _check_measured()
        _check_shots_unplaced()
        _check_positions()
    print("match_details self-check OK (asked once, kept, and measured before positions go)")


if __name__ == "__main__":
    _self_check()
