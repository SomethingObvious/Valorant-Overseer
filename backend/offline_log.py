# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Where Appear Offline keeps its files, and the log it writes there."""

from __future__ import annotations

import contextlib
import os
import time
from pathlib import Path

from common import console_logger
from overseerlog import redact

HOME = Path(os.getenv("LOCALAPPDATA", str(Path.home()))) / "Valorant Overseer" / "offline"
_LOG = HOME / "engine.log"

_say = console_logger("offline")


def note(text: str, *, loud: bool = False) -> None:
    """Add a line to engine.log, and print it too when it is `loud`."""
    # ValueError is the UnicodeEncodeError a lone surrogate from Riot raises,
    # and this is where failures go, so it can't fail itself.
    try:
        _LOG.parent.mkdir(parents=True, exist_ok=True)
        # The helper can run for weeks between proxy starts, which clear it.
        mode = "w" if _LOG.is_file() and _LOG.stat().st_size > 2_000_000 else "a"
        with _LOG.open(mode, encoding="utf-8") as log:
            log.write(redact(f"{time.strftime('%H:%M:%S')} {text}\n"))
    except (OSError, ValueError):
        pass
    if loud:
        with contextlib.suppress(OSError, ValueError):
            _say(text)


def clear_log() -> None:
    """Empty engine.log, for a proxy that starts."""
    with contextlib.suppress(OSError):
        _LOG.parent.mkdir(parents=True, exist_ok=True)
        _LOG.write_text("", encoding="utf-8")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    from common.check import check

    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "offline" / "engine.log"
        with mock.patch(f"{__name__}._LOG", log):
            note("Bearer abcdefghijklmnop")
            written = log.read_text(encoding="utf-8")
            check("Bearer" in written and "abcdefghijklmnop" not in written, "a token was logged")
            note("half of an emoji, \ud83d")
            clear_log()
            check(log.read_text(encoding="utf-8") == "", "a new proxy kept the old lines")
    print("offline_log self-check OK")


if __name__ == "__main__":
    _self_check()
