# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Reads backend/.env without python-dotenv."""

from __future__ import annotations

import math
import os
import sys
from typing import TYPE_CHECKING

from common.jsonstore import _warn, patiently

if TYPE_CHECKING:
    from pathlib import Path


def _say(note: str) -> None:
    print(f"[env] {note}", file=sys.stderr, flush=True)
    # The window starts the backend with no stderr, so only the log keeps it.
    _warn(note)


def env_number(
    name: str, default: float, *, low: float = -math.inf, high: float = math.inf
) -> float:
    """Return the number in the environment variable `name`, or `default`."""
    raw = os.environ.get(name, "").strip()
    if not raw:
        return default
    try:
        value = float(raw)
    except ValueError:
        value = math.nan
    if low <= value <= high:
        return value
    _say(f"{name} is {raw!r}, which isn't a number it can be, so {default:g} is used")
    return default


def _lines(path: Path) -> list[str]:
    # utf-8-sig because Notepad writes a byte order mark, which would
    # otherwise be the start of the first key's name.
    read: list[str] = []
    patiently(lambda: read.append(path.read_text(encoding="utf-8-sig", errors="replace")))
    return read[0].splitlines()


def load_env(*paths: Path) -> None:
    """Populate os.environ from KEY=VALUE files, first file wins."""
    for path in paths:
        # A Python environment can be a folder of this name.
        if not path.is_file():
            continue
        try:
            lines = _lines(path)
        except OSError as e:
            _say(f"{path} couldn't be read, so its settings aren't used: {e!r}")
            continue
        for number, raw in enumerate(lines, 1):
            line = raw.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            key, _, value = line.partition("=")
            # setdefault, so a variable already set by start.ps1 or the user's
            # shell outranks the file. That is how the launcher passes WS_PORT
            # down to a child that reads the same .env.
            try:
                os.environ.setdefault(key.strip(), value.strip().strip('"').strip("'"))
            except (OSError, ValueError):
                # A divider of equals signs has no name, and a file saved as
                # UTF-16 has null characters in it.
                _say(f"line {number} of {path} isn't a setting, so it is skipped")
