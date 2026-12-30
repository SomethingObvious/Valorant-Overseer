# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The backend: the bridge the window reads."""

from __future__ import annotations

import os
import sqlite3
import sys
import threading
import time
from pathlib import Path
from typing import TYPE_CHECKING, Any

from common import load_env

if TYPE_CHECKING:
    from collections.abc import Callable

if __name__ == "__main__":
    load_env(Path(__file__).parent / ".env")

import contextlib
import logging

import agents
import art
import brief
import cards
import career_reader
import clip_queue
import clips
import drawings
import encounter_log
import history
import lineup_archive
import lineup_codes
import lineup_store
import live_match
import newest
import overseerlog
import party_detector
import past_games
import presence
import refresh
import requests
import sample_match
import session_tracker
import storefront
import tags
from agents import AGENTS
from common import data_path, env_number, read_json, write_atomic
from common.check import check
from riot_chat import chat_presences, party_snapshot
from riot_client import LocalAuth, RiotClient
from riot_local import ClientNotReadyError
from riot_log import GameNotStartedError
from riot_web import trust_windows_roots
from your_client import YourClient, game_running

import lineups

LOG = overseerlog.get_logger("backend")

client = RiotClient()


def _live_enabled() -> bool:
    return client.source_pref != "demo" and LocalAuth.available()


def _attach_encounters(board: dict[str, Any]) -> dict[str, Any]:
    owner = board.get("selfPuuid") if board.get("source") == "local" else None
    for p in board.get("players") or []:
        if not isinstance(p, dict):
            continue
        p["encounter"] = (
            encounter_log.encounter_for(owner, p.get("puuid"), skip=board.get("matchId"))
            if owner
            else None
        )
    return board


def _attach_stacks(board: dict[str, Any]) -> dict[str, Any]:
    told = set(board.pop("partyTold", None) or ())
    # Riot only reveals a party for accounts whose presence is visible, which
    # means friends and yourself. For everyone else this guess is the only
    # signal there is, so it carries the numbers it was drawn from and can be
    # judged by them. In a custom match the whole lobby is one party.
    if board.get("source") != "local" or board.get("custom"):
        return board
    players = [p for p in board.get("players") or [] if isinstance(p, dict)]
    unknown = {**board, "players": [p for p in players if p.get("puuid") not in told]}
    rosters = encounter_log.rosters_for(board.get("selfPuuid"))
    guesses = party_detector.likely_stacks(unknown, rosters)
    for p in players:
        p["stackGuess"] = guesses.get(p.get("puuid") or "")
    return board


def _waiting_for(e: Exception) -> str | None:
    if not LocalAuth.available() or isinstance(e, ClientNotReadyError):
        _GAME_WAIT.clear()
        return "riot"
    if isinstance(e, GameNotStartedError):
        if not game_running():
            _GAME_WAIT.clear()
            return "game"
        now = time.monotonic()
        began = _GAME_WAIT.setdefault("since", now)
        # VALORANT names its region within a minute of starting, so a log
        # that still hasn't after two is something waiting won't fix.
        return "game" if now - began < _GAME_PATIENCE else None
    return None


def _fault(e: BaseException) -> str:
    at = e.__traceback__
    while at is not None and at.tb_next is not None:
        at = at.tb_next
    where = f"{at.tb_frame.f_code.co_filename}:{at.tb_lineno}" if at is not None else ""
    return f"{type(e).__name__} {where}"


_STEPS_FAILING: dict[str, str] = {}
# How long a file that is locked or won't save is left alone, and until when,
# by step. A log that takes nothing new can often still be read.
_LEAVE_BE = 60.0
_MET_HELD: dict[str, float] = {}


def _step(what: str, do: Callable[..., object], *given: Any) -> None:
    # Each on its own, so a full drive that stops one doesn't take what the
    # others add, and logged once, since the next board fails the same way.
    try:
        do(*given)
        _STEPS_FAILING.pop(what, None)
    except Exception as e:
        if getattr(e, "sqlite_errorcode", None) == sqlite3.SQLITE_BUSY:
            _MET_HELD[what] = time.monotonic() + _LEAVE_BE
        if _STEPS_FAILING.get(what) != _fault(e):
            _STEPS_FAILING[what] = _fault(e)
            LOG.exception("%s failed", what)


def _add_met(board: dict[str, Any]) -> None:
    # Each of these waits five seconds for a database that is locked.
    for what, do in (
        ("logging who is here", encounter_log.record_board),
        ("adding who you have met", _attach_encounters),
        ("guessing the parties", _attach_stacks),
    ):
        if time.monotonic() >= _MET_HELD.get(what, 0.0):
            _step(what, do, board)
    board.pop("partyTold", None)


def _client_notice() -> dict[str, Any]:
    if not LocalAuth.available():
        return {
            "level": "info",
            "action": "open_game",
            "message": "Open VALORANT to see live ranks, parties and stats.",
        }
    return {
        "level": "warn",
        "action": "restart_game",
        "message": "Overseer keeps trying by itself. If you're past the login screen and this "
        "lasts, close VALORANT and open it again.",
    }


_LAST_GOOD: dict[str, Any] = {"board": None, "at": 0.0, "notReady": False, "failing": ""}
_HISTORY = {"failing": ""}
_GAME_WAIT: dict[str, float] = {}
_GAME_PATIENCE = 120.0
_HOLD_SECS = 12
# A match that nothing was heard of for this long is over.
_MATCH_HOLD_SECS = 3600
_INGAME_POLL = env_number("WS_STATE_POLL_INGAME", 15.0, low=0.5, high=60.0)

_BUILD_LOCK = threading.Lock()
_BUILD_FRESH = 3.5
_ASKED_AGAIN = threading.Event()


_YOU = data_path("you.json")
_YOU_KEPT: dict[str, Any] = {}
# Whether the last save of it failed, and when that was.
_YOU_SAVE = {"owed": False, "at": 0.0}


def _keep_you(board: dict[str, Any]) -> None:
    me = next(
        (
            p
            for p in board.get("players") or []
            if isinstance(p, dict) and p.get("puuid") and p.get("puuid") == board.get("selfPuuid")
        ),
        None,
    )
    if me is None:
        return
    # Your row in the menus is built from party presence, which carries no
    # card, and Appear Offline hides even that. Keep the card from the last
    # row that had one, on the board too.
    kept = saved_you() or {}
    before = kept.get("player") or {}
    if before.get("puuid") != me["puuid"]:
        before = {}
    # A match names your title itself, so none there means you took it off.
    art = ("playerCard", "cardArt")
    for key in (*art, "title") if board.get("state") == "MENUS" else art:
        if not me.get(key) and before.get(key):
            me[key] = before[key]
    # A row whose lookups failed doesn't replace one whose lookups worked. 0 RR
    # is a figure, and having no games to read is an answer too.
    lost = [key for key in ("kd", "rank", "rr") if me.get(key) in (None, "")]
    if me.get("noGames") and "kd" in lost:
        lost.remove("kd")
    if any(before.get(key) not in (None, "") for key in lost):
        now = {**before, **{key: me[key] for key in art if me.get(key)}}
        at = kept.get("at")
    else:
        now, at = me, time.time()
    if now != before:
        _YOU_KEPT.update(player=now, at=at)
    elif not _YOU_SAVE["owed"] or time.monotonic() - _YOU_SAVE["at"] < _LEAVE_BE:
        return
    _YOU_SAVE["at"] = time.monotonic()
    _YOU_SAVE["owed"] = not write_atomic(
        _YOU, dict(_YOU_KEPT), prefix=".you-", durable=False, wait=not _YOU_SAVE["owed"]
    )


def saved_you() -> dict[str, Any] | None:
    """Return your last kept row and when it was kept, or None before there was one."""
    if not _YOU_KEPT:
        saved = read_json(_YOU, {})
        if isinstance(saved, dict) and isinstance(saved.get("player"), dict):
            _YOU_KEPT.update(player=saved["player"], at=saved.get("at"))
    return dict(_YOU_KEPT) or None


def _shown_you(account: str | None = None) -> dict[str, Any] | None:
    # saved_you() raises when another program holds the file, so that a new
    # row isn't kept over the one in it. A board only goes without.
    try:
        kept = saved_you()
    except OSError as e:
        LOG.warning("your kept row couldn't be opened: %r", e)
        return None
    theirs = kept and account and kept["player"].get("puuid") != account
    return None if theirs else kept


def _in_match() -> bool:
    return (_LAST_GOOD["board"] or {}).get("state") == "INGAME"


def board_pace(base: float) -> float:
    """How long to wait before the next board: slower while a match is on."""
    return max(base, _INGAME_POLL) if _in_match() else base


def build_live(seed: int = 7, want_state: str | None = None) -> dict[str, Any]:
    """Return the board: the live one when the client is up, else the demo for `seed`."""
    notice = None
    if _live_enabled():
        with _BUILD_LOCK:
            stale = refresh.take_stale()
            if _ASKED_AGAIN.is_set():
                _ASKED_AGAIN.clear()
                if (_LAST_GOOD["board"] or {}).get("state") not in ("PREGAME", "INGAME"):
                    live_match.forget_lists()
            age = time.time() - _LAST_GOOD["at"]
            # Read once, as another thread clears it when the client closes.
            last: dict[str, Any] | None = _LAST_GOOD["board"]
            if last and not stale and 0 <= age < _BUILD_FRESH:
                return last
            try:
                you = YourClient(LocalAuth())
                built = live_match.build_scoreboard(you)
                board = {
                    **built,
                    "players": [
                        dict(p) if isinstance(p, dict) else p for p in built.get("players") or []
                    ],
                }
                board.setdefault("sourceDetail", "Local VALORANT client")
                board["selfPuuid"] = you.puuid

                _step("following your session", session_tracker.observe, board, you)
                _step("adding your session", session_tracker.attach, board)
                _add_met(board)
                tags.attach(board)
                brief.attach(board)
                cards.attach(board)
                _step("keeping your own row", _keep_you, board)
                board["you"] = _shown_you(you.puuid)
                _LAST_GOOD["board"], _LAST_GOOD["at"] = board, time.time()
                _LAST_GOOD["notReady"] = False
                _LAST_GOOD["failing"] = ""
                _GAME_WAIT.clear()
            except Exception as e:
                waiting = _waiting_for(e)
                if waiting:
                    if not _LAST_GOOD["notReady"]:
                        LOG.info("live scoreboard: %s, waiting for %s", e, waiting)
                        _LAST_GOOD["notReady"] = True
                elif _LAST_GOOD["failing"] != _fault(e):
                    # This logs once for each fault. A board is built every
                    # few seconds, and one that fails all evening the same way
                    # would fill every log file with the same trace.
                    _LAST_GOOD["failing"] = _fault(e)
                    LOG.exception("live scoreboard failed")

                # Once a match is on, keep its board through a dropped or slow
                # connection until a good build shows the match is over. The
                # round only ends in the game, so bad Wi-Fi is no reason to
                # clear the board you are reading.
                last = _LAST_GOOD["board"]
                account = _current_puuid()
                if last and account not in (None, last.get("selfPuuid")):
                    last = _LAST_GOOD["board"] = None
                age = time.time() - _LAST_GOOD["at"]
                if last and 0 <= age < _HOLD_SECS:
                    return last
                held = (
                    last
                    and last.get("state") in ("PREGAME", "INGAME")
                    and age < _MATCH_HOLD_SECS
                    and LocalAuth.available()
                    # A client that nobody is signed in to fails the same way
                    # as one that doesn't answer.
                    and game_running()
                )
                if held and last:
                    return {**last, "heldSince": _LAST_GOOD["at"], "reading": None}
                notice = _client_notice()
                if client.source_pref != "demo":
                    return {
                        "state": "OFFLINE",
                        "stateLabel": "Offline",
                        "source": "local",
                        "error": str(e),
                        "waiting": waiting,
                        "players": [],
                        "teams": {},
                        "notice": notice,
                        "you": _shown_you(account),
                        "selfPuuid": account,
                    }
            else:
                return board
    elif client.source_pref != "demo" and not LocalAuth.available():
        notice = _client_notice()
        # Whatever was on is over once the client has closed.
        _LAST_GOOD["board"] = None

    if client.source_pref == "demo":
        state = (want_state or os.getenv("DEMO_STATE") or "").lower()
        if state == "menus":
            board = sample_match.generate_lobby(seed)
        elif state == "pregame":
            board = sample_match.generate_pregame(seed)
        else:
            board = sample_match.generate(seed)
        board = cards.attach(brief.attach(tags.attach(_attach_encounters(board))))
        if notice:
            board["notice"] = notice
        return board

    # There is no client, and nobody asked for the demo. An invented Diamond 3
    # looks just like a real one, so the board stays empty and says what it is
    # waiting for. DATA_SOURCE=demo is the only way to see sample players.
    return {
        "state": "OFFLINE",
        "stateLabel": "Waiting for VALORANT",
        "source": "idle",
        "waiting": "riot",
        "players": [],
        "teams": {},
        "you": _shown_you(),
        "notice": notice
        or {
            "level": "info",
            "action": "open_game",
            "message": "Open VALORANT and join a lobby, Agent Select or a match.",
        },
    }


def _current_puuid() -> str | None:
    if not _live_enabled():
        return None
    # Asked of the Riot Client alone. VALORANT's log can be missing, or be
    # from a game that somebody else played, and may not say whose it was.
    try:
        auth = LocalAuth(region=False)
        auth.headers()
    except (ClientNotReadyError, requests.Timeout):
        return None
    except Exception as e:
        LOG.warning("the signed-in account couldn't be read: %r", e)
        return None
    return auth.puuid


def _lineup_request(req_type: str, params: dict[str, Any]) -> dict[str, Any]:
    try:
        if req_type == "lineups":
            return {**lineup_store.overview(), "main": history.main_agent()}
        if req_type == "lineup_save":
            return lineup_store.save(
                params.get("lineup"), params.get("clip"), small=bool(params.get("small"))
            )
        if req_type == "lineup_delete":
            return lineup_store.delete(params.get("map"), params.get("id"))
        if req_type == "lineup_confirm":
            return lineup_store.confirm(params.get("map"), params.get("id"))
        if req_type == "lineup_probe":
            source = str(params.get("source") or "").strip()
            return {"source": source, "length": clips.length(source)}
        if req_type == "lineup_watch":
            return clips.watch(params.get("source"))
        if req_type == "lineup_drawing":
            return drawings.save(params.get("map"), params.get("shapes"))
        if req_type == "lineup_export":
            return lineup_codes.export_code(params.get("map"), params.get("ids"))
        if req_type == "lineup_import":
            return lineup_codes.import_code(params.get("code"), small=bool(params.get("small")))
        if req_type == "lineup_export_zip":
            return lineup_archive.export_zip(params.get("path"))
        if req_type == "lineup_find_import":
            return lineup_archive.find_imports()
        if req_type == "lineup_import_zip":
            return lineup_archive.import_zip(params.get("path"), small=bool(params.get("small")))
    except lineups.LineupError as e:
        return {"error": str(e)}
    return {"error": f"The backend has no '{req_type}' request."}


_IN_ONE = "Finish this match first."


def _busy() -> str | None:
    """Return what closing VALORANT now would interrupt, or None in the menus."""
    if not game_running():
        return None
    # Asked of the client itself, since the last board can be old, or say
    # menus only because Riot didn't answer.
    try:
        you = YourClient(LocalAuth())
        presences = chat_presences(you.auth)
        if you.game_state(presences) in ("PREGAME", "INGAME"):
            return _IN_ONE
        if you.valorant_open(presences):
            # Presence calls a queue the menus, right up to agent select.
            party = party_snapshot(you.auth)
            state = str(party.get("state") or "")
            if "MATCHMAKING" in state or "STARTING" in state:
                return "Leave the queue first."
            # Presence can also be late to say that a queue began.
            if state and not party.get("throttled"):
                return None
    except Exception as e:
        LOG.warning("could not tell whether a match is on: %r", e)
    if (_LAST_GOOD["board"] or {}).get("state") in ("PREGAME", "INGAME"):
        return _IN_ONE
    return (
        "Riot's chat or party isn't answering, so Overseer can't tell whether you're in a queue "
        "or a match. Close VALORANT first."
    )


def _offline_set(*, on: bool, restart: bool) -> dict[str, Any]:
    import offline_launch

    state = offline_launch.status()
    if on and not state.get("running"):
        restarts = "Turning it on restarts the Riot Client and VALORANT."
        if not restart:
            msg = f"Appear Offline isn't running any more. {restarts} Press again if you want that."
            return {**state, "ok": False, "message": msg}
        # The slow part comes first, since a match can be found while it runs.
        if fault := offline_launch.prepare():
            return {**state, "ok": False, "message": fault}
        if first := _busy():
            return {**state, "ok": False, "message": f"{first} {restarts}"}
        result = offline_launch.launch()
    else:
        result = offline_launch.set_enabled(enabled=on)
    return {**result, **offline_launch.status()}


def handle_data_request(req_type: str, params: dict[str, Any] | None) -> dict[str, Any]:
    """Answer one of the screens' data requests, or return an error saying what went wrong."""
    params = params or {}
    try:
        if req_type == "profile":
            puuid = (params.get("puuid") or "").strip()
            if not puuid:
                return {"error": "The profile request needs a puuid."}
            data = None
            why = "No career available. Open VALORANT and sign in."
            if _live_enabled():
                try:
                    d = career_reader.player_career(
                        YourClient(LocalAuth()).auth, puuid, quick=bool(params.get("quick"))
                    )
                    if d.get("unread"):
                        why = "Riot didn't send this player's games. Try again in a minute."
                    else:
                        data = d
                except Exception:
                    LOG.exception("transport profile failed")
            if data is None and client.source_pref != "demo":
                return {"error": why}
            if data is None:
                now: dict[str, Any] = next(
                    (p for p in build_live()["players"] if p.get("puuid") == puuid), {}
                )
                data = sample_match.career(puuid, now.get("rankTier"), now.get("rr"))
            out = dict(data)
            owner = _current_puuid()
            try:
                mates = encounter_log.teammates(owner) if owner and puuid == owner else None
                if mates:
                    out["coPlayers"], out["coPlayersFrom"] = mates, "log"
            except Exception as e:
                LOG.warning("teammates lookup for %s failed: %r", puuid, e)
            return out

        if req_type == "history":
            try:
                count = int(params.get("count") or 10)
            except (TypeError, ValueError):
                count = 10
            if params.get("saved") and client.source_pref != "demo":
                hint = str(params.get("puuid") or "").strip() or None
                kept = past_games.saved(hint, count)
                if kept is not None:
                    return kept
            owner = _current_puuid()
            if owner:
                try:
                    games = past_games.recent(LocalAuth(), owner, count, wait_peaks=False)
                except Exception as e:
                    # Riot didn't answer, which offline is the usual case.
                    # The saved games stand in, and say how old they are.
                    kept = past_games.saved(owner, count)
                    if kept is None and isinstance(e, GameNotStartedError):
                        return {"error": "Open VALORANT and sign in to see your past games."}
                    if kept is None:
                        raise
                    # The window asks every minute while it shows them.
                    if _HISTORY["failing"] != _fault(e):
                        _HISTORY["failing"] = _fault(e)
                        LOG.warning(
                            "history: Riot didn't answer, sending the saved games", exc_info=True
                        )
                    return kept
                _HISTORY["failing"] = ""
                return games
            if client.source_pref != "demo":
                return past_games.saved(None, count) or {
                    "error": "Open VALORANT and sign in to see your past games."
                }
            return sample_match.history(count)

        if req_type.startswith("lineup"):
            return _lineup_request(req_type, params)

        if req_type == "games_read":
            try:
                live_match.set_depth(
                    int(params.get("count") or 20),
                    int(params.get("days") or 0),
                    int(params.get("keep", 14)),
                )
            except (TypeError, ValueError):
                return {"error": "games_read needs a count."}
            if "rawKd" in params:
                import board as board_mod

                if board_mod.set_raw_kd(raw=bool(params.get("rawKd"))):
                    refresh.soon()
            return {"ok": True}

        if req_type == "discord":
            presence.set_on(on=bool(params.get("on")))
            return {"ok": True}

        if req_type == "clear_met":
            encounter_log.clear()
            return {"ok": True}

        if req_type == "offline":
            import offline_launch

            return {"ok": True, **offline_launch.status()}

        if req_type == "offline_set":
            return _offline_set(on=bool(params.get("on")), restart=bool(params.get("restart")))

        if req_type == "art":
            if client.source_pref == "demo":
                return {"ok": False}
            return art.fetch(params.get("kind"), params.get("name"))

        if req_type == "refresh":
            _ASKED_AGAIN.set()
            refresh.soon()
            return {}

        if req_type == "newest":
            return {"newest": None if client.source_pref == "demo" else newest.newest()}

        if req_type == "storefront":
            if client.source_pref == "demo":
                return sample_match.storefront()
            hint = str(params.get("puuid") or "").strip() or None
            return storefront.snapshot(hint, saved_only=bool(params.get("saved")))

        if req_type == "store_flip":
            if client.source_pref == "demo":
                return {"ok": True}
            hint = str(params.get("puuid") or "").strip() or None
            return storefront.flip(params.get("offerId"), hint)
    except Exception as e:
        LOG.exception("request %r failed with params %r", req_type, params)
        return {
            "error": f"The {req_type} request failed ({e}). The trace is in .overseer/backend.log."
        }
    return {"error": f"The backend has no '{req_type}' request."}


def _start_ws_bridge() -> int:
    import ws_server

    ws_port = int(env_number("WS_PORT", 7878, low=1, high=65535))

    def ws_state_provider() -> dict[str, Any]:
        board = dict(build_live())
        # Every board, the empty one after VALORANT closes included, so the
        # status clears with the game. A demo lobby is nobody's match.
        presence.observe(board if client.source_pref != "demo" else {})
        # The same rows again, which the window doesn't read.
        board.pop("teams", None)
        board["agents"] = AGENTS
        return board

    try:
        token = ws_server.start(
            board_provider=ws_state_provider,
            ws_port=ws_port,
            request_handler=handle_data_request,
            pace=board_pace,
        )
    except Exception as e:
        LOG.exception("VG-WS-001 WebSocket bridge failed to start")
        print(f"[app] VG-WS-001 WebSocket bridge failed: {e}", flush=True)
        raise SystemExit(1) from e
    _write_bridge_file(ws_port, token)
    return ws_port


def _rounds_on() -> bool:
    # Deathmatch has no rounds, and its score moves with every kill.
    return bool(((_LAST_GOOD["board"] or {}).get("score") or {}).get("round"))


def _watch_state() -> None:
    last = None
    failing = None
    while True:
        time.sleep(1.0 if _in_match() else 2.0)
        if not _live_enabled():
            continue
        try:
            # A new one each time, so it follows a change of account.
            you = YourClient(LocalAuth())
            presences = chat_presences(you.auth)
            state = you.game_state(presences)
            # A new round wakes the board at once rather than a whole match
            # poll later, so its likely buys are up during the buy phase.
            score = you.match_score(presences) if state == "INGAME" and _rounds_on() else None
        except Exception as e:
            if repr(e) != failing:
                failing = repr(e)
                LOG.warning("watching VALORANT's state failed: %r", e)
            last = None
            time.sleep(4.0)
            continue
        failing = None
        now = (state, score)
        if last is None:
            board = _LAST_GOOD["board"] or {}
            last = (board.get("state"), board.get("score") if score else None)
        if last[0] is not None and now != last:
            refresh.soon()
        last = now


def _warm_lineups() -> None:
    try:
        clips.prune_cache()
        if client.source_pref != "demo":
            clip_queue.resume_cuts()
        lineup_store.overview()
        agents.learn()
        if client.source_pref != "demo":
            art.refresh()
    except Exception:
        LOG.exception("lineups warm-up failed")


def _write_bridge_file(ws_port: int, token: str) -> None:
    import ws_server

    if not write_atomic(
        str(overseerlog.OVERSEER_DIR / "bridge.json"),
        {
            "wsPort": ws_port,
            "token": token,
            "protocol": ws_server.SPEAKS,
            "pid": os.getpid(),
            # The launcher matches on this and not on the pid. The venv's
            # python.exe re-execs, so the process the launcher started is not
            # the one that writes this file.
            "launchId": os.getenv("OVERSEER_LAUNCH_ID", ""),
        },
        prefix=".bridge-",
    ):
        msg = "bridge.json write failed, so the window cannot find the bridge"
        raise OSError(msg)


if __name__ == "__main__" and "--self-check" in sys.argv:
    import tempfile
    from pathlib import Path
    from types import SimpleNamespace
    from unittest import mock

    logging.disable()
    # Nothing is downloaded, and the boards built here aren't the player's.
    mock.patch("valapi.get", return_value=None).start()
    mock.patch("cards.art", return_value=None).start()
    _scratch = tempfile.TemporaryDirectory()
    _YOU = str(Path(_scratch.name) / "you.json")
    client.source_pref = "demo"

    check(handle_data_request("nope", None) == {"error": "The backend has no 'nope' request."})
    check(handle_data_request("newest", None) == {"newest": None}, "demo asks nobody")

    _board = build_live()
    check(_board.get("players"), "demo board must have players")

    for _req, _params in (
        ("history", {"count": 5}),
        ("profile", {"puuid": str((_board["players"][0] or {}).get("puuid") or "demo")}),
        ("storefront", {}),
        ("store_flip", {"offerId": "demo-nm3"}),
    ):
        _out = handle_data_request(_req, _params)
        check(isinstance(_out, dict) and not _out.get("error"), (_req, _out))
    _games = handle_data_request("history", {"count": "7"})["games"]
    _refused = handle_data_request("lineup_save", {"lineup": {"map": "Ascent"}})
    check(_refused == {"error": "A lineup needs a title and an agent."}, _refused)
    check(len(_games) == 7 and _games[0]["score"] and _games[0]["rrDelta"], _games[0])
    with (
        mock.patch.object(client, "source_pref", "auto"),
        mock.patch(f"{__name__}._current_puuid", side_effect=AssertionError("called Riot")),
        mock.patch.object(
            past_games, "saved", return_value={"games": [{"matchId": "k"}], "savedAt": 1.0}
        ),
    ):
        _fast = handle_data_request("history", {"count": 5, "saved": True, "puuid": "me"})
        check(_fast["games"] == [{"matchId": "k"}] and _fast["savedAt"] == 1.0, _fast)

    _cached = {
        "state": "MENUS",
        "players": [
            {"puuid": "me", "habits": {"matches": 5, "rounds": 100, "carried": {"Operator": 30}}}
        ],
    }
    _fake = SimpleNamespace(puuid="me")
    with (
        mock.patch(f"{__name__}._live_enabled", return_value=True),
        mock.patch(f"{__name__}.LocalAuth"),
        mock.patch(f"{__name__}.YourClient", return_value=_fake),
        mock.patch.object(live_match, "build_scoreboard", return_value=_cached),
        mock.patch.object(session_tracker, "observe"),
        mock.patch.object(session_tracker, "attach"),
        mock.patch.object(encounter_log, "record_board"),
        mock.patch(f"{__name__}._attach_encounters"),
        mock.patch(f"{__name__}._attach_stacks"),
        mock.patch.object(cards, "attach"),
    ):
        for _tick in range(2):
            _LAST_GOOD["board"] = None
            _built = build_live()
            _read = [t["tag"] for t in _built["players"][0]["autoTags"]]
            check("op" in _read, (_tick, _read))
            check("you" in _built, "a live board carries your kept row")

    _sides = [{"matchId": f"m{n}", "teams": {"me": "Blue", "ally": "Blue"}} for n in range(9)]
    with mock.patch.object(encounter_log, "rosters_for", return_value=_sides):
        for _told, _guessed in (([], True), (["me"], False)):
            _pair: list[dict[str, Any]] = [{"puuid": p, "team": "Blue"} for p in ("me", "ally")]
            _attach_stacks({"source": "local", "players": _pair, "partyTold": _told})
            check(all(bool(p["stackGuess"]) is _guessed for p in _pair), (_told, _pair))

    with mock.patch.object(LocalAuth, "available", return_value=False):
        check(_waiting_for(ValueError()) == "riot")
    # VALORANT that never names its region stops being one that is starting.
    _GAME_WAIT.clear()
    with (
        mock.patch.object(LocalAuth, "available", return_value=True),
        mock.patch(f"{__name__}.game_running", return_value=True),
        mock.patch(f"{__name__}.time.monotonic", side_effect=[1000.0, 1000.0 + _GAME_PATIENCE]),
    ):
        check(_waiting_for(GameNotStartedError()) == "game")
        check(_waiting_for(GameNotStartedError()) is None)
    with (
        mock.patch.object(LocalAuth, "available", return_value=True),
        mock.patch(f"{__name__}.game_running", return_value=False),
    ):
        check(_waiting_for(GameNotStartedError()) == "game" and not _GAME_WAIT, _GAME_WAIT)
    _GAME_WAIT["since"] = 0.0
    with mock.patch.object(LocalAuth, "available", return_value=False):
        check(_waiting_for(GameNotStartedError()) == "riot" and not _GAME_WAIT, _GAME_WAIT)
    _auth = mock.MagicMock()
    _auth.available.return_value = True
    with (
        mock.patch.object(client, "source_pref", "auto"),
        mock.patch(f"{__name__}.LocalAuth", _auth),
        mock.patch(f"{__name__}.YourClient", side_effect=GameNotStartedError("soon")),
    ):
        _LAST_GOOD["board"] = None
        _waited = build_live()
    check(_waited["state"] == "OFFLINE" and _waited["waiting"] == "game", _waited)
    _GAME_WAIT.clear()

    _LAST_GOOD["board"] = {"state": "MENUS"}
    check(board_pace(4.0) == 4.0)
    _LAST_GOOD["board"] = {"state": "INGAME"}
    check(board_pace(4.0) == _INGAME_POLL)
    with (
        mock.patch("offline_launch.status", return_value={"running": False}),
        mock.patch("offline_launch.launch", return_value={"ok": True}) as _launched,
        mock.patch("offline_launch.prepare", return_value=None) as _prepared,
        mock.patch(f"{__name__}._busy", return_value="Leave the queue first.") as _in,
    ):
        _refused = _offline_set(on=True, restart=False)
        check(_refused["ok"] is False and "Press again" in _refused["message"], _refused)
        check(not _prepared.called, "a press that wasn't confirmed started the helper")
        _refused = _offline_set(on=True, restart=True)
        check(_refused["ok"] is False and "Leave the queue" in _refused["message"], _refused)
        _in.return_value = None
        _prepared.return_value = "No certificate."
        check(_offline_set(on=True, restart=True)["message"] == "No certificate.")
        check(not _launched.called, "Riot was restarted anyway")
        # A match found while the certificate is on its way.
        _prepared.side_effect = lambda: setattr(_in, "return_value", "Finish this match first.")
        check(_offline_set(on=True, restart=True)["ok"] is False and not _launched.called)
        _prepared.side_effect, _prepared.return_value = None, None
        _in.return_value = None
        check(_offline_set(on=True, restart=True)["ok"] is True and _launched.call_count == 1)
    _party: dict[str, Any] = {"state": "DEFAULT"}
    with (
        mock.patch(f"{__name__}.LocalAuth"),
        mock.patch(f"{__name__}.game_running", return_value=True) as _playing,
        mock.patch(f"{__name__}.chat_presences", return_value=[]),
        mock.patch(f"{__name__}.party_snapshot", return_value=_party),
        mock.patch(f"{__name__}.YourClient") as _reader,
    ):
        _match = "Finish this match first."
        _reader.return_value.game_state.return_value = "MENUS"
        check(_busy() is None, "the menus")
        for _said in ("MATCHMAKING", "MATCHMADE_GAME_STARTING"):
            _party["state"] = _said
            check(_busy() == "Leave the queue first.", _said)
        _party["state"] = ""
        check(_busy() is not None, "a party that couldn't be read passed for no queue")
        _party.update(state="DEFAULT", throttled=True)
        check(_busy() is not None, "a party server that didn't answer passed for no queue")
        _party["state"] = "MATCHMAKING"
        check(_busy() == "Leave the queue first.", "a queue your presence names went unsaid")
        _party.update(state="DEFAULT", throttled=False)
        _reader.return_value.valorant_open.return_value = False
        check(_busy() == _match, "a chat outage read as the menus")
        # Agent select, on a board that still says menus.
        _LAST_GOOD["board"] = {"state": "MENUS"}
        check("Close VALORANT" in (_busy() or ""), "sent to the menus from the menus")
        _reader.return_value.valorant_open.return_value = True
        _reader.return_value.game_state.return_value = "PREGAME"
        check(_busy() is not None, "agent select read as the menus")
        _reader.side_effect = OSError("down")
        check(_busy() is not None, "a client that didn't answer read as the menus")
        # A match the client crashed out of is over, and nothing is left to close.
        _playing.return_value = False
        check(_busy() is None, "a closed game was in the way")

    # The Riot Client closing ends the match for good.
    _LAST_GOOD["board"] = {"state": "INGAME", "players": []}
    with (
        mock.patch.object(client, "source_pref", "auto"),
        mock.patch.object(LocalAuth, "available", return_value=False),
        mock.patch(f"{__name__}.saved_you", return_value=None),
    ):
        check(build_live()["waiting"] == "riot" and _LAST_GOOD["board"] is None, _LAST_GOOD)

    # A click in the menus reads the lists again, and one in a match doesn't.
    with (
        mock.patch(f"{__name__}._live_enabled", return_value=True),
        mock.patch.object(live_match, "forget_lists") as _forgot,
    ):
        for _state, _times in (("INGAME", 0), ("MENUS", 1)):
            handle_data_request("refresh", None)
            _LAST_GOOD.update(board={"state": _state}, at=time.time())
            refresh.take_stale()
            build_live()
            check(_forgot.call_count == _times, (_state, _forgot.call_count))
    refresh.clear()

    _LAST_GOOD["board"], _LAST_GOOD["at"] = {"state": "INGAME", "players": []}, 1e9 - 600
    with (
        mock.patch(f"{__name__}._live_enabled", return_value=True),
        mock.patch(f"{__name__}.LocalAuth"),
        mock.patch.object(client, "source_pref", "auto"),
        mock.patch(f"{__name__}.YourClient", side_effect=OSError("wifi")),
        mock.patch(f"{__name__}._current_puuid", return_value=None),
        mock.patch(f"{__name__}.time.time", return_value=1e9),
        mock.patch(f"{__name__}.game_running", return_value=True) as _playing,
    ):
        with mock.patch.object(LocalAuth, "available", return_value=True):
            for _on in ("INGAME", "PREGAME"):
                _LAST_GOOD["board"]["state"] = _on
                _held = build_live()
                check(_held["state"] == _on, "a match holds through a drop")
                check(_held.get("heldSince") == 1e9 - 600, "and says it is held")
            _playing.return_value = False
            check(build_live()["state"] == "OFFLINE", "a match stayed after VALORANT closed")
            _playing.return_value = True
            _LAST_GOOD["at"] = 1e9 - 2 * _MATCH_HOLD_SECS
            check(build_live()["state"] == "OFFLINE", "a match was held for hours")
            _LAST_GOOD["at"] = 1e9 - 600
        # Somebody else signed in, whatever the reason the build failed.
        _yours = {"player": {"puuid": "me"}, "at": 1.0}
        with mock.patch(f"{__name__}.saved_you", return_value=_yours):
            check(_shown_you("me") == _shown_you() == _yours, "your own row went")
            with mock.patch(f"{__name__}._current_puuid", return_value="somebody else"):
                _theirs = build_live()
            check(_theirs["state"] == "OFFLINE", "one account's match stayed for another")
            check(_theirs["you"] is None, "one account's stats were shown as another's")
            check(_theirs["selfPuuid"] == "somebody else", "History can't tell whose games to show")
        check(_LAST_GOOD["board"] is None, "and was kept")
        _LAST_GOOD["board"] = {"state": "INGAME", "players": []}
        with (
            mock.patch.object(LocalAuth, "available", return_value=False),
            mock.patch.object(LOG, "exception") as _traced,
        ):
            _LAST_GOOD["failing"] = ""
            with mock.patch(f"{__name__}._waiting_for", return_value=None):
                _states = [build_live()["state"] for _ in range(3)]
            check(_states == ["OFFLINE"] * 3, "a closed client lets the match go")
            check(_traced.call_count == 1, _traced.call_count)
    _LAST_GOOD["board"] = None
    _LAST_GOOD["failing"] = ""

    with (
        tempfile.TemporaryDirectory() as _tmp,
        mock.patch(f"{__name__}._YOU", str(Path(_tmp) / "you.json")),
    ):
        _YOU_KEPT.clear()
        check(saved_you() is None, "nothing kept yet")
        _keep_you({"selfPuuid": "me", "players": [{"puuid": "them"}, {"puuid": "me", "kd": 1.2}]})
        _YOU_KEPT.clear()
        _kept = saved_you()
        check(_kept is not None and _kept["player"] == {"puuid": "me", "kd": 1.2}, _kept)
        _keep_you({"selfPuuid": None, "players": [{"puuid": None}]})
        check(saved_you() == _kept, "a board without you keeps the last row")
        _carded = {"puuid": "me", "playerCard": "card.png", "cardArt": "art.png"}
        _keep_you({"selfPuuid": "me", "players": [_carded]})
        _bare: dict[str, Any] = {"puuid": "me", "kd": 0.9}
        _keep_you({"selfPuuid": "me", "players": [_bare]})
        _YOU_KEPT.clear()
        _kept = saved_you()
        check(_bare["cardArt"] == "art.png", "the board gets your card back")
        check(_kept is not None and _kept["player"]["playerCard"] == "card.png", _kept)
        check(_kept is not None and _kept["player"]["kd"] == 0.9, "the rest is the new row")
        _full = {"puuid": "me", "kd": 1.1, "rank": "Gold 1", "title": "Ace"}
        _keep_you({"selfPuuid": "me", "state": "INGAME", "players": [_full]})
        for _failed in ({"kd": None, "rank": "Gold 1"}, {"kd": 1.3, "rank": ""}):
            _keep_you({"selfPuuid": "me", "players": [{"puuid": "me", **_failed}]})
            check((saved_you() or {})["player"]["kd"] == 1.1, "a failed lookup took your stats")
        _rated = {"puuid": "me", "kd": 1.1, "rank": "Gold 1", "rr": 0}
        _keep_you({"selfPuuid": "me", "players": [_rated]})
        _keep_you({"selfPuuid": "me", "players": [{**_rated, "rr": None}]})
        check((saved_you() or {})["player"].get("rr") == 0, "a rank Riot didn't send took your RR")
        _keep_you({"selfPuuid": "me", "players": [{**_rated, "kd": 0.0}]})
        check((saved_you() or {})["player"]["kd"] == 0, "a K/D of 0 read as a failed lookup")
        _none = {**_rated, "kd": None, "rank": "Unranked", "noGames": True}
        _keep_you({"selfPuuid": "me", "players": [_none]})
        check((saved_you() or {})["player"]["rank"] == "Unranked", "an old rank stayed")
        _titled: dict[str, Any] = {"puuid": "me", "kd": 1.2, "rank": "Gold 1"}
        _keep_you({"selfPuuid": "me", "state": "INGAME", "players": [_titled]})
        check(not (saved_you() or {})["player"].get("title"), "a title you took off came back")
        _second: dict[str, Any] = {"puuid": "me2", "kd": None}
        _keep_you({"selfPuuid": "me2", "state": "MENUS", "players": [_second]})
        check("cardArt" not in _second, "one account wore another's card")
        check((saved_you() or {})["player"] == {"puuid": "me2", "kd": None}, saved_you())
        _again = {"selfPuuid": "me2", "players": [{"puuid": "me2", "kd": 1.4}]}
        with mock.patch(f"{__name__}.write_atomic", side_effect=[False, False, True]) as _saves:
            _keep_you(_again)
            _keep_you(_again)
            check(_saves.call_count == 1, "a full drive was tried and logged on every board")
            for _ in range(3):
                _YOU_SAVE["at"] -= _LEAVE_BE
                _keep_you(_again)
        _waits = [_save.kwargs["wait"] for _save in _saves.call_args_list]
        check(_waits == [True, False, False], f"a save that failed wasn't tried again: {_waits}")
    _YOU_KEPT.clear()

    _done: list[str] = []
    with mock.patch.object(LOG, "exception") as _traced:
        for _ in range(3):
            _step("a full drive", lambda: 1 // 0)
            _step("the next step", _done.append, "met")
        check(_done == ["met"] * 3 and _traced.call_count == 1, _traced.call_count)
        _step("a full drive", lambda: None)
        check(not _STEPS_FAILING, _STEPS_FAILING)
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as _tmp:
            _one, _two = (sqlite3.connect(Path(_tmp) / "met.db", timeout=0) for _ in range(2))
            _one.execute("BEGIN EXCLUSIVE")
            with (
                mock.patch.object(
                    encounter_log,
                    "record_board",
                    side_effect=lambda _: _two.execute("BEGIN EXCLUSIVE"),
                ) as _locked,
                mock.patch(f"{__name__}._attach_encounters") as _next,
            ):
                _told_board: dict[str, Any] = {"partyTold": ["me"]}
                _add_met(_told_board)
                _add_met(_told_board)
                check(_locked.call_count == 1, "a locked log was waited for")
                check(_next.call_count == 2, "a log that only takes no games wasn't read")
                check(not _told_board, "the window was sent who is in a party")
            _one.close()
            _two.close()
        _MET_HELD.clear()
        _STEPS_FAILING.clear()

    with (
        mock.patch(f"{__name__}._live_enabled", return_value=True),
        mock.patch(f"{__name__}.LocalAuth", side_effect=requests.ReadTimeout("hung")),
        mock.patch.object(LOG, "warning") as _traced,
    ):
        check(_current_puuid() is None and not _traced.called, "logged on every board")

    with (
        mock.patch.object(client, "source_pref", "auto"),
        mock.patch.object(LocalAuth, "available", return_value=False),
        mock.patch(f"{__name__}.read_json", side_effect=PermissionError("held")),
    ):
        check(build_live()["you"] is None, "a held file kept the board from being sent")

    with (
        mock.patch.object(client, "source_pref", "auto"),
        mock.patch(f"{__name__}._live_enabled", return_value=True),
        mock.patch(f"{__name__}.LocalAuth") as _auth,
        mock.patch(f"{__name__}.build_live", side_effect=AssertionError("built a board")),
        mock.patch(f"{__name__}.YourClient"),
        mock.patch.object(career_reader, "player_career") as _reader,
        mock.patch.object(encounter_log, "teammates", side_effect=OSError("locked")),
        mock.patch.object(past_games, "saved", side_effect=lambda who, _n: {"games": [who]}),
    ):
        # The log is another account's, or names none, and only the client
        # itself says who is signed in.
        _auth.side_effect = lambda *, region=True: (
            mock.Mock(puuid="me") if not region else mock.Mock(headers=mock.Mock())
        )
        _reader.return_value = {"matches": [1]}
        _own = handle_data_request("profile", {"puuid": "me"})
        check(_own.get("matches") == [1] and "coPlayers" not in _own, _own)
        _reader.return_value = {"matches": []}
        _own = handle_data_request("profile", {"puuid": "me"})
        check(_own.get("matches") == [] and "error" not in _own, "no games read as a refusal")
        _reader.return_value = {"matches": [], "unread": True}
        check("Try again" in handle_data_request("profile", {"puuid": "me"})["error"])
        with mock.patch.object(past_games, "recent", side_effect=GameNotStartedError("soon")):
            check(handle_data_request("history", None) == {"games": ["me"]}, "another's games")
            with mock.patch.object(past_games, "saved", return_value=None):
                check("Open VALORANT" in handle_data_request("history", None)["error"])
        with (
            mock.patch.object(past_games, "recent", side_effect=OSError("down")),
            mock.patch.object(LOG, "warning") as _traced,
        ):
            for _ in range(3):
                handle_data_request("history", None)
            check(_traced.call_count == 1, "the same failure was logged on every answer")

    print(
        "app self-check OK (bridge requests answer in demo mode, cached boards keep their tags, "
        "empty boards say what they wait on, a match holds through a dropped connection, "
        "your last stats are kept)"
    )
    raise SystemExit(0)


def start() -> int:
    """Start the bridge and what feeds it, each on its own thread, and return its port."""
    trust_windows_roots()
    port = _start_ws_bridge()
    threading.Thread(target=_warm_lineups, daemon=True, name="lineups-warm").start()
    threading.Thread(target=_watch_state, daemon=True, name="state-watch").start()
    print(
        f"[app] Valorant Overseer bridge on ws://127.0.0.1:{port}  "
        f"(source={client.source_pref}, key={'set' if client.api_key else 'unset'})",
        flush=True,
    )
    return port


if __name__ == "__main__":
    start()
    # The bridge runs in a daemon thread. This one only has to stay alive
    # until the launcher stops the process.
    with contextlib.suppress(KeyboardInterrupt):
        threading.Event().wait()
