# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Moves and deletes the clips and pictures of lineups, and keeps those another lineup names."""

from __future__ import annotations

import contextlib
import json
import os
import secrets
import threading
from functools import partial
from pathlib import Path
from typing import TYPE_CHECKING, Any

import overseerlog
from common import jsonstore

import lineups
from lineups import LineupError

if TYPE_CHECKING:
    from collections.abc import Iterator

LOG = overseerlog.get_logger("lineups")

# Held while a clip's files change places, so a cut can't land between a save
# looking for the old clip and moving it. It is also held from the look at who
# names a file to its delete, so that no save can name it in between.
MOVING = threading.RLock()

# In the lineups folder, the files still to be deleted, since a program held them
# or a lineup file might name them, each with the number Windows gave it.
_LEFT = "leftovers.json"
# These say how a cut is going, and are never what a lineup names.
_PASSING = (".part.mp4", ".failed")


def part_of(video: Path) -> Path:
    """Return where a clip is while it is being cut."""
    return video.with_name(f"{video.stem}.part.mp4")


def aside_of(path: Path) -> Path:
    """Return where a lineup's old clip waits for its new one."""
    return path.with_suffix(".old.mp4")


def set_aside(path: Path) -> None:
    """Move a lineup's clip to where it waits for the new one."""
    gone(aside_of(path), owner=path)
    jsonstore.patiently(lambda: path.with_suffix(".mp4").replace(aside_of(path)))


@contextlib.contextmanager
def replacing(path: Path, *, moving: bool) -> Iterator[None]:
    """Hold a lineup's clip aside while its file is saved or deleted."""
    # `moving` puts the clip aside until its new cut is in place, since what it
    # was cut from can be gone by then, and back again if the save is refused.
    moved = moving and path.with_suffix(".mp4").exists()
    if moved:
        try:
            set_aside(path)
        except PermissionError as e:
            msg = "Another program has this lineup's clip open. Close it and try again."
            raise LineupError(msg) from e
    try:
        yield
    except Exception:
        if moved:
            put_back(path)
        raise


def put_back(path: Path) -> None:
    """Return a lineup's old clip to its place, unless a clip is there."""
    video, aside = path.with_suffix(".mp4"), aside_of(path)
    if video.exists() or not aside.exists():
        return
    try:
        jsonstore.patiently(lambda: aside.replace(video))
    except OSError as e:
        LOG.warning("couldn't put the old clip back, so the next launch does: %r", e)


def gone(*files: Path, owner: Path | None = None) -> None:
    """Delete the files that no lineup but `owner` names, and leave the rest for later."""
    for file in files:
        if file.name.endswith(_PASSING):
            _unlink(file)
    there = [file for file in files if not file.name.endswith(_PASSING) and file.exists()]
    if not there:
        return
    with MOVING:
        told = _told()
        for file in there:
            if _free(file, owner, told):
                _unlink(file)
            else:
                _remember(_keep(file))


def delete_left() -> None:
    """Delete what had to stay before and is free now."""
    with MOVING:
        try:
            left = _left()
        except OSError as e:
            LOG.warning("couldn't look at what is still to be deleted: %r", e)
            return
        if not left:
            return
        told = _told()
        still = {name: number for name, number in left.items() if _stays(name, number, told)}
        if still != left:
            jsonstore.write_atomic(str(lineups.ROOT / _LEFT), still, prefix=".left-")


def _left() -> dict[str, int]:
    left = jsonstore.read_json(str(lineups.ROOT / _LEFT), {})
    return left if isinstance(left, dict) else {}


def _stays(name: str, number: int, told: dict[str, list[str] | bytes | None]) -> bool:
    """Delete one that was left when it is free, and return whether it is still to be deleted."""
    file = lineups.ROOT / name
    path = _lineup_of(file)
    kept = ".kept-" in file.name
    try:
        # One that a sync tool has brought since has another number.
        if file.stat().st_ino != number:
            return False
        if file.suffix != ".png" and not kept and any(path.parent.glob(f"{path.name}*")):
            # Its lineup came back.
            return False
        if not _free(file, path if kept else None, told):
            return True
        file.unlink()
    except FileNotFoundError:
        return False
    except OSError:
        return True
    return False


def _lineup_of(clip: Path) -> Path:
    return clip.with_name(f"{clip.name.split('.')[0]}.json")


def _unlink(file: Path) -> None:
    try:
        jsonstore.patiently(partial(file.unlink, missing_ok=True))
    except OSError as e:
        LOG.warning("couldn't delete %s, so the next launch does: %r", file, e)
        _remember(file)


def _remember(file: Path) -> None:
    with MOVING:
        try:
            left = {**_left(), file.relative_to(lineups.ROOT).as_posix(): file.stat().st_ino}
        except OSError as e:
            LOG.warning("%s is left on disk for good: %r", file, e)
            return
        jsonstore.write_atomic(str(lineups.ROOT / _LEFT), left, prefix=".left-")


def _keep(file: Path) -> Path:
    # A clip that is aside would be put back for its lineup after a failed cut,
    # so it goes to a name of its own, or to its place once the lineup is gone.
    path = _lineup_of(file)
    if file != aside_of(path):
        return file
    kept = file.with_name(f"{path.stem}.kept-{secrets.token_hex(3)}.mp4")
    if not path.exists() and not path.with_suffix(".mp4").exists():
        kept = path.with_suffix(".mp4")
    try:
        jsonstore.patiently(lambda: file.rename(kept))
    except OSError as e:
        LOG.warning("couldn't move %s, which another lineup names: %r", file, e)
        return file
    return kept


def _full(path: object) -> str:
    return os.path.normcase(os.path.normpath(Path(str(path)).absolute()))


def _place(file: Path) -> str:
    # A clip is named by the place it was cut to, wherever it has been moved.
    return _full(_lineup_of(file).with_suffix(".mp4") if file.suffix == ".mp4" else file)


def _told() -> dict[str, list[str] | bytes | None]:
    """Return what each lineup file names, by its path."""
    files = lineups.ROOT.glob("*/*.json*")
    return {_full(f): _names_in(f) for f in files if not f.name.startswith("drawing.json")}


def _free(file: Path, owner: Path | None, told: dict[str, list[str] | bytes | None]) -> bool:
    # A clip that was kept can also have been picked for another lineup.
    places = {_place(file), _full(file)}
    # What was set aside as unreadable is the owner's too.
    ours = _full(owner) if owner else None
    return not any(
        _may_name(path, names, place)
        for path, names in told.items()
        for place in places
        if path.partition(".unreadable-")[0] != ours
    )


def _may_name(path: str, names: list[str] | bytes | None, place: str) -> bool:
    if names is None:
        return True
    if isinstance(names, list):
        return place in names
    # A damaged one keeps what was made under its id, and what its text still
    # names, in whichever map's folder that is.
    own = path.partition(".json")[0]
    made = place == f"{own}.mp4" or place.startswith(f"{own}-pic-")
    return made or Path(place).name.encode() in names


def _names_in(file: Path) -> list[str] | bytes | None:
    """Return the files a lineup file names, its text when damaged, or None when it won't open."""
    # Not through read_json(), which waits for a file and moves a damaged one. A
    # sync tool's conflict copy counts, though its id isn't its file's name.
    try:
        raw = file.read_bytes()
    except FileNotFoundError:
        return []
    except OSError:
        return None
    try:
        lineup = json.loads(raw)
    except (ValueError, RecursionError):
        # One that was set aside stays for good, so it can't keep every file.
        return None if file.suffix.lower() == ".json" else raw.lower()
    names = _names_of(lineup) if isinstance(lineup, dict) else []
    return [_full(file.parent / name) for name in names]


def _names_of(lineup: dict[str, Any]) -> list[str]:
    images = lineup.get("images")
    names = [n for n in images if isinstance(n, str)] if isinstance(images, list) else []
    cuts = [c for c in (lineup.get("clip"), lineup.get("cut")) if isinstance(c, dict) and c]
    if cuts:
        names.append(f"{lineup.get('id')}.mp4")
    # A lineup can also be cut from the clip of another.
    return names + [str(c["source"]).strip() for c in cuts if c.get("source")]
