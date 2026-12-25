# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The rows of the match you are in, kept on disk so that a restart picks them up."""

from __future__ import annotations

import json
import time
from typing import Any

from common import console_logger, data_path, read_json, write_atomic
from common.check import check
from identity import LEVELS
from lookups import MANY, cache_put, due
from match_details import READ, names_known
from match_lists import LISTED, STARTS, STARTS_MAX, recent
from player_stats import reading
from read_depth import DEPTH, TOLD
from your_client import SEEN

_ROWS: dict[str, dict[str, Any]] = {}
# What else is known of the match: its queue, names, weapons, and parties.
META: dict[str, dict[str, Any]] = {}
# Matches left behind, to a dodge or the end of the game. Their K/D fill
# stops, since it spends the same workers and Riot budget the next match's
# board waits on.
ENDED: set[str] = set()

_FILE = data_path("current-match.json")
_SECS = 3 * 3600.0
_KEPT_META = ("names", "loadouts", "loadouts_for", "parties")
_LAST_SAVE = {"text": ""}
# Raised whenever a saved row or match_reads.match_reads changes shape or meaning, so a match
# saved by another version is read again.
_RULES = 3

_log = console_logger("reveal")


def row(match_id: str, puuid: str) -> dict[str, Any] | None:
    """Return a player's row in a match, or None before there is one."""
    return _ROWS.get(f"{match_id}:{puuid}")


def put_row(match_id: str, puuid: str, entry: dict[str, Any]) -> None:
    """Keep a player's row in a match."""
    cache_put(_ROWS, MANY, f"{match_id}:{puuid}", entry)


def read_all_again() -> None:
    """Have every row read again, since the days being read changed."""
    for entry in list(_ROWS.values()):
        read_again(entry)


def read_again(entry: dict[str, Any]) -> None:
    """Have one row read again from its first five games."""
    # The old figures stay on show until the new ones are in.
    entry["deep"] = 0
    entry.pop("deep_wait", None)
    entry.pop("deep_stopped", None)
    if entry.get("kd") is None:
        entry["kd_done"] = False


def read_unnamed(entry: dict[str, Any]) -> None:
    """Have a row read again that was read before valorant-api's lists came."""
    # It has no guns or distances.
    intel = entry.get("intel") or {}
    if intel.get("named") is False and names_known():
        entry["intel"] = {**intel, "named": True}
        read_again(entry)


def short_of_five(entry: dict[str, Any]) -> bool:
    """Whether a row's first five games are still to be read."""
    if not entry.get("kd_done"):
        return True
    return entry.get("kd") is not None and not entry.get("kd_full")


def kd_owed(entry: dict[str, Any]) -> bool:
    """Whether a row still has something to read."""
    if not entry.get("kd_done"):
        return True
    if entry.get("kd") is None:
        return False
    if not entry.get("kd_full"):
        return True
    if not entry.get("rr_done") and due(entry.get("rr_wait", 0.0)):
        return True
    return entry.get("deep", 5) != DEPTH["games"] and due(entry.get("deep_wait", 0.0))


def _depth_of(entry: dict[str, Any]) -> int:
    return int(entry.get("deep", 5 if entry.get("kd_full") else 3))


def reading_of(match_id: str, puuids: list[str]) -> dict[str, Any] | None:
    """Return how far the reading of a match's rows is, or None once it is done."""
    rows: list[tuple[str, int | None]] = []
    for puuid in puuids:
        entry = row(match_id, puuid) or {}
        if entry.get("kd") is not None:
            rows.append((puuid, _depth_of(entry)))
        elif not entry.get("kd_done"):
            rows.append((puuid, None))
        # Otherwise Riot had nothing on them, and there is nothing to wait for.
    return reading(rows)


def meta_for(match_id: str) -> dict[str, Any]:
    """Return what else is known of a match, which makes it the one you are in."""
    if match_id not in META:
        ENDED.update(META)
        META.clear()
        META[match_id] = _restore(match_id)
    ENDED.discard(match_id)
    return META[match_id]


def save(match_id: str, puuids: list[str]) -> None:
    """Save the match you are in, if anything changed since the last save."""
    meta = META.get(match_id) or {}
    mids = {p: LISTED[p] for p in puuids if p in LISTED}
    snap = {
        "match": match_id,
        "rules": _RULES,
        "depth": dict(DEPTH),
        "meta": {k: meta[k] for k in _KEPT_META if k in meta},
        "rows": {p: entry for p in puuids if (entry := row(match_id, p)) is not None},
        "levels": {p: LEVELS[p] for p in puuids if p in LEVELS},
        "mids": mids,
        "starts": {m: STARTS[m] for hit in mids.values() for m in hit[0] if m in STARTS},
    }
    try:
        text = json.dumps(snap, sort_keys=True)
    except (TypeError, ValueError, RuntimeError) as e:
        # A fill thread changing a row mid-dump is the RuntimeError, and the
        # next board saves it.
        _log(f"couldn't save the match: {type(e).__name__}: {e}")
        return
    if text == _LAST_SAVE["text"]:
        return
    if write_atomic(_FILE, {**json.loads(text), "at": time.time()}, prefix="match-", durable=False):
        _LAST_SAVE["text"] = text


def _restore(match_id: str) -> dict[str, Any]:
    try:
        saved = read_json(_FILE, {})
    except OSError as e:
        _log(f"couldn't open the saved match: {type(e).__name__}: {e}")
        return {}
    if not isinstance(saved, dict) or saved.get("match") != match_id:
        return {}
    if saved.get("rules") != _RULES:
        return {}
    try:
        if time.time() - float(saved.get("at") or 0) > _SECS:
            return {}
        rows = {p: e for p, e in (saved.get("rows") or {}).items() if isinstance(e, dict)}
        lists = saved.get("mids") or {}
        if _days_moved(saved.get("depth") or {}):
            for entry in rows.values():
                read_again(entry)
            # Which queue a list was read from depends on the days too.
            lists = {}
        for puuid, entry in rows.items():
            put_row(match_id, puuid, entry)
        for puuid, level in (saved.get("levels") or {}).items():
            cache_put(LEVELS, MANY, puuid, int(level))
        for mid, started in (saved.get("starts") or {}).items():
            cache_put(STARTS, STARTS_MAX, mid, int(started))
        _restore_lists(lists, rows)
        meta = saved.get("meta") or {}
    except (TypeError, ValueError, AttributeError) as e:
        _log(f"couldn't read the saved match: {type(e).__name__}: {e}")
        return {}
    _log(f"picked up match {match_id[:8]} where it was left, {len(rows)} rows")
    return {k: meta[k] for k in _KEPT_META if k in meta}


def _days_moved(saved: dict[str, Any]) -> bool:
    # The window sends the settings once it connects, which can be after
    # this, and rows read under them are not read again for the defaults.
    depth = {k: int(v) for k, v in saved.items() if k in DEPTH}
    if TOLD.is_set():
        return depth.get("days", DEPTH["days"]) != DEPTH["days"]
    DEPTH.update(depth)
    return False


def _restore_lists(lists: dict[str, Any], rows: dict[str, dict[str, Any]]) -> None:
    for puuid, (mids, read_from, at) in lists.items():
        LISTED.setdefault(puuid, (list(mids), str(read_from), float(at)))
        SEEN["matched"] = min(SEEN["matched"], float(at))
        entry = rows.get(puuid) or {}
        if entry.get("kd") is not None:
            READ.update(recent(list(mids))[: _depth_of(entry)])


def _check_saved(folder: str) -> None:
    from pathlib import Path
    from unittest import mock

    saved = Path(folder) / "m.json"
    entry = {"rk": {"tier": 20}, "kd": 1.2, "kd_done": True, "kd_full": True, "deep": 20}
    put_row("live", "a", dict(entry))
    META["live"] = {
        "names": {"a": "A#1"},
        "parties": {"d": ["a", "b"]},
        "name_retry_at": 5,
    }
    LEVELS["a"] = 40
    LISTED["a"] = (["g1"], "competitive", 7.0)
    started = int(time.time() * 1000)
    STARTS["g1"] = started
    save("live", ["a", "b"])
    check(saved.exists(), "the match wasn't saved")
    stamp = read_json(str(saved), {})["at"]
    save("live", ["a", "b"])
    check(read_json(str(saved), {})["at"] == stamp, "an unchanged match was written again")
    for held in (_ROWS, META, LEVELS, LISTED, STARTS):
        held.clear()
    check(_restore("other") == {}, "another match's rows came back")
    kept = saved.read_text(encoding="utf-8")
    old = {k: v for k, v in json.loads(kept).items() if k != "rules"}
    saved.write_text(json.dumps(old), encoding="utf-8")
    check(_restore("live") == {} and row("live", "a") is None, "2.8.0's rows came back")
    saved.write_text(kept, encoding="utf-8")
    check(row("other", "a") is None)
    meta = _restore("live")
    check(meta == {"names": {"a": "A#1"}, "parties": {"d": ["a", "b"]}}, meta)
    check(row("live", "a") == entry, row("live", "a"))
    check(STARTS.get("g1") == started and "g1" in READ, "read again after a restart")
    check(LEVELS.get("a") == 40 and LISTED.get("a") == (["g1"], "competitive", 7.0))
    # Saved under another Within, a row is read again from a new list.
    _ROWS.clear()
    LISTED.clear()
    with mock.patch.dict(DEPTH, days=7):
        TOLD.set()
        _restore("live")
        check("a" not in LISTED, "a list read under the old Within came back")
        again = row("live", "a") or {}
        check(kd_owed(again) and again["kd"] == 1.2, again)
    saved.write_text("{not json", encoding="utf-8")
    check(_restore("live") == {}, "a broken file is a fresh start")
    _ROWS.clear()


def _check_unnamed() -> None:
    from unittest import mock

    # A row read without gun names is whole, and read once more with them.
    unnamed: dict[str, Any] = {"kd": 1.0, "kd_done": True, "kd_full": True, "rr_done": True}
    unnamed.update(deep=DEPTH["games"], intel={"named": False})
    for known, owed in ((False, False), (True, True)):
        with mock.patch(f"{__name__}.names_known", return_value=known):
            read_unnamed(unnamed)
        check(kd_owed(unnamed) == owed, (known, unnamed))
    unnamed["deep"] = DEPTH["games"]
    with mock.patch(f"{__name__}.names_known", return_value=True):
        read_unnamed(unnamed)
    check(not kd_owed(unnamed), "read again for names it has")


def _check_owed() -> None:
    finished = {"kd": 1.0, "kd_done": True, "kd_full": True, "deep": DEPTH["games"]}
    check(kd_owed(finished) and not kd_owed({**finished, "rr_done": True}))


def _self_check() -> None:
    import logging
    import tempfile
    from unittest import mock

    logging.disable()
    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch(f"{__name__}._FILE", f"{tmp}/m.json"),
    ):
        _check_saved(tmp)
    _check_unnamed()
    _check_owed()
    print("match_rows self-check OK (kept through a restart, and what a row is owed)")


if __name__ == "__main__":
    _self_check()
