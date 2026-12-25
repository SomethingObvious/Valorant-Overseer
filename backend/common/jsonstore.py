# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The JSON stores under backend/data, each a dict that is read once and rewritten whole."""

from __future__ import annotations

import contextlib
import json
import msvcrt
import os
import tempfile
import time
from pathlib import Path
from typing import TYPE_CHECKING, Any

if TYPE_CHECKING:
    from collections.abc import Callable

_DATA_DIR = Path(__file__).resolve().parent.parent / "data"
_SWEPT: set[tuple[Path, str]] = set()


def _warn(msg: str) -> None:
    try:
        import overseerlog
    except ImportError:
        return
    overseerlog.get_logger("backend").warning(msg)


def data_path(name: str) -> str:
    """Path to a file in backend/data. The directory may not exist yet."""
    return str(_DATA_DIR / name)


def read_json(path: str, default: Any) -> Any:
    """Return the parsed file, or `default` if it is missing or damaged.

    One that Windows won't open or read raises its OSError, and stays where it is.
    """
    # A corrupt store is not worth refusing to launch over, so the app starts
    # from `default`. The file goes aside first, because the next save would
    # write `default` over the only copy of it.
    for attempt in range(6):
        opened = False
        try:
            # Notepad and PowerShell can put a byte order mark in front.
            with Path(path).open(encoding="utf-8-sig") as fh:
                opened = True
                return json.load(fh)
        except FileNotFoundError:
            return default
        except PermissionError as e:
            # Antivirus or a sync tool holding the file is not a corrupt
            # store, and reading it as empty would get it saved over. That
            # rarely lasts, and when it does the error stops whoever asked.
            # One that opens and still can't be read has some of its bytes
            # locked, or is on a bad spot of the drive, which Python reports
            # the same way.
            if attempt >= 4:
                if not opened or _locked(path):
                    raise
                if attempt == 5:
                    return _set_aside(path, default, e)
                # A lock may have ended since, so it is read once more.
                continue
            _warn(f"store {path} is locked, trying again: {e!r}")
            time.sleep(0.2 * (attempt + 1))
        except (ValueError, RecursionError) as e:
            return _set_aside(path, default, e)
    return default


def opened[T](path: str, load: Callable[[Any], T]) -> tuple[T, bool]:
    """Return what `load` makes of the file, and whether it may be saved over.

    One that can't be opened gives what `load` makes of None, and isn't to be saved over.
    """
    try:
        return load(read_json(path, None)), True
    except OSError as e:
        _warn(f"{path} is in use, so nothing is saved to it until a restart: {e!r}")
        return load(None), False


def file_time(path: Path) -> float:
    """Return when a file was last written, or 0.0 when that can't be told."""
    try:
        return path.stat().st_mtime
    except OSError:
        return 0.0


def _locked(path: str) -> bool:
    # Windows refuses a lock over another program's, and gives one over a bad
    # spot, since a lock never touches the drive.
    try:
        with Path(path).open("rb") as fh:
            size = max(1, os.fstat(fh.fileno()).st_size)
            msvcrt.locking(fh.fileno(), msvcrt.LK_NBLCK, size)
            msvcrt.locking(fh.fileno(), msvcrt.LK_UNLCK, size)
    except OSError:
        return True
    return False


def _set_aside(path: str, default: Any, e: Exception) -> Any:
    kept = f"{path}.unreadable-{time.strftime('%Y%m%d-%H%M%S')}"
    # rename rather than replace, because on Windows rename refuses to write
    # over a file that is already there. Its error stops the reader, whose next
    # save would write over a file that stayed.
    patiently(lambda: Path(path).rename(kept))
    _warn(f"unreadable store {path} moved to {kept}: {e!r}")
    return default


def _sweep(folder: Path, prefix: str) -> None:
    # A process that ends in the middle of a save leaves its temporary file.
    if (folder, prefix) in _SWEPT:
        return
    _SWEPT.add((folder, prefix))
    old = time.time() - 3600
    with contextlib.suppress(OSError):
        for left in folder.glob(f"{prefix}*.tmp"):
            if 0 < file_time(left) < old:
                left.unlink(missing_ok=True)


def patiently(action: Callable[[], object]) -> None:
    """Run `action`, trying again while another program has its file open."""
    # Windows refuses to replace, move or delete a file somebody else is
    # reading, and antivirus and sync tools do that for a moment to new files.
    for wait in (0.2, 0.4, 0.8):
        try:
            action()
        except PermissionError:
            time.sleep(wait)
        else:
            return
    action()


def write_atomic(
    path: str, data: Any, *, prefix: str, durable: bool = True, wait: bool = True
) -> bool:
    """Write `data` as JSON to `path` through a temp file, and return False if that fails.

    Without `wait`, a file that another program has open is left for the next save.
    """
    try:
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        _sweep(Path(path).parent, prefix)
        fd, tmp = tempfile.mkstemp(dir=str(Path(path).parent), prefix=prefix, suffix=".tmp")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                json.dump(data, fh, ensure_ascii=False, separators=(",", ":"))
                # NTFS keeps the rename through a power cut but not the data,
                # so an unsynced file can come back empty.
                if durable:
                    fh.flush()
                    os.fsync(fh.fileno())
            if wait:
                patiently(lambda: Path(tmp).replace(path))
            else:
                Path(tmp).replace(path)
            return True
        finally:
            if Path(tmp).exists():
                with contextlib.suppress(OSError):
                    Path(tmp).unlink()
    except Exception as e:
        # A failed save must not take down the thread that asked for it,
        # whatever the reason.
        if wait or not isinstance(e, PermissionError):
            _warn(f"could not save {path}: {e!r}")
        return False
