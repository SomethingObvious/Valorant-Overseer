# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Reads a player's career from Riot, and keeps it until they finish another game."""

from __future__ import annotations

import math
import threading
import time
from typing import Any

import requests
import valapi
from agents import resolve_agent
from career import STANDARD_QUEUES, career_mids, career_summary, rating_run
from common import console_logger
from common.check import check, present
from identity import fallback_name, reveal_names
from lookups import CAREER_POOL, MANY, PATIENCE, cache_put, said_no
from match_details import DETAILS, fetching, names_known, played
from match_lists import LISTED, STARTS
from match_tally import kills_by_gun, match_line, player_in, player_line, shots_by_player
from rounds import buy_habits, rounds_played
from vconstants import rank_from_tier

_PAGE = 20
# Each career with the matches in it, or with none when Riot kept some of it back.
_CAREERS: dict[str, tuple[dict[str, Any], tuple[str, ...]]] = {}

_log = console_logger("reveal")


def player_career(auth: Any, puuid: str, count: int = 20, *, quick: bool = False) -> dict[str, Any]:
    """Return a player's career: their recent matches and what they add up to.

    A `quick` one is made of what is in hand while Riot's limit holds the rest
    back, and is marked as waiting. With nothing in hand it waits like any other.
    """
    # One read of a player at a time, so that one Riot cut short never takes
    # the place of a whole one that ended while it was on its way.
    with fetching(f"career {puuid}"):
        if quick:
            got = _read_career(auth, puuid, count, PATIENCE)
            if got["matches"] or not got["waiting"]:
                return got
        return _read_career(auth, puuid, count, math.inf)


def _read_career(auth: Any, puuid: str, count: int, patience: float) -> dict[str, Any]:
    newest = _listing(auth, puuid, patience=patience)
    # Asked before the rows are made, since the lists can arrive meanwhile.
    listed = names_known()
    last, held = _CAREERS.get(puuid, (None, ()))
    if last:
        _name_agents(last["matches"])
        last.update(career_summary(last["matches"]))
    first = tuple(career_mids(newest or [], count))
    if last and first and held[: len(first)] == first:
        return last
    pages = [newest]
    if newest and len(newest) >= _PAGE and len(first) < count:
        # Other modes took up the page, so each standard one is asked for.
        pages += [
            _listing(auth, puuid, queue, patience=patience) for queue in sorted(STANDARD_QUEUES)
        ]
    answered = None not in pages
    if newest is None and patience < math.inf:
        pages.append(_rows_list(puuid))
    once = {e.get("MatchID"): e for page in pages for e in page or []}
    entries = sorted(once.values(), key=lambda e: -int(e.get("GameStartTime") or 0))
    mids = career_mids(entries, count)
    if last and mids and answered and held == tuple(mids):
        return last

    # A finished game never changes, so the ones in hand aren't read again,
    # and they stand in for whatever Riot doesn't send this time.
    kept = {m["matchId"]: m for m in last["matches"]} if last else {}
    wanted = mids if answered else list(dict.fromkeys([*mids, *kept]))
    matches, refused = _read_matches(auth, puuid, wanted, kept, patience)
    if not answered:
        matches.sort(key=lambda m: -int(m.get("startMillis") or 0))
        del matches[count:]
    # A list that didn't answer says nothing of the games already known to be missing.
    asked = len(wanted) if answered or not last else max(len(wanted), last["asked"])
    named = _name_mates(auth, matches) and listed
    updates, rated = _rating_updates(auth, puuid)
    _add_ratings(matches, updates)
    out = {
        "source": "local",
        "puuid": puuid,
        "matches": matches,
        "asked": min(asked, count),
        "rating": rating_run(list(updates.values())) if rated or not last else last["rating"],
        **career_summary(matches),
    }
    # Only a complete answer is returned again as it is. Half a career, because
    # Riot throttled three of the fetches, would otherwise stick until the next
    # match, and so would one from before Riot posted the last match's rating.
    settled = rated and _last_is_rated(matches, updates)
    out["partial"] = refused or not (answered and settled and named)
    out["waiting"] = patience < math.inf and (refused or not answered)
    whole = bool(mids) and len(matches) == len(mids) and not out["partial"]
    # The rest is kept for the next read to fill its gaps from, except for rows
    # without gun names and those that a complete one in hand has already.
    news = not held or any(m["matchId"] not in kept for m in matches)
    if whole or (listed and matches and news):
        cache_put(_CAREERS, MANY, puuid, (out, tuple(mids) if whole else ()))
    # No games is the player's history, unless Riot never sent it or sent
    # none of the games in it, which says nothing about them.
    if not matches and (mids or not answered):
        out["unread"] = True
    return out


def _rows_list(puuid: str) -> list[dict[str, Any]]:
    # The games that the player's row on the board was read from.
    mids = LISTED.get(puuid, ([], "", 0.0))[0]
    return [
        {"MatchID": mid, "QueueID": "competitive", "GameStartTime": STARTS.get(mid)} for mid in mids
    ]


def _listing(
    auth: Any, puuid: str, queue: str = "", *, patience: float
) -> list[dict[str, Any]] | None:
    where = f"/match-history/v1/history/{puuid}?startIndex=0&endIndex={_PAGE}"
    try:
        hist = auth.pd_get(
            where + (f"&queue={queue}" if queue else ""), urgent=True, patience=patience
        )
    except requests.RequestException as e:
        _log(f"match history failed for {puuid[:8]}: {type(e).__name__}: {e}")
        return None
    found = hist.get("History") if isinstance(hist, dict) else None
    return found if isinstance(found, list) else None


def _name_agents(matches: list[dict[str, Any]]) -> None:
    # An agent newer than valorant-api's list has only an ID until it's listed.
    for line in (line for row in matches for line in (row, *row["teammates"])):
        if not line.get("agent") and (agent := resolve_agent(line.get("agentId"))):
            line.update(agent=agent["name"], agentColor=agent["color"])


def _read_matches(
    auth: Any,
    puuid: str,
    wanted: list[str],
    kept: dict[str, dict[str, Any]],
    patience: float,
) -> tuple[list[dict[str, Any]], bool]:
    # The rows of the matches in `wanted`, and whether Riot kept one back.
    refused: list[str] = []

    def read(mid: str) -> dict[str, Any] | None:
        if old := kept.get(mid):
            return {**old, "teammates": [dict(mate) for mate in old["teammates"]]}
        try:
            md = played(auth, mid, patience=patience)
            if "players" in md:
                return career_row(md, puuid, mid)
            if not said_no(md):
                refused.append(mid)
        except Exception as e:
            _log(f"career match {mid[:8]} failed: {type(e).__name__}: {e}")
            if isinstance(e, requests.RequestException):
                refused.append(mid)
        return None

    return [row for row in CAREER_POOL.map(read, wanted) if row], bool(refused)


def career_row(md: dict[str, Any], puuid: str, mid: str) -> dict[str, Any] | None:
    """Return one match as a career row for `puuid`, or None if they weren't in it."""
    me = player_in(md, puuid)
    if me is None:
        return None
    shots = shots_by_player(md)
    line = match_line(md, me, shots)
    side, party = me.get("teamId"), me.get("partyId")
    info = md.get("matchInfo") or {}
    rounds = rounds_played(md)
    return {
        **line,
        "matchId": mid or info.get("matchId", ""),
        "startMillis": info.get("gameStartMillis", 0),
        "result": line["result"] or "Draw",
        "team": side,
        "score": line["scores"].get(side, 0),
        "buys": buy_habits(md, puuid),
        # Without the weapon list every gun would pass for an ability.
        "gunKills": kills_by_gun(md, puuid) if valapi.weapons() else [],
        "partySize": max(1, sum(p.get("partyId") == party for p in md["players"]) if party else 1),
        "teammates": [
            _teammate(p, rounds, shots)
            for p in md["players"]
            if p.get("teamId") == side and p.get("subject") != puuid
        ],
    }


def _teammate(p: dict[str, Any], rounds: int, shots: dict[Any, tuple[int, int]]) -> dict[str, Any]:
    identity = p.get("PlayerIdentity") or p.get("playerIdentity") or {}
    return {
        **player_line(p, rounds),
        "puuid": p.get("subject"),
        "level": p.get("accountLevel") or identity.get("AccountLevel"),
        "headshots": shots.get(p.get("subject"), (0, 0))[0],
    }


def _name_mates(auth: Any, matches: list[dict[str, Any]]) -> bool:
    # Whether Riot answered for all of them.
    mates = [mate for row in matches for mate in row["teammates"]]
    puuids = {mate["puuid"] for mate in mates}
    names = reveal_names(auth, list(puuids)) if puuids else {}
    for mate in mates:
        mate["name"] = names.get(mate["puuid"]) or mate.get("name") or fallback_name(mate["puuid"])
    return puuids <= names.keys()


def _rating_updates(auth: Any, puuid: str) -> tuple[dict[str, Any], bool]:
    # What each match did to the rating, and whether Riot answered.
    updates: dict[str, Any] = {}
    rated = False
    try:
        # The matches are read by now, and Riot can hold rank lookups back
        # for minutes.
        cu = auth.pd_get(
            f"/mmr/v1/players/{puuid}/competitiveupdates?startIndex=0&endIndex=20&queue=competitive",
            background=True,
        )
        rated = isinstance(cu, dict) and isinstance(cu.get("Matches"), list)
        for update in (cu or {}).get("Matches", []) or []:
            if update.get("MatchID"):
                updates[update["MatchID"]] = update
    except (requests.RequestException, AttributeError, TypeError) as e:
        _log(f"rating history failed for {puuid[:8]}: {type(e).__name__}: {e}")
        updates = {}
    return updates, rated


def _add_ratings(matches: list[dict[str, Any]], updates: dict[str, Any]) -> None:
    for row in matches:
        update = updates.get(str(row.get("matchId") or ""))
        if not update:
            continue
        tier = update.get("TierAfterUpdate")
        row.update(
            rrDelta=update.get("RankedRatingEarned"),
            tierAfter=tier,
            rrAfter=update.get("RankedRatingAfterUpdate"),
            rankAfter=None if tier is None else rank_from_tier(tier)["name"],
        )


def _last_is_rated(matches: list[dict[str, Any]], updates: dict[str, Any]) -> bool:
    # A match that began two hours ago isn't getting a rating any more.
    ranked = next((m for m in matches if m["mode"] == "Competitive"), None)
    return (
        ranked is None
        or ranked["matchId"] in updates
        or time.time() - (ranked["startMillis"] or 0) / 1000 > 2 * 3600
    )


def _game(mid: str) -> dict[str, Any]:
    me = {"subject": "me", "teamId": "Blue", "characterId": ""}
    score = {"kills": 10, "deaths": 5, "assists": 2, "score": 4000}
    return {
        "matchInfo": {"matchId": mid, "queueID": "competitive", "gameStartMillis": 1},
        "players": [{**me, "stats": score}],
        "teams": [{"teamId": "Blue", "won": True, "roundsWon": 13}],
        "roundResults": [],
    }


def _check_cached() -> None:
    from unittest import mock

    games = ["m1", "m2"]

    def riot(path: str, **_: Any) -> Any:
        if path.startswith("/match-history"):
            return {"History": [{"MatchID": m, "QueueID": "unrated"} for m in games]}
        if path.startswith("/match-details"):
            return _game(path.rsplit("/", 1)[-1])
        return {"Matches": [{"MatchID": m, "MapID": "x"} for m in games]}

    auth = mock.Mock(puuid="me")
    auth.pd_get.side_effect = riot

    def details() -> list[str]:
        asked = [c.args[0] for c in auth.pd_get.call_args_list]
        return [path for path in asked if path.startswith("/match-details")]

    first = player_career(auth, "me", count=2)
    check(len(details()) == 2, details())
    second = player_career(auth, "me", count=2)
    check(len(details()) == 2, f"a repeat refetched the details: {details()}")
    check(second is first, "the career was rebuilt rather than served from the cache")
    auth.pd_get.reset_mock()
    games[:] = ["m0", "m1"]
    player_career(auth, "me", count=2)
    check(details() == ["/match-details/v1/matches/m0"], details())


def _check_diluted() -> None:
    from unittest import mock

    deathmatches = [{"MatchID": f"d{n}", "QueueID": "deathmatch"} for n in range(_PAGE)]

    def riot(path: str, **_: Any) -> dict[str, Any]:
        if "queue=" not in path:
            return {"History": deathmatches}
        ranked = [{"MatchID": "r1", "QueueID": "competitive"}] if "=competitive" in path else []
        return {"History": ranked}

    auth = mock.Mock(puuid="me")
    auth.pd_get.side_effect = riot
    with mock.patch(f"{__name__}.played", return_value={"players": []}) as read:
        player_career(auth, "warmed-up")
    check([c.args[1] for c in read.call_args_list] == ["r1"], read.call_args_list)


class _Ranked:
    # A Riot with one ranked game among deathmatches, and what it was asked.
    puuid = "me"

    def __init__(self) -> None:
        self.names: list[dict[str, str]] = []
        self.rated = ["r0"]
        self.asked: list[str] = []

    def pd_put(self, *_: Any, **__: Any) -> Any:
        return self.names

    def pd_get(self, path: str, **kw: Any) -> Any:
        self.asked.append(path)
        if "competitiveupdates" in path:
            check(kw.get("background"), "a career waited out a hold on rank lookups")
            after = {"TierAfterUpdate": 12, "RankedRatingAfterUpdate": 40}
            return {"Matches": [{"MatchID": m, "MapID": "x", **after} for m in self.rated]}
        warmed_up = [{"MatchID": f"d{n}", "QueueID": "deathmatch"} for n in range(_PAGE - 1)]
        return {"History": [{"MatchID": "r1", "QueueID": "competitive"}, *warmed_up]}


def _detail() -> dict[str, Any]:
    now = int(time.time() * 1000)
    return {
        "matchInfo": {"matchId": "r1", "queueID": "competitive", "gameStartMillis": now},
        "players": [
            {"subject": "me", "teamId": "Red", "stats": None},
            {"subject": "gone", "teamId": "Red", "stats": {"kills": None}},
            {"subject": "foe", "teamId": "Blue"},
        ],
        "teams": None,
        "roundResults": [{"playerStats": [{"subject": "me", "kills": None, "damage": None}]}],
    }


def _whole(puuid: str) -> bool:
    return bool(_CAREERS.get(puuid, ({}, ()))[1])


def _check_whole(riot: _Ranked, detail: dict[str, Any]) -> None:
    from unittest import mock

    _CAREERS.clear()
    first = player_career(riot, "me")
    check(first["matches"][0]["kills"] == 0 and not _whole("me"), "null stats")
    check(first["partial"], "the last match's rating is still to come")
    riot.rated.append("r1")
    check(player_career(riot, "me")["partial"], "a career without its names passed for whole")
    check(not _whole("me"), "a career was kept without its names")
    riot.names = [{"Subject": "gone", "GameName": "", "TagLine": ""}]
    riot.rated.pop()
    player_career(riot, "me")
    check(not _whole("me"), "a career was kept without the last match's rating")
    _CAREERS.clear()
    # Riot may never rate a match that was remade.
    info = detail["matchInfo"]
    info["gameStartMillis"] -= 3 * 3600 * 1000
    check(not player_career(riot, "me")["partial"], "still waiting on a rating hours later")
    info["gameStartMillis"] += 3 * 3600 * 1000
    _CAREERS.clear()
    riot.rated.append("r1")
    with mock.patch(f"{__name__}.names_known", return_value=False):
        player_career(riot, "me")
    check("me" not in _CAREERS, "a career was kept without gun names")
    kept = player_career(riot, "me")
    riot.asked.clear()
    check(player_career(riot, "me") is kept and len(riot.asked) == 1, riot.asked)


def _check_refused(riot: _Ranked) -> None:
    from unittest import mock

    # Riot refuses everything but the first page, which has a new game on it.
    whole = player_career(riot, "me")
    check(not whole["partial"] and whole["rating"], whole)

    def refusing(path: str, **_: Any) -> Any:
        if "startIndex=0" not in path or "queue=" in path:
            return {"status": 429}
        spare = [{"MatchID": f"d{n}", "QueueID": "deathmatch"} for n in range(_PAGE - 1)]
        return {"History": [{"MatchID": "r2", "QueueID": "competitive"}, *spare]}

    with mock.patch.object(riot, "pd_get", side_effect=refusing):
        part = player_career(riot, "me")
        ids = {m["matchId"] for m in part["matches"]}
        check(part["partial"] and ids == {"r1", "r2"}, f"a refused page lost games: {ids}")
        check(part["rating"] == whole["rating"], "refused updates took the rating with them")
        check(player_career(riot, "me")["partial"], "a partial career was kept as a whole one")
    with mock.patch.object(riot, "pd_get", return_value={"status": 429}):
        part = player_career(riot, "me")
        ids = {m["matchId"] for m in part["matches"]}
        check(part["partial"] and ids == {"r1", "r2"}, f"a game read once was lost again: {ids}")
        _CAREERS["me"] = (whole, ("r1",))
        part = player_career(riot, "me")
        check(part["partial"] and part["matches"] == whole["matches"], part)
        check(_whole("me"), "an answer with nothing new took a whole career's place")


def _check_named_late(riot: _Ranked, detail: dict[str, Any]) -> None:
    from unittest import mock

    # valorant-api lists the agent only after the career was kept.
    new = {"name": "Newcomer", "color": "#123456"}
    with mock.patch(f"{__name__}.resolve_agent", return_value=new):
        row = player_career(riot, "me")["matches"][0]
    check((row["agent"], row["teammates"][0]["agent"]) == ("Newcomer",) * 2, row)
    # The lists arrive while the rows are being made.
    _CAREERS.clear()
    with mock.patch(f"{__name__}.names_known", side_effect=[False, True, True]):
        check(player_career(riot, "me")["partial"] and not _CAREERS, "kept without names")
    gun = {"damageType": "Weapon", "damageItem": "vandal"}
    shot = {"subject": "me", "kills": [{"victim": "foe", "finishingDamage": gun}]}
    fought = {**detail, "roundResults": [{"playerStats": [shot]}]}
    for listed, kinds in (({}, 0), ({"vandal": "Vandal"}, 1)):
        with mock.patch.object(valapi, "weapons", return_value=listed):
            made = present(career_row(fought, "me", "r1"))
        check(len(made["gunKills"]) == kinds, (listed, made["gunKills"]))


def _check_gaps_filled() -> None:
    from unittest import mock

    # The first read is partial, since Riot hasn't rated its last match. The
    # next has a new game, and Riot refuses an old one and every rating.
    games, refused = ["g1", "g2"], set[str]()

    def riot(path: str, **_: Any) -> Any:
        if path.startswith("/match-history"):
            return {"History": [{"MatchID": m, "QueueID": "competitive"} for m in games]}
        if refused:
            return {"status": 429}
        after = {"TierAfterUpdate": 12, "RankedRatingAfterUpdate": 40}
        return {"Matches": [{"MatchID": "g2", "MapID": "x", **after}]}

    def finished(_auth: Any, mid: str, **_: Any) -> Any:
        if mid in refused:
            return {"status": 429}
        game = _game(mid)
        game["matchInfo"]["gameStartMillis"] = int(time.time() * 1000)
        return game

    auth = mock.Mock(puuid="me")
    auth.pd_get.side_effect = riot
    _CAREERS.clear()
    with mock.patch(f"{__name__}.played", side_effect=finished):
        first = player_career(auth, "me")
        check(first["partial"] and first["rating"], first)
        games.insert(0, "g0")
        refused.add("g1")
        then = player_career(auth, "me")
    ids = [m["matchId"] for m in then["matches"]]
    check(ids == ["g0", "g1", "g2"], f"a refused game left a gap: {ids}")
    check(then["rating"] == first["rating"], "refused ratings took the last ones away")
    check(then["partial"], "a career Riot kept some of back passed for whole")


def _check_missing_told() -> None:
    from unittest import mock

    # Riot lists 20 games and refuses 7, and then doesn't answer for the list.
    listed = [{"MatchID": f"g{n}", "QueueID": "competitive"} for n in range(20)]
    down: list[bool] = []

    def riot(path: str, **_: Any) -> Any:
        if down or not path.startswith("/match-history"):
            return {"status": 429}
        return {"History": listed}

    def some(_auth: Any, mid: str, **_: Any) -> Any:
        return _game(mid) if int(mid[1:]) < 13 else {"status": 429}

    auth = mock.Mock(puuid="me")
    auth.pd_get.side_effect = riot
    _CAREERS.clear()
    with mock.patch(f"{__name__}.played", side_effect=some):
        for _ in range(3):
            got = player_career(auth, "me")
            check((len(got["matches"]), got["asked"]) == (13, 20), got)
            down.append(True)


def _check_overlapping() -> None:
    from concurrent.futures import ThreadPoolExecutor
    from unittest import mock

    # Riot takes its time over the first read, and refuses the rating of any
    # read that began after it.
    started, go_on = threading.Event(), threading.Event()
    ratings: list[int] = []

    def riot(path: str, **_: Any) -> Any:
        if path.startswith("/match-history"):
            return {"History": [{"MatchID": "o1", "QueueID": "competitive"}]}
        ratings.append(1)
        if len(ratings) > 1:
            go_on.set()
            return {"status": 429}
        started.set()
        go_on.wait(0.3)
        return {"Matches": [{"MatchID": "o1", "MapID": "x", "TierAfterUpdate": 12}]}

    auth = mock.Mock(puuid="me")
    auth.pd_get.side_effect = riot
    _CAREERS.clear()
    with (
        mock.patch(f"{__name__}.played", side_effect=lambda _, mid, **__: _game(mid)),
        ThreadPoolExecutor(2) as pool,
    ):
        first = pool.submit(player_career, auth, "me")
        check(started.wait(10), "the first read never began")
        second = pool.submit(player_career, auth, "me")
        first.result(10)
        check(not second.result(10)["partial"], "two reads of one player overlapped")
    check(_whole("me"), "a read cut short took a whole career's place")


def _check_clicked() -> None:
    from unittest import mock

    from lookups import DETAIL_POOL, FILL_POOL

    # A career doesn't queue behind the fills that wait on Riot.
    gate = threading.Event()
    stuck = [FILL_POOL.submit(gate.wait, 10) for _ in range(8)]
    stuck += [DETAIL_POOL.submit(gate.wait, 10) for _ in range(6)]
    auth = mock.Mock(puuid="me")
    auth.pd_get.return_value = {"History": [{"MatchID": "c1", "QueueID": "competitive"}]}
    started = time.monotonic()
    with mock.patch(f"{__name__}.played", return_value={"httpStatus": 404}):
        player_career(auth, "clicked")
    check(time.monotonic() - started < 5, "a career queued behind the fills")
    gate.set()
    for wait in stuck:
        wait.result(10)


def _check_quick() -> None:
    from unittest import mock

    # The board's rows spent the minute, and two of the three games are in hand.
    free: list[bool] = []

    def riot(path: str, *, patience: float = math.inf, **_: Any) -> Any:
        if patience < math.inf and not free:
            return {"status": 429}
        if path.startswith("/match-history"):
            return {"History": [{"MatchID": f"q{n}", "QueueID": "unrated"} for n in range(3)]}
        if path.startswith("/match-details"):
            return _game(path.rsplit("/", 1)[-1])
        return {"Matches": []}

    auth = mock.Mock(puuid="me")
    auth.pd_get.side_effect = riot
    _CAREERS.clear()
    LISTED["me"] = (["q0", "q1", "q2"], "", time.time())
    for mid in ("q0", "q1"):
        DETAILS.put(mid, _game(mid))
    first = player_career(auth, "me", quick=True)
    ids = {m["matchId"] for m in first["matches"]}
    check(ids == {"q0", "q1"} and first["waiting"] and first["asked"] == 3, first)
    with fetching("q2"):
        check(player_career(auth, "me", quick=True)["waiting"], "waited for another's read")
    then = player_career(auth, "me")
    check(len(then["matches"]) == 3 and not then["waiting"], then)
    _CAREERS.clear()
    LISTED.clear()
    alone = player_career(auth, "me", quick=True)
    check(len(alone["matches"]) == 3 and not alone["waiting"], "nothing in hand, and gave up")
    free.append(True)
    check(not player_career(auth, "me", quick=True)["waiting"], "waiting with room to ask")


def _self_check() -> None:
    from unittest import mock

    with (
        mock.patch(f"{__name__}.names_known", return_value=True),
        mock.patch("match_details.names_known", return_value=True),
        mock.patch.object(valapi, "get", return_value=None),
    ):
        _check_cached()
        _check_diluted()
        riot, detail = _Ranked(), _detail()
        with mock.patch(f"{__name__}.played", return_value=detail):
            _check_whole(riot, detail)
            _check_refused(riot)
            _check_named_late(riot, detail)
        for status, partial in ((503, True), (404, False)):
            _CAREERS.clear()
            with mock.patch(f"{__name__}.played", return_value={"httpStatus": status}):
                short = player_career(riot, "me")
                check(short["partial"] == partial and short["asked"] == 1, (status, short))
        _check_gaps_filled()
        _check_missing_told()
        _check_overlapping()
        _check_clicked()
        _check_quick()
    print("career_reader self-check OK (kept, diluted, refused, and named late)")


if __name__ == "__main__":
    _self_check()
