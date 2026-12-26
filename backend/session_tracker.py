# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Today's ranked session for the board's footer, and each match's result as it ends."""

from __future__ import annotations

import logging
import threading
import time
from typing import Any

import acts
import encounter_log
import history
import overseerlog
import past_games
from common import data_path, opened, write_atomic
from common.check import check, present
from match_details import played
from match_tally import match_line, player_in, shots_by_player
from vconstants import ladder_place, rr_moved

LOG = overseerlog.get_logger("backend")

_PATH = data_path("sessions.json")
_LOCK = threading.RLock()
_GAP = 2 * 3600
# Riot dates a match by when it started, and a ranked game runs about forty
# minutes, so the gap is measured from a start plus this.
_GAME = 45 * 60
_MAX_POINTS = 40
# How often Riot's list is read again, and when after a match ends, since it
# posts the match's rating a little after.
_REFRESH = 120
_AFTER_MATCH = (15, 45, 120)
# Retries for a match's details, which Riot is slow to post too.
# Riot has taken over five minutes to post a match's details, and a match
# that gives up first never reaches History.
_DETAIL_WAITS = (0, 20, 60, 180, 420)

# How long a read of the list that failed is left alone.
_RETRY = 30

_STATE: dict[str, Any] = {"prev_state": None, "recorded": set()}
# The accounts whose list is being read.
_READING: set[str] = set()
# The last board of the match each account is in, until that account is seen
# out of it. Riot sends a match's details to somebody who was in it.
_PLAYING: dict[str, dict[str, Any]] = {}
_FAILED: dict[str, float] = {}
_UPDATES: dict[str, tuple[float, list[dict[str, Any]]]] = {}
_STANDING: dict[str, tuple[int, float]] = {}
# Riot takes a moment to charge a dodge.
_DODGE_WAIT = 20


def _load(raw: Any) -> dict[str, list[dict[str, Any]]]:
    accounts = raw.get("accounts") if isinstance(raw, dict) else None
    if not isinstance(accounts, dict):
        return {}
    out: dict[str, list[dict[str, Any]]] = {}
    for puuid, account in accounts.items():
        if not isinstance(account, dict):
            continue
        points = account.get("points")
        if isinstance(points, list):
            out[str(puuid)] = [p for p in points if isinstance(p, dict)][-_MAX_POINTS:]
    return out


_POINTS, _OURS = opened(_PATH, _load)


def _save() -> None:
    store = {"version": 3, "accounts": {k: {"points": v} for k, v in _POINTS.items()}}
    if _OURS:
        write_atomic(_PATH, store, prefix=".sessions-")


def session(
    matches: list[dict[str, Any]], results: dict[str, Any], now: float
) -> list[dict[str, Any]]:
    """Return the session's matches as points, oldest first."""
    played = sorted(
        (
            m
            for m in matches
            if m.get("MatchID")
            and m.get("MapID")
            and isinstance(m.get("MatchStartTime"), (int, float))
        ),
        key=lambda m: float(m["MatchStartTime"]),
    )
    kept: list[dict[str, Any]] = []
    later = now
    for match in reversed(played):
        at = float(match["MatchStartTime"]) / 1000
        if later - at >= _GAP + _GAME:
            break
        kept.append(match)
        later = at
    points = []
    for match in reversed(kept):
        earned = match.get("RankedRatingEarned")
        guess = None
        if isinstance(earned, int) and earned:
            guess = "Victory" if earned > 0 else "Defeat"
        points.append(
            {
                "matchId": match["MatchID"],
                "ts": int(float(match["MatchStartTime"]) / 1000),
                "result": results.get(match["MatchID"]) or guess,
                "delta": earned,
                "actual": rr_moved(match),
                "tier": match.get("TierAfterUpdate"),
                "rr": match.get("RankedRatingAfterUpdate"),
            }
        )
    return points


def _fetch(you: Any, me: str, waits: tuple[float, ...] = (0,)) -> None:
    try:
        for wait in waits:
            time.sleep(wait)
            asked = time.time()
            try:
                cu = you.auth.pd_get(
                    f"/mmr/v1/players/{me}/competitiveupdates"
                    f"?startIndex=0&endIndex=20&queue=competitive"
                )
            except Exception as e:
                LOG.warning("competitive updates lookup failed: %r", e)
                cu = None
            matches = cu.get("Matches") if isinstance(cu, dict) else None
            if not isinstance(matches, list):
                _FAILED[me] = time.time()
                continue
            _FAILED.pop(me, None)
            _read_standing(you)
            with _LOCK:
                _UPDATES[me] = (asked, [m for m in matches if isinstance(m, dict)])
    finally:
        _READING.discard(me)


def _refresh(you: Any, waits: tuple[float, ...] = (0,), *, force: bool = False) -> None:
    me = str(getattr(you, "puuid", None) or "")
    if not me or (me in _READING and not force):
        return
    with _LOCK:
        fetched = _UPDATES.get(me, (0.0, []))[0]
    now = time.time()
    if not force and (0 <= now - fetched < _REFRESH or 0 <= now - _FAILED.get(me, 0.0) < _RETRY):
        return
    _READING.add(me)
    threading.Thread(target=_fetch, args=(you, me, waits), daemon=True, name="session").start()


def _self_rr(you: Any, match_id: str) -> dict[str, Any]:
    path = f"/mmr/v1/players/{you.puuid}/competitiveupdates?startIndex=0&endIndex=5"
    try:
        updates = (you.auth.pd_get(f"{path}&queue=competitive") or {}).get("Matches") or []
        update = next((u for u in updates if u.get("MatchID") == match_id), None)
        if update is None:
            return {}
        return {
            "delta": update.get("RankedRatingEarned"),
            "actual": rr_moved(update),
            "tier": update.get("TierAfterUpdate"),
            "tierBefore": update.get("TierBeforeUpdate"),
            "rr": update.get("RankedRatingAfterUpdate"),
        }
    except Exception as e:
        LOG.warning("rr lookup for match %s failed: %r", match_id, e)
        return {}


def _point(you: Any, board: dict[str, Any]) -> dict[str, Any] | None:
    match_id = board.get("matchId")
    if not match_id or match_id == "lobby":
        return None
    md = played(you.auth, match_id)
    me = player_in(md, you.puuid) if isinstance(md, dict) else None
    if me is None:
        return None
    line = match_line(md, me, shots_by_player(md))
    competitive = (board.get("mode") or "").lower() == "competitive"
    rr = _self_rr(you, match_id) if competitive else {}
    return {
        "matchId": match_id,
        "puuid": you.puuid,
        "ts": int(time.time()),
        **{k: line[k] for k in ("map", "mode", "result", "scores")},
        "delta": rr.get("delta"),
        "actual": rr.get("actual"),
        "tier": rr.get("tier"),
        "tierBefore": rr.get("tierBefore"),
        "rr": rr.get("rr"),
        "agent": line["agent"] or "Unknown",
        **{k: line[k] for k in ("kills", "deaths", "assists", "kd", "acs", "hsPct")},
        "resultExact": True,
    }


def _record(you: Any, board: dict[str, Any]) -> None:
    try:
        point = None
        for wait in _DETAIL_WAITS:
            time.sleep(wait)
            try:
                point = _point(you, board) or point
            except Exception as e:
                LOG.warning("match %s didn't come back, trying again: %r", board.get("matchId"), e)
            competitive = point and (point.get("mode") or "").lower() == "competitive"
            if point and (not competitive or point.get("delta") is not None):
                break
        if not point:
            LOG.warning("match %s never had details to record", board.get("matchId"))
            return
        try:
            encounter_log.record_result(board, point.get("result"))
        except Exception as e:
            LOG.warning("logging how match %s ended failed: %r", board.get("matchId"), e)
        history.record(point)
        if (point.get("mode") or "").lower() == "competitive":
            with _LOCK:
                points = _POINTS.setdefault(str(point["puuid"]), [])
                if all(p.get("matchId") != point["matchId"] for p in points):
                    points.append(point)
                    del points[:-_MAX_POINTS]
                    _save()
            # Not from the match, since a dodge can have come after it.
            _read_standing(you)
        # Last, since it asks Riot again and can wait on the minute's budget,
        # and a scoreboard that won't save must not cost the session its game.
        past_games.keep(you.auth, str(point["matchId"]), seen=board.get("players"), owner=you.puuid)
    except Exception:
        LOG.exception("recording match %s failed", board.get("matchId"))


def _read_standing(you: Any, wait: float = 0) -> None:
    time.sleep(wait)
    try:
        me = str(you.puuid)
        season = acts.season_id(you.auth)
        r = you.auth.pd_get(f"/mmr/v1/players/{me}")
        seasons = (((r or {}).get("QueueSkills") or {}).get("competitive") or {}).get(
            "SeasonalInfoBySeasonID"
        ) or {}
        cur = (seasons.get(season) or {}) if season else {}
        at = ladder_place(cur.get("CompetitiveTier"), cur.get("RankedRating"))
        if at is not None:
            with _LOCK:
                _STANDING[me] = (at, time.time())
    except Exception as e:
        LOG.warning("standing lookup failed: %r", e)


def observe(board: dict[str, Any], you: Any) -> None:
    """Follow a board's state, and record a match's result once it ends."""
    # It says menus, but it stands in for a match that Riot didn't send.
    if board.get("waiting") == "match":
        return
    state = board.get("state")
    prev, _STATE["prev_state"] = _STATE["prev_state"], state
    _refresh(you)
    if prev == "PREGAME" and state == "MENUS":
        threading.Thread(
            target=_read_standing, args=(you, _DODGE_WAIT), daemon=True, name="standing"
        ).start()
    me = str(getattr(you, "puuid", None) or "")
    snap = _PLAYING.get(me)
    if state == "INGAME":
        if not board.get("matchId"):
            return
        _PLAYING[me] = board
        # A crash and rejoin reads as the match ending, so one that's on
        # again gets recorded again when it really ends.
        with _LOCK:
            _STATE["recorded"].discard((me, board["matchId"]))
        # The boards can go from one match straight to the next when the
        # client didn't answer in between.
        if snap and snap.get("matchId") != board["matchId"]:
            _ended(you, me, snap)
    elif state in ("MENUS", "PREGAME") and snap:
        del _PLAYING[me]
        _ended(you, me, snap)


def _ended(you: Any, me: str, snap: dict[str, Any]) -> None:
    _refresh(you, _AFTER_MATCH, force=True)
    key = (me, snap.get("matchId"))
    with _LOCK:
        if key in _STATE["recorded"]:
            return
        _STATE["recorded"].add(key)
    # The match's details take a few calls to Riot, so the board doesn't wait.
    name = f"record-{str(key[1])[:8]}"
    threading.Thread(target=_record, args=(you, snap), daemon=True, name=name).start()


def attach(board: dict[str, Any]) -> dict[str, Any]:
    """Add today's session to a board."""
    me = str(board.get("selfPuuid"))
    with _LOCK:
        fetched, matches = _UPDATES.get(me, (0.0, []))
        results = {str(p.get("matchId")): p.get("result") for p in _POINTS.get(me, [])}
        standing = _STANDING.get(me)
    points = session(matches, results, time.time())
    # A read from before Riot's list could be missing its newest match.
    fresh = standing[0] if standing and standing[1] >= fetched else None
    deltas = [p["delta"] for p in points if isinstance(p.get("delta"), (int, float))]
    board["session"] = {"net": sum(deltas), "actual": actual(points, fresh), "points": points}
    return board


def actual(points: list[dict[str, Any]], standing: int | None = None) -> int | None:
    """How far the session really moved the rating, or None for one too old to say."""
    if not points:
        return None
    first, last = points[0], points[-1]
    after_first = ladder_place(first.get("tier"), first.get("rr"))
    moved = first.get("actual")
    if after_first is None or not isinstance(moved, int):
        return None
    end = ladder_place(last.get("tier"), last.get("rr")) if standing is None else standing
    return None if end is None else end - (after_first - moved)


if __name__ == "__main__":
    logging.disable()
    hour = 3600
    games = ((0, 20), (5, -15), (6, 18), (7, 21))
    games_played = [
        {"MatchID": f"m{t}", "MapID": "/Game/Maps/Ascent", "MatchStartTime": t * hour * 1000}
        | {"RankedRatingEarned": d}
        for t, d in games
    ]
    games_played.append({"MatchID": "dodge", "MapID": "", "MatchStartTime": 7 * hour * 1000})
    now_ids = [p["matchId"] for p in session(games_played, {}, 8 * hour)]
    check(now_ids == ["m5", "m6", "m7"], now_ids)
    check(session(games_played, {}, 7 * hour + 2 * hour + _GAME) == [])
    check(session(games_played[::-1], {}, 8 * hour)[0]["matchId"] == "m5", "any order")
    seen = session(games_played, {"m7": "Draw"}, 8 * hour)
    check([p["result"] for p in seen] == ["Defeat", "Victory", "Draw"], seen)
    up = {"TierBeforeUpdate": 12, "RankedRatingBeforeUpdate": 90}
    check(rr_moved({**up, "TierAfterUpdate": 13, "RankedRatingAfterUpdate": 10}) == 20)
    held = {"TierBeforeUpdate": 13, "RankedRatingBeforeUpdate": 0}
    check(rr_moved({**held, "TierAfterUpdate": 13, "RankedRatingAfterUpdate": 0}) == 0)
    top = {"TierBeforeUpdate": 24, "RankedRatingBeforeUpdate": 95}
    check(rr_moved({**top, "TierAfterUpdate": 25, "RankedRatingAfterUpdate": 118}) == 23)
    check(rr_moved({"TierAfterUpdate": 13, "RankedRatingAfterUpdate": 10}) is None)
    won = {"ts": 100, "tier": 12, "rr": 70, "actual": 20}
    lost = {"ts": 200, "tier": 12, "rr": 52, "actual": -15}
    check(actual([won]) == 20)
    check(actual([won, lost]) == 2, "a dodge between matches counts")
    check(actual([won, lost], 1249) == -1, "a dodge after the last match counts")
    check(actual([{"ts": 1, "delta": -18}]) is None, "an older point can't say")
    check(actual([]) is None)

    from types import SimpleNamespace
    from unittest import mock

    signed_in = SimpleNamespace(puuid="me", auth=None)
    ends = [{"state": s, "matchId": "m"} for s in ("INGAME", "MENUS", "INGAME", "MENUS", "MENUS")]
    ends.insert(1, {"state": "MENUS", "waiting": "match"})
    ends.insert(2, {"state": "INGAME", "matchId": "m"})
    with mock.patch.object(threading, "Thread") as thread:
        for shown in ends:
            observe(shown, signed_in)
    started = [call.kwargs["target"] for call in thread.call_args_list]
    check(started.count(_record) == 2, "a rejoined match is recorded when it really ends")

    def recorded(*seen_boards: tuple[str, str, str | None]) -> list[tuple[str, str]]:
        """Return who each match was recorded for, given (account, state, match) boards."""
        with mock.patch.object(threading, "Thread") as made:
            for who, state, match_id in seen_boards:
                you = SimpleNamespace(puuid=who, auth=None)
                observe({"state": state, "matchId": match_id}, you)
        calls = [c.kwargs["args"] for c in made.call_args_list if c.kwargs["target"] is _record]
        return [(you.puuid, shown["matchId"]) for you, shown in calls]

    a_plays, b_menus = ("a", "INGAME", "m1"), ("b", "MENUS", None)
    check(recorded(a_plays, ("a", "PREGAME", "m2")) == [("a", "m1")], "agent select came next")
    check(
        recorded(a_plays, ("a", "INGAME", "m2"), ("a", "MENUS", None)) == [("a", "m1"), ("a", "m2")]
    )
    check(recorded(a_plays, b_menus) == [], "a match was looked up as another account's")
    check(recorded(("a", "MENUS", None)) == [("a", "m1")], "it was gone when the account came back")

    riot = mock.Mock(puuid="r")
    riot.auth.pd_get.return_value = {"httpStatus": 503}
    _READING.clear()
    with mock.patch(f"{__name__}._read_standing"):
        _fetch(riot, "r")
        with mock.patch.object(threading, "Thread") as thread:
            _refresh(riot)
            check(not thread.called, "a failing service was asked again at once")
            _FAILED["r"] -= _RETRY
            _refresh(riot)
            _refresh(riot)
            check(thread.call_count == 1, "it was never asked again, or twice at once")
            _refresh(SimpleNamespace(puuid="r2", auth=None))
            check(thread.call_count == 2, "one account's read held up another's")
    _READING.clear()
    ranked_up = {"MatchID": "m", "TierBeforeUpdate": 0, "TierAfterUpdate": 14}
    riot.auth.pd_get.return_value = {"Matches": [ranked_up]}
    ended = {"matchInfo": {"queueID": "competitive"}, "players": [{"subject": "r"}]}
    with mock.patch(f"{__name__}.played", return_value=ended):
        placed = _point(riot, {"matchId": "m", "mode": "Competitive"}) or {}
        riot.auth.reset_mock()
        check(present(_point(riot, {"matchId": "m", "mode": "Unrated"}))["agent"] == "Unknown")
        check(not riot.auth.mock_calls, "a rank nobody shows was read")
    check(placed.get("tierBefore") == 0, "a placement read as a change of rank")

    done = {"matchId": "m", "puuid": "me", "mode": "Unrated", "result": "Victory"}
    with (
        mock.patch(f"{__name__}._DETAIL_WAITS", (0, 0, 0)),
        mock.patch(f"{__name__}._point", side_effect=[OSError("timed out"), None, done]),
        mock.patch.object(encounter_log, "record_result", side_effect=OSError("locked")) as told,
        mock.patch.object(history, "record") as kept_point,
        mock.patch.object(past_games, "keep") as kept_game,
    ):
        _record(signed_in, {"matchId": "m"})
    check(told.called and kept_point.called and kept_game.called, "one failed request ended it")

    rated = {"Matches": [{**ranked_up, "RankedRatingEarned": 18}]}
    riot.auth.pd_get.side_effect = [{"httpStatus": 429}, OSError("down"), rated]
    with (
        mock.patch(f"{__name__}._DETAIL_WAITS", (0, 0, 0, 0)),
        mock.patch(f"{__name__}.played", return_value=ended),
        mock.patch(f"{__name__}._read_standing"),
        mock.patch(f"{__name__}._save"),
        mock.patch.object(encounter_log, "record_result"),
        mock.patch.object(history, "record") as kept_point,
        mock.patch.object(past_games, "keep"),
    ):
        _record(riot, {"matchId": "m", "mode": "Competitive"})
    check(kept_point.call_args.args[0]["delta"] == 18, "a refused rating read as none")
    riot.auth.pd_get.side_effect = None

    now_at = {"CompetitiveTier": 12, "RankedRating": 17}
    riot.auth.pd_get.return_value = {
        "QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": {"act": now_at}}}
    }
    ranked = {**done, "puuid": "r", "mode": "Competitive", "delta": 20, "tier": 12, "rr": 20}
    with (
        mock.patch(f"{__name__}._point", return_value=ranked),
        mock.patch.object(acts, "season_id", return_value="act"),
        mock.patch("common.jsonstore.read_json", side_effect=PermissionError("held")),
        mock.patch(f"{__name__}.write_atomic") as written,
        mock.patch.object(encounter_log, "record_result"),
        mock.patch.object(history, "record"),
        mock.patch.object(past_games, "keep"),
    ):
        _POINTS, _OURS = opened(_PATH, _load)
        _record(riot, {"matchId": "m"})
    check(_POINTS["r"] == [ranked] and not written.called, "a store in use was saved over")
    check(_STANDING["r"][0] == ladder_place(12, 17), "a dodge since the match was forgotten")
    print("session_tracker self-check OK")
