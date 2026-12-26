# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The board in the menus, with the rank and stats of everybody in your party."""

from __future__ import annotations

import time
from typing import TYPE_CHECKING, Any

import board_cache
import refresh
from acts import act_episode, prev_season_id, season_id
from board import assemble_player, finalize, rank_figures
from common.check import check, until
from identity import level_from_history, resolve_identity, reveal_names
from kept_matches import YOURS
from lookups import FILL_POOL, PATIENCE, PLAYER_POOL, deeper_at, due
from player_stats import Stats, kd_hs, read_first, reading
from ranks import rank_info
from read_depth import DEPTH, next_rung

if TYPE_CHECKING:
    from your_client import YourClient

# The last good answer for each account seen in the lobby. A lookup that fails
# because of a dropped connection or Riot throttling says nothing about the
# player, so the row keeps what it had and does not go blank for a rebuild.
_KEPT: dict[str, dict[str, Any]] = {}
_READING: set[str] = set()


def read_all_again() -> None:
    """Have everybody read again, since the days being read changed."""
    for kept in list(_KEPT.values()):
        kept["deep"] = 0
        kept.pop("deep_wait", None)


def build(you: YourClient, presences: list[Any], map_name: str | None = None) -> dict[str, Any]:
    """Return the lobby board, with a row for everybody in your party."""
    members = you.party_members(presences)
    puuids = [m["puuid"] for m in members]

    key = (map_name, *sorted(puuids))
    now, turn = time.time(), board_cache.LOBBY["turn"]
    last = board_cache.lobby(key, now)
    if last is not None:
        return last

    YOURS.update(puuids)
    names = _names(you.auth, puuids)
    acts = (season_id(you.auth), prev_season_id(you.auth))
    party = {"id": "lobby", "number": 1, "size": len(members)} if len(members) > 1 else None
    read = PLAYER_POOL.map(lambda m: _read_member(you.auth, m, acts), members)
    players = [
        _row(you, puuid, names, figures=figures, party=party)
        for puuid, figures in zip(puuids, list(read), strict=True)
    ]
    board = finalize(
        players,
        state="MENUS",
        source="local",
        self_team="Blue",
        map_name=map_name,
        queue="Lobby",
        match_id="lobby",
    )
    board["riotRequests"] = you.auth.req_count
    board["reading"] = reading([(p, _KEPT.get(p, {}).get("deep")) for p in puuids])
    if turn == board_cache.LOBBY["turn"]:
        board_cache.LOBBY.update(key=key, at=now, board=board)
    return board


def _names(auth: Any, puuids: list[str]) -> dict[str, Any]:
    names = reveal_names(auth, puuids)
    for puuid in puuids:
        kept = _KEPT.setdefault(puuid, {})
        if names.get(puuid):
            kept["name"] = names[puuid]
        elif kept.get("name"):
            names[puuid] = kept["name"]
    return names


def _read_member(
    auth: Any, m: dict[str, Any], acts: tuple[str | None, str | None]
) -> tuple[tuple[Any, ...], dict[str, Any], int]:
    puuid, season = m["puuid"], acts[0]
    kept = _KEPT.setdefault(puuid, {})
    _read_stats(auth, puuid, kept)
    # Taken now, so the row shows one read even if another lands meanwhile.
    stats = kept.get("stats", (None, None, None))

    # After the match list, which says whether a kept rank is current.
    # A peak comes only from Riot's own answer.
    rank = rank_info(auth, puuid, *acts)
    if rank["peak"] is not None and season:
        kept["rank"], kept["season"] = rank, season
    elif season in (None, kept.get("season")):
        rank = kept.get("rank", rank)

    level = m.get("level", 0) or 0
    if level <= 0:
        level = level_from_history(auth, puuid)
    if level > 0:
        kept["level"] = level
    else:
        level = kept.get("level", 0)
    return stats, rank, level


def _read_stats(auth: Any, puuid: str, kept: dict[str, Any]) -> None:
    have = kept.get("deep", 0)
    if have and kept.pop("late", False):
        # Its first read ended after the last board, and shows before
        # the next step is waited for.
        return
    if have:
        count = next_rung(have) if due(kept.get("deep_wait", 0.0)) else have
        _keep(kept, count, kd_hs(auth, puuid, count=count, background=True))
    elif puuid not in _READING and due(kept.get("deep_wait", 0.0)):
        # The first read waits for Riot's limit, which can take a
        # minute, and the row shows without it until then.
        _READING.add(puuid)
        try:
            FILL_POOL.submit(_first_read, auth, puuid, kept).result(PATIENCE)
        except TimeoutError:
            kept["late"] = True


def _first_read(auth: Any, puuid: str, kept: dict[str, Any]) -> None:
    before, days = kept.get("stats"), DEPTH["days"]
    try:
        _keep(kept, *read_first(auth, puuid, 5))
    finally:
        _READING.discard(puuid)
    changed = days != DEPTH["days"]
    if changed:
        # Turned away over the setting and not by Riot, so nothing to wait for.
        kept.pop("deep_wait", None)
    if changed or kept.get("stats") != before:
        board_cache.drop_lobby()
        refresh.soon()


def _keep(kept: dict[str, Any], count: int, got: Stats) -> None:
    kd, hs, status, intel = got
    before = (kept.get("stats") or (None, None, None))[2] or {}
    now = intel or {}

    def asked(of: dict[str, Any]) -> int:
        return int((of.get("habits") or {}).get("asked") or 0)

    # Asked the same way as before, one with gaps says something new only with
    # a game that wasn't read.
    same = asked(now) == asked(before) and all(
        now.get(k) == before.get(k) for k in ("days", "named")
    )
    stale = same and set(now.get("read") or []) <= set(before.get("read") or [])
    whole = status in ("ok", "empty")
    # A partial one was asked for 0, and makes way for another.
    if whole or (kd is not None and (status == "gaps" or not asked(before))):
        if whole or not before or not stale:
            kept["stats"] = (kd, hs, intel)
        if status != "partial":
            kept["deep"] = count
    else:
        kept["deep_wait"] = deeper_at()


def _row(
    you: YourClient,
    puuid: str,
    names: dict[str, Any],
    *,
    figures: tuple[tuple[Any, ...], dict[str, Any], int],
    party: dict[str, Any] | None,
) -> dict[str, Any]:
    (kd, hs, intel), rank, level = figures
    name, level, level_hidden = resolve_identity(puuid, names, {"AccountLevel": level})
    player = assemble_player(
        puuid=puuid,
        name=name,
        name_hidden=False,
        team="Blue",
        is_self=puuid == you.puuid,
        agent_id="",
        **rank_figures(rank),
        prev_tier=rank.get("prev", 0),
        kd=kd,
        hs=hs,
        intel=intel,
        level=level,
        level_hidden=level_hidden,
        party=party,
        peak_act=act_episode(you.auth, rank.get("peak_season")),
    )
    # A K/D can be missing because there are no games to read, or because
    # Riot didn't answer, and only the first is news.
    kept = _KEPT[puuid]
    read = kept.get("stats")
    player["noGames"] = read is not None and read[0] is None
    if player["noGames"] and kept.get("deep"):
        player["readsReady"] = True
    return player


def _start_over() -> None:
    _KEPT.clear()
    board_cache.LOBBY.update(key=None, at=0.0, board=None)


def _check_keeps_answers() -> None:
    from unittest import mock

    rank = {
        "tier": 12,
        "rr": 40,
        "lb": 0,
        "peak": 15,
        "wr": 50,
        "games": 20,
        "prev": 0,
        "peak_season": "s1",
        "ok": True,
    }
    intel = {"form": ["W", "L"], "habits": {"matches": 2, "rounds": 40}}
    seen = []
    with (
        mock.patch(f"{__name__}.season_id", return_value="s1"),
        mock.patch(
            f"{__name__}.rank_info",
            side_effect=[rank, {**rank, "tier": None, "peak": None, "ok": False}, rank],
        ),
        mock.patch(f"{__name__}.read_first", return_value=(5, (1.4, 22, "ok", intel))),
        mock.patch(
            f"{__name__}.kd_hs",
            side_effect=[
                (None, None, "error", None),
                (0.9, 10, "partial", {"form": ["W"], "habits": {"matches": 1}}),
            ],
        ),
        mock.patch(f"{__name__}.reveal_names", side_effect=[{"me": "Me#1"}, {}, {"me": "Me#1"}]),
    ):
        for _ in range(3):
            board_cache.LOBBY.update(board=None, key=None, at=0.0)
            me = _board(level=40)["players"][0]
            seen.append((me["rankTier"], me["kd"], me["name"], me["form"]))
    check(seen == [(12, 1.4, "Me#1", ["W", "L"])] * 3, seen)


def _board(level: int = 9) -> dict[str, Any]:
    from unittest import mock

    you = mock.Mock(puuid="me", auth=mock.Mock(puuid="me", req_count=0))
    you.party_members.return_value = [{"puuid": "me", "level": level}]
    you.auth.pd_get.return_value = {}
    return build(you, [])


def _check_first_read() -> None:
    import threading
    from unittest import mock

    # The first read of a row waits for Riot's limit, and the board doesn't.
    gate = threading.Event()

    def held_up(*_: Any, **__: Any) -> Stats:
        gate.wait(10)
        return 1.3, None, "ok", {"form": ["W"]}

    def first(auth: Any, puuid: str, least: int) -> tuple[int, Stats]:
        return least, read(auth, puuid, count=least)

    with (
        mock.patch(f"{__name__}.PATIENCE", 0.05),
        mock.patch(f"{__name__}.kd_hs", side_effect=held_up) as read,
        mock.patch(f"{__name__}.read_first", side_effect=first),
    ):
        started = time.monotonic()
        check(_board()["players"][0]["kd"] is None)
        check(time.monotonic() - started < 5, "a first read held the board up")
        gate.set()
        until(lambda: not _READING)
        check(_board()["players"][0]["kd"] == 1.3, "the read never reached the board")
        check(read.call_count == 1, "what had come in waited for the next step")
        board_cache.drop_lobby()
        _board()
        check(read.call_count == 2, "the next step was never read")

        # Within changes during a first read, which has nothing to wait for.
        _start_over()

        def overtaken(*_: Any, **__: Any) -> Stats:
            DEPTH["days"] = 7
            return None, None, "throttled", None

        read.side_effect = overtaken
        _board()
        check("deep_wait" not in _KEPT["me"], _KEPT)
        DEPTH["days"] = 30
        _start_over()
        read.side_effect = lambda *_, **__: (None, None, "empty", None)
        nobody = _board()["players"][0]
        check(nobody["noGames"] and nobody["readsReady"], nobody)
        read.side_effect = held_up
        # The setting changes while a board is being built.
        board_cache.drop_lobby()

        def changed(*_: Any) -> dict[str, str]:
            board_cache.drop_lobby()
            return {}

        with mock.patch(f"{__name__}.reveal_names", side_effect=changed):
            _board()
        check(board_cache.LOBBY["board"] is None, "a board from before the change was kept")


def _check_news() -> None:
    # The lobby takes an answer with gaps when it has a game it hadn't read.
    kept: dict[str, Any] = {}
    for status, mids, shown in (
        ("ok", ["b", "c"], 1),
        ("gaps", ["c"], 1),
        ("gaps", ["a", "c"], 3),
        ("throttled", [], 3),
    ):
        kd = {"b": 1, "c": 2, "a": 3}[mids[0]] if mids else None
        _keep(kept, 20, (kd, None, status, {"read": mids}))
        check(kept["stats"][0] == shown, (status, mids, kept))
    # Asked for fewer games, or with the gun names, the same games are news.
    kept = {}
    for number, (status, asked, named, mids, shown) in enumerate(
        (
            ("partial", 0, False, ["a"], 0),
            ("partial", 0, False, ["a", "b"], 1),
            ("partial", 0, False, ["a"], 1),
            ("ok", 20, False, ["a", "b", "c"], 3),
            ("partial", 0, False, ["a", "d"], 3),
            ("gaps", 10, False, ["a", "b"], 5),
            ("gaps", 10, True, ["a", "b"], 6),
            ("gaps", 10, True, ["a", "b"], 6),
        )
    ):
        intel = {"read": mids, "named": named, "habits": {"asked": asked}}
        _keep(kept, asked, (float(number), None, status, intel))
        check(kept["stats"][0] == shown, (number, kept))


def _self_check() -> None:
    from unittest import mock

    from riot_budget import BUDGET

    # Read already, since the real file is the app's.
    BUDGET.loaded = True
    with (
        mock.patch(f"{__name__}.season_id", return_value=None),
        mock.patch(f"{__name__}.prev_season_id", return_value=None),
        mock.patch(f"{__name__}.act_episode", return_value=None),
    ):
        _check_keeps_answers()
        _start_over()
        _check_first_read()
    _check_news()
    print("lobby self-check OK (answers kept, first reads waited for, and what is news)")


if __name__ == "__main__":
    _self_check()
