# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Appear Offline: friends see you offline, away or on mobile while you play."""

# scripts/close.ps1 finds the helper by this file's name on its command line, so
# the helper is started through here.

from __future__ import annotations

import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import Any

from offline_cert import ensure_cert
from offline_line import SPEAKS, ask_helper, helper
from offline_log import note
from offline_programs import quiet

_HELPER_STARTING = threading.Lock()
_LAUNCH_WAIT = 60.0


def _run_self(flag: str) -> None:
    here = Path(__file__).resolve()
    windowless = Path(sys.executable).with_name("pythonw.exe")
    python = str(windowless) if windowless.is_file() else sys.executable
    subprocess.Popen([python, str(here), flag], cwd=str(here.parent), **quiet(close_fds=True))


def _start_helper() -> int:
    try:
        _run_self("--helper")
    except (OSError, ValueError) as e:
        note(f"helper: it didn't start ({e})", loud=True)
        return 1
    return 0


def _own_helper_answers(wait: float = 3.0) -> bool:
    found = helper()
    if not found or found["speaks"] != SPEAKS:
        return False
    return ask_helper("status", wait=wait) is not None


def _helper_up() -> bool:
    if _own_helper_answers():
        return True
    with _HELPER_STARTING:
        if _own_helper_answers():
            return True
        try:
            _run_self("--start-helper")
        except (OSError, ValueError) as e:
            note(f"helper: it couldn't be started ({e})", loud=True)
            return False
        until = time.monotonic() + 12
        while time.monotonic() < until:
            time.sleep(0.1)
            if _own_helper_answers(wait=1.0):
                return True
    return False


def prepare() -> str | None:
    """Do the slow part of a launch ahead of it, and return why one can't go on, or None."""
    if not _helper_up():
        return "Appear Offline couldn't start its helper."
    try:
        ensure_cert()
    except RuntimeError as e:
        return str(e)
    return None


def launch() -> dict[str, Any]:
    """Restart the Riot Client through the chat proxy, showing friends the look from last time."""
    for _ in range(2):
        if not _helper_up():
            return {"ok": False, "message": "Appear Offline couldn't start its helper."}
        asked = time.monotonic()
        answer = ask_helper("launch", {"status": None}, wait=_LAUNCH_WAIT)
        if isinstance(answer, dict):
            return answer
        if time.monotonic() - asked >= _LAUNCH_WAIT - 1:
            return {
                "ok": False,
                "message": "Overseer is still restarting the Riot Client and VALORANT, which is "
                "taking longer than usual. Give it another minute.",
            }
        # A helper that was ending itself never got to it, and a new one can.
        if ask_helper("status") is not None:
            break
    return {"ok": False, "message": "Appear Offline's helper stopped part way."}


def set_enabled(*, enabled: bool) -> dict[str, Any]:
    """Hide you from friends, or show you again."""
    asked = ask_helper("switch", {"enabled": enabled})
    if asked is None:
        return {"ok": False, "message": "Appear Offline isn't running."}
    return asked


def status() -> dict[str, Any]:
    """Return whether the proxy runs, whether it carries chat, and whether it hides you."""
    asked = ask_helper("status")
    if asked is None:
        off = {"running": False, "status": "offline", "enabled": True, "connected": False}
        return {**off, "fault": None}
    if "fault" not in asked:
        # The helper of the release before says running as long as its proxy
        # is open, also for a Riot Client that signed in past it.
        asked["running"] = bool(asked.get("running") and asked.get("connected"))
    return asked


def captured_presence_private() -> dict[str, Any] | None:
    """Return your own VALORANT presence as the proxy last saw it, or None."""
    private = (ask_helper("presence") or {}).get("private")
    return private if isinstance(private, dict) else None


def _check_status() -> None:
    from unittest import mock

    from common.check import check

    old = {"speaks": SPEAKS - 1, "pid": 1, "port": 1, "key": "old"}
    with (
        mock.patch(f"{__name__}.helper", return_value=old) as found,
        mock.patch(f"{__name__}.ask_helper", return_value={"running": True}),
    ):
        check(not _own_helper_answers(), "it was sent a launch")
        found.return_value = {**old, "speaks": SPEAKS}
        check(_own_helper_answers(), "this version's own wasn't")
    for more, shows in (
        ({"connected": False}, False),
        ({"connected": True}, True),
        ({"connected": False, "fault": None}, True),
    ):
        said = {"running": True, "enabled": True, **more}
        with mock.patch(f"{__name__}.ask_helper", return_value=said):
            check(status()["running"] is shows, f"{more} showed as {not shows}")
    with mock.patch(f"{__name__}.ask_helper", return_value=None):
        check(status()["running"] is False and not set_enabled(enabled=True)["ok"])
        check(captured_presence_private() is None)


def _check_launch() -> None:
    from unittest import mock

    from common.check import check

    done = {"ok": True}
    for answers, gives, starts in (
        ([done], True, 1),
        # The helper ended itself as it was asked, and a new one is started.
        ([None, None, done], True, 2),
        ([None, {"running": False}], False, 1),
    ):
        with (
            mock.patch(f"{__name__}._helper_up", return_value=True) as upped,
            mock.patch(f"{__name__}.ask_helper", side_effect=answers),
        ):
            check(launch()["ok"] is gives and upped.call_count == starts, answers)
    with (
        mock.patch(f"{__name__}._helper_up", return_value=True) as upped,
        mock.patch(f"{__name__}.ask_helper", return_value=None),
        mock.patch("time.monotonic", side_effect=[0.0, _LAUNCH_WAIT]),
    ):
        check("still restarting" in launch()["message"], "a slow launch was called a failed one")
        check(upped.call_count == 1, "a slow launch was sent twice")


if __name__ == "__main__":
    if "--start-helper" in sys.argv:
        raise SystemExit(_start_helper())
    if "--helper" in sys.argv:
        from offline_helper import run_helper

        raise SystemExit(run_helper())
    _check_status()
    _check_launch()
    print("offline_launch self-check OK")
