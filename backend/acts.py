# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Riot's acts: the one that is on, the one before it, and what each is called."""

from __future__ import annotations

import threading
import time
from typing import Any

import board_cache
import refresh
import valapi
from common import console_logger
from common.check import check, until
from lookups import PATIENCE, RETRY_SECS
from riot_chat import iso_to_epoch

_CONTENT: dict[str, Any] = {"seasons": None, "at": 0.0, "failed_at": 0.0}
_ASKING = threading.Lock()

# How soon after a failure the act list is asked for again while no act is
# known, since a board without one has no ranks at all.
_NO_ACT_RETRY_SECS = 10.0

_log = console_logger("reveal")


def _seasons(auth: Any) -> list[dict[str, Any]]:
    now = time.time()
    known = _CONTENT["seasons"]
    act: dict[str, Any] = next(
        (s for s in known or [] if s.get("IsActive") and s.get("Type") == "act"), {}
    )
    over = not act or (iso_to_epoch(act.get("EndTime")) or now + 1) <= now
    if known and 0 <= now - _CONTENT["at"] < (RETRY_SECS if over else 3600):
        return known
    wait = RETRY_SECS if known else _NO_ACT_RETRY_SECS
    failed_lately = 0 <= now - _CONTENT["failed_at"] < wait
    if not failed_lately and _ASKING.acquire(blocking=False):
        # Riot not answering can take half a minute, and the board waits
        # on this.
        asking = threading.Thread(target=_ask_seasons, args=(auth,), daemon=True, name="acts")
        asking.start()
        asking.join(PATIENCE)
    return _CONTENT["seasons"] or []


def _ask_seasons(auth: Any) -> None:
    known, seasons = _CONTENT["seasons"], None
    try:
        seasons = auth.shared_get("/content-service/v3/content").get("Seasons")
    except Exception as e:
        _log(f"content service failed on shard {auth.shard}: {type(e).__name__}: {e}")
    finally:
        if seasons:
            _CONTENT.update(seasons=seasons, at=time.time())
        else:
            _CONTENT["failed_at"] = time.time()
        _ASKING.release()
    if seasons and seasons != known:
        board_cache.drop_lobby()
        refresh.soon()


def season_id(auth: Any) -> str | None:
    """Return the current act's id."""
    return next(
        (s["ID"] for s in _seasons(auth) if s.get("IsActive") and s.get("Type") == "act"),
        None,
    )


def prev_season_id(auth: Any) -> str | None:
    """Return the act before the current one's id."""
    acts = [s for s in _seasons(auth) if s.get("Type") == "act"]
    now = next((a for a in acts if a.get("IsActive")), None)
    if now is None:
        return None
    return next((a["ID"] for a in acts if a.get("EndTime") == now.get("StartTime")), None)


def act_episode(auth: Any, season_id: str | None) -> str | None:
    """Return an act's label, like E9 A3, by its season id."""
    if not season_id:
        return None
    if label := valapi.season_label(season_id):
        return label
    episode: dict[str, Any] | None = None
    # Riot lists each episode after its acts.
    for entry in reversed(_seasons(auth)):
        if (entry.get("Type") or "").lower() == "episode":
            episode = entry
        if entry.get("ID", "").lower() == season_id.lower():
            break
    else:
        return None
    name = str(entry.get("Name") or "")
    act = valapi.act_number(name)
    if act is None:
        return name.title() or None
    ep = valapi.episode_label((episode or {}).get("Name"))
    return f"{ep} Act {act}" if ep else f"Act {act}"


def _check_answers() -> None:
    import itertools
    from unittest import mock

    import requests

    auth = mock.Mock(shard="na")
    auth.shared_get.side_effect = requests.ConnectionError("down")
    check(season_id(auth) is None)
    check(prev_season_id(auth) is None)
    check(auth.shared_get.call_count == 1, auth.shared_get.call_args_list)

    # The act list, slow, then answered, then out of date.
    gate = threading.Event()
    listed = [{"ID": "a1", "Type": "act", "IsActive": True, "EndTime": "2026-01-01T00:00:00Z"}]

    def slow(_: str) -> dict[str, Any]:
        gate.wait(10)
        return {"Seasons": listed}

    auth.shared_get.reset_mock()
    auth.shared_get.side_effect = slow
    _CONTENT.update(seasons=None, at=0.0, failed_at=0.0)
    with mock.patch(f"{__name__}.PATIENCE", 0.05):
        started = time.monotonic()
        check(season_id(auth) is None and prev_season_id(auth) is None)
        check(time.monotonic() - started < 5 and auth.shared_get.call_count == 1, "held up")
    gate.set()
    until(lambda: not _ASKING.locked())
    check(season_id(auth) == "a1" and auth.shared_get.call_count == 1)
    _CONTENT["at"] -= RETRY_SECS
    listed = [{"ID": "a2", "Type": "act", "IsActive": True, "EndTime": "2999-01-01T00:00:00Z"}]
    check(season_id(auth) == "a2", "an act that had ended still counted")
    _CONTENT["at"] -= RETRY_SECS
    season_id(auth)
    check(auth.shared_get.call_count == 2, "an act that is on was asked about again")
    _CONTENT["seasons"] = [{**listed[0], "IsActive": False}]
    check(season_id(auth) == "a2", "a list with no act in it was kept for an hour")
    auth.shared_get.side_effect = requests.Timeout("slow")
    _CONTENT.update(seasons=None, at=0.0, failed_at=0.0)
    with mock.patch.object(time, "time", side_effect=itertools.count(5000.0, 9.0).__next__):
        check(season_id(auth) is None)
        check(_CONTENT["failed_at"] > 5000.0, "stamped from before the request")


def _check_labels() -> None:
    from unittest import mock

    seasons = [
        {"ID": "a1", "Name": "ACT 1", "Type": "act"},
        {"ID": "e1", "Name": "EPISODE 1", "Type": "episode"},
        {"ID": "a2", "Name": "ACT 1", "Type": "act"},
        {"ID": "e2", "Name": "EPISODE 2", "Type": "episode"},
    ]
    with (
        mock.patch(f"{__name__}._seasons", return_value=seasons),
        mock.patch.object(valapi, "season_label", return_value=None),
    ):
        label = act_episode(None, "a2")
        check(label == "E2 Act 1", label)


if __name__ == "__main__":
    _check_answers()
    _check_labels()
    print("acts self-check OK (slow, failed, and ended acts, and their labels)")
