# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Cuts the clips of saved lineups one at a time, and puts each in place of the old one."""

from __future__ import annotations

import contextlib
import math
import os
import time
from concurrent.futures import Future, ThreadPoolExecutor
from functools import partial
from typing import TYPE_CHECKING, Any

import clips
import lineup_files
import overseerlog
from common import jsonstore

import lineups
from lineups import LineupError

if TYPE_CHECKING:
    from pathlib import Path

LOG = overseerlog.get_logger("lineups")

# Clips are cut one at a time on a thread of their own, so a save or a code
# answers at once and the downloads never hold up the window's other
# requests. A real map's worth is under ten.
CUTTER = ThreadPoolExecutor(max_workers=1, thread_name_prefix="lineup-cuts")
# The last cut that each lineup was queued for.
CUTS: dict[Path, Future[None]] = {}
# How long the clips of one code, or of one launch, may take between them. A
# code's 20 are done in a few minutes, and the player's own wait behind them.
CUT_SECS = 900.0
# With less than this left, a good link would be stopped and blamed for it.
LEAST_SECS = 30.0
# Lineups that another program had open at launch, until resume_held() can read them.
_IN_USE: set[Path] = set()


def flush(path: Path) -> None:
    """Have Windows write a file to the drive now."""
    # NTFS keeps a rename through a power cut but not the data.
    with path.open("r+b") as file:
        os.fsync(file.fileno())


def _wants(path: Path, clip: dict[str, Any]) -> bool:
    kept = jsonstore.read_json(str(path), None)
    return isinstance(kept, dict) and kept.get("clip") == clip


def cut_later(
    path: Path, wanted: dict[str, Any], *, small: bool, budget: list[float] | None = None
) -> None:
    """Queue a clip's cut. Those that share a `budget` share the seconds left in it."""
    queued = time.time()

    def run() -> None:
        began = time.monotonic()
        try:
            if not _cut_now(path, wanted, small=small, limit=budget[0] if budget else None):
                return
            # watch() dates the copy, so a newer one is in a form that's open.
            copy = clips.watched(str(wanted["source"]))
            with contextlib.suppress(OSError):
                if copy.stat().st_mtime < queued:
                    copy.unlink()
        except Exception as e:
            LOG.warning("couldn't cut the clip for %s: %r", path.stem, e)
            held = (
                "Another program has the lineup or its clip open. Close it, then save the lineup."
            )
            _failed(path, wanted, held if isinstance(e, PermissionError) else str(e))
        finally:
            if budget:
                budget[0] -= time.monotonic() - began

    CUTS[path] = CUTTER.submit(run)


def _cut_now(path: Path, wanted: dict[str, Any], *, small: bool, limit: float | None) -> bool:
    video, failed = path.with_suffix(".mp4"), path.with_suffix(".failed")
    part = lineup_files.part_of(video)
    if not _wants(path, wanted) or (video.exists() and not failed.exists()):
        return False
    if limit is not None and limit < LEAST_SECS:
        msg = "The clips before this one took too long. Save the lineup to try it again."
        raise LineupError(msg)
    try:
        clips.cut(wanted, part, small=small, limit=clips.DOWNLOAD_SECS if limit is None else limit)
        jsonstore.patiently(partial(flush, part))
        with lineup_files.MOVING:
            if not _wants(path, wanted):
                return False
            if video.exists():
                lineup_files.set_aside(path)
            jsonstore.patiently(lambda: part.replace(video))
            lineup_files.gone(failed, lineup_files.aside_of(path), owner=path)
    finally:
        lineup_files.gone(part)
    return True


def _failed(path: Path, wanted: dict[str, Any], why: str) -> None:
    failed = path.with_suffix(".failed")
    with lineup_files.MOVING:
        try:
            if not _wants(path, wanted):
                return
        except OSError as e:
            LOG.warning("%s is in use, so its failed clip is taken as wanted: %r", path, e)
        try:
            jsonstore.patiently(lambda: failed.write_text(why, encoding="utf-8", errors="replace"))
        except OSError as e:
            LOG.warning("couldn't write %s: %r", failed, e)
        # Without the file, the old clip would pass for the new one.
        if failed.exists():
            lineup_files.put_back(path)


def resume_cuts(paths: list[Path] | None = None) -> None:
    """Queue the clips that were waiting or had failed when Overseer last closed."""
    if paths is None:
        lineup_files.delete_left()
    waiting: list[tuple[float, Path, dict[str, Any], bool]] = []
    for path in sorted(lineups.ROOT.glob("*/*.json")) if paths is None else paths:
        video, failed = path.with_suffix(".mp4"), path.with_suffix(".failed")
        with lineup_files.MOVING:
            try:
                lineup = lineups.read(path)
            except OSError as e:
                LOG.warning("%s is in use, so its clip waits: %r", path, e)
                _IN_USE.add(path)
                continue
            if lineup is None:
                continue
            clip = lineups.clip_of(lineup)
            if clip and failed.exists():
                lineup_files.put_back(path)
            elif video.exists() or not clip:
                lineup_files.gone(lineup_files.aside_of(path), owner=path)
            if clip and (failed.exists() or not video.exists()):
                tried = failed.stat().st_mtime if failed.exists() else math.inf
                waiting.append((tried, path, clip, bool(lineup.get("small"))))
    # The ones never tried, and then the last to fail, so that a link that
    # hangs can't use up the time before the same clips at every launch.
    waiting.sort(key=lambda one: one[0], reverse=True)
    budget = [CUT_SECS]
    for _, path, clip, small in waiting:
        cut_later(path, clip, small=small, budget=budget)


def resume_held(path: Path) -> None:
    """Queue the clip of a lineup that another program had open at launch, now that it reads."""
    if path in _IN_USE:
        _IN_USE.discard(path)
        resume_cuts([path])
