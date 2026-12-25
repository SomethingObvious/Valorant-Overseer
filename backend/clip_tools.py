# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Finds the programs that clips need, yt-dlp and FFmpeg, and runs them."""

from __future__ import annotations

import contextlib
import logging
import os
import shutil
import subprocess
import time
from pathlib import Path

from common.check import check, refused, until
from common.system import TASKKILL, end_with_us

from lineups import LineupError

_TOOLS = {"ytdlp": "yt-dlp", "ffmpeg": "ffmpeg", "ffplay": "ffplay"}
_GET_THEM = "Update Clip Tools in the window's settings installs it."
_MISSING = {
    "ytdlp": f"yt-dlp isn't installed, so clips can't come from a link. {_GET_THEM}",
    "ffmpeg": f"ffmpeg isn't installed, so clips can't be cut. {_GET_THEM}",
    "ffplay": f"ffplay isn't installed, so clips play without sound. {_GET_THEM}",
}
# Where winget puts the programs it installs: a link, or without Developer
# Mode the package folder itself. These come first, since they are the copies
# Update Clip Tools keeps current and an older one installed some other way
# can sit ahead of them on PATH, which a running backend also wouldn't have
# picked up yet.
_WINGET = Path(os.environ.get("LOCALAPPDATA", "")) / "Microsoft" / "WinGet"


def tools() -> dict[str, bool]:
    """Which of the three programs a clip needs are installed."""
    return {name: bool(which(exe)) for name, exe in _TOOLS.items()}


def which(exe: str) -> str | None:
    """Return the path of a program, or None when it isn't installed."""
    linked = _WINGET / "Links" / f"{exe}.exe"
    if linked.is_file():
        return str(linked)
    packages = _WINGET / "Packages"
    found = [*packages.glob(f"*/{exe}.exe"), *packages.glob(f"*/*/bin/{exe}.exe")]
    if found:
        return str(max(found, key=lambda path: path.stat().st_mtime))
    # Only a real program. A .bat or .cmd of that name runs through cmd, which
    # takes an & in a link for the start of another command.
    return shutil.which(f"{exe}.exe")


def tool(name: str) -> str:
    """Return the path of a tool, or say how to install it."""
    found = which(_TOOLS[name])
    if not found:
        raise LineupError(_MISSING[name])
    return found


def run(command: list[str], timeout: float) -> subprocess.CompletedProcess[str]:
    """Run a tool to its end, or stop it and all it started after `timeout` seconds."""
    try:
        running = subprocess.Popen(
            command,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
    except (OSError, ValueError) as e:
        msg = f"{Path(command[0]).stem} couldn't start: {e}"
        raise LineupError(msg) from e
    end_with_us(running.pid)
    try:
        out, err = running.communicate(timeout=timeout)
    except subprocess.TimeoutExpired as e:
        # yt-dlp.exe is a launcher, and ending only that leaves the download
        # running with these pipes open.
        with contextlib.suppress(OSError, subprocess.SubprocessError):
            subprocess.run(
                [TASKKILL, "/T", "/F", "/PID", str(running.pid)],
                capture_output=True,
                timeout=10,
                creationflags=subprocess.CREATE_NO_WINDOW,
                check=False,
            )
            running.communicate(timeout=10)
        msg = f"{Path(command[0]).stem} took over {round(timeout)} seconds and was stopped."
        raise LineupError(msg) from e
    return subprocess.CompletedProcess(command, running.returncode, out, err)


def last_line(stderr: str | None, otherwise: str = "no reason given") -> str:
    """Return the last thing a tool said, which is why it failed."""
    said = (stderr or "").strip().splitlines()
    return said[-1] if said else otherwise


def _check_stopped() -> None:
    import sys

    # A launcher that starts the real program, as yt-dlp.exe does.
    inner = "import time; time.sleep(60)"
    outer = f"import subprocess, sys; subprocess.run([sys.executable, '-c', {inner!r}])"
    began = time.monotonic()
    said = refused(lambda: run([sys.executable, "-c", outer], 2), LineupError)
    check("was stopped" in said, said)
    check(time.monotonic() - began < 15, "the program behind a launcher kept the cutter waiting")


def _check_found(tmp: Path) -> None:
    from unittest import mock

    wrapper = tmp / "path"
    wrapper.mkdir()
    (wrapper / "yt-dlp.cmd").write_text("@exit /b 0\r\n", encoding="ascii")
    with (
        mock.patch(f"{__name__}._WINGET", tmp / "winget"),
        mock.patch.dict(os.environ, {"PATH": str(wrapper)}),
    ):
        check(which("yt-dlp") is None, "a batch file was taken for yt-dlp")


def _check_job(tmp: Path) -> None:
    """End a process that runs a tool, and wait for the tool to end with it."""
    import sys

    from common.system import parents

    told = tmp / "pid.txt"
    python = str(Path(sys.base_prefix) / "python.exe")
    tool = "import os, pathlib, sys, time; "
    tool += "pathlib.Path(sys.argv[1]).write_text(str(os.getpid())); time.sleep(60)"
    ours = f"import clip_tools; clip_tools.run([{python!r}, '-c', {tool!r}, {str(told)!r}], 60)"
    backend = subprocess.Popen(
        [sys.executable, "-c", ours],
        cwd=Path(__file__).parent,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    try:
        until(lambda: told.exists() and told.read_text(), 30)
        pid = int(told.read_text())
    finally:
        backend.kill()
        backend.wait()
    check(until(lambda: pid not in parents()), "a tool went on after the backend ended")


def _self_check() -> None:
    import tempfile

    _check_stopped()
    with tempfile.TemporaryDirectory() as tmp:
        _check_found(Path(tmp))
        _check_job(Path(tmp))
    print("clip tools self-check OK (a batch file, a tool that hangs, and one left behind)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
