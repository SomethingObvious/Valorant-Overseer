# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Riot's programs on this PC: where they are, what runs, and how to close and open them."""

from __future__ import annotations

import json
import os
import re
import subprocess
import time
from pathlib import Path
from typing import Any

from common.system import NETSTAT, TASKKILL, image_of, programs
from offline_log import note

_CLOSE_WAIT = 10.0
_INSTALLS = (
    Path(os.getenv("PROGRAMDATA", r"C:\ProgramData")) / "Riot Games" / "RiotClientInstalls.json"
)
_RIOT_EXES = (
    "RiotClientServices.exe",
    "VALORANT.exe",
    "VALORANT-Win64-Shipping.exe",
    "RiotClientCrashHandler.exe",
)


def quiet(**more: Any) -> dict[str, Any]:
    """Return the Popen options of a program with no console that runs at normal priority."""
    # The backend runs below normal, and a child given no class of its own
    # takes that, so the Riot Client and VALORANT would run below it too.
    return {
        "stdin": subprocess.DEVNULL,
        "stdout": subprocess.DEVNULL,
        "stderr": subprocess.DEVNULL,
        "creationflags": subprocess.CREATE_NO_WINDOW | subprocess.NORMAL_PRIORITY_CLASS,
        **more,
    }


def client_path() -> str | None:
    """Return where the Riot Client is installed, or None."""
    try:
        installs = json.loads(_INSTALLS.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    paths = [installs.get(k) for k in ("rc_default", "rc_live", "rc_beta")]
    return next((p for p in paths if isinstance(p, str) and Path(p).is_file()), None)


def is_client(pid: int) -> bool:
    """Return whether `pid` is a Riot Client."""
    return Path(image_of(pid)).name.lower() == _RIOT_EXES[0].lower()


def client_on(port: int) -> int:
    """Return the pid of the Riot Client that holds `port` on this PC, or 0."""
    try:
        out = subprocess.run(
            [NETSTAT, "-ano", "-p", "TCP"],
            capture_output=True,
            timeout=10,
            creationflags=subprocess.CREATE_NO_WINDOW,
            check=False,
        ).stdout.decode("ascii", "replace")
    except (OSError, subprocess.SubprocessError) as e:
        note(f"config: who asked couldn't be told ({e!r})")
        return 0
    held = re.findall(rf"^\s*TCP\s+127\.0\.0\.1:{port}\s+\S+\s+\S+\s+(\d+)\s*$", out, re.MULTILINE)
    return next((pid for pid in map(int, held) if is_client(pid)), 0)


def riot_pids() -> list[int]:
    """Return the pid of each of Riot's programs in this Windows session."""
    # The Riot Client is first, since it starts the others.
    running = programs().items()
    return [pid for exe in _RIOT_EXES for pid, name in running if name == exe.lower()]


def close_riot() -> bool:
    """End Riot's programs in this Windows session, and return whether the client is gone."""
    until = time.monotonic() + _CLOSE_WAIT
    while pids := riot_pids():
        if time.monotonic() >= until:
            # VALORANT can take longer to go, and with the client already
            # closed, stopping here would leave nothing open.
            return not any(is_client(pid) for pid in pids)
        try:
            subprocess.run(
                [TASKKILL, "/F", *(word for pid in pids for word in ("/PID", str(pid)))],
                capture_output=True,
                timeout=10,
                creationflags=subprocess.CREATE_NO_WINDOW,
                check=False,
            )
        except (OSError, subprocess.SubprocessError) as e:
            note(f"launch: closing Riot's programs failed ({e!r})")
        time.sleep(0.5)
    return True


def open_client(path: str, config_port: int | None) -> int:
    """Open the Riot Client at `path` with its config from here, and return its pid."""
    hidden = subprocess.STARTUPINFO()
    hidden.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    hidden.wShowWindow = subprocess.SW_HIDE
    asks = [
        f"--client-config-url=http://127.0.0.1:{config_port}",
        "--launch-product=valorant",
        "--launch-patchline=live",
    ]
    pid = subprocess.Popen([path, *asks], **quiet(startupinfo=hidden)).pid
    note("launch: started the Riot Client with " + " ".join(asks))
    return pid


class Client:
    """The Riot Client that takes its chat from here."""

    # One opened from its own icon talks to Riot directly, and friends see that
    # one online.
    def __init__(self) -> None:
        """Start with no client."""
        self.pid = 0
        # Whether it got a config that names a chat host.
        self.told_host = False
        # Why it can't find chat through here until it restarts, when the
        # config it last asked for is the reason.
        self.stranded: str | None = None

    def is_open(self) -> bool:
        """Return whether it still runs."""
        return is_client(self.pid)

    def forget_closed(self) -> None:
        """Forget its pid once it has closed."""
        # Windows can give the pid of a closed client to another one, which
        # talks to Riot directly. A launch can set a new pid meanwhile.
        gone = self.pid
        if gone and not is_client(gone) and self.pid == gone:
            self.pid = 0


def _self_check() -> None:
    from unittest import mock

    from common.check import check

    running = {4: "explorer.exe", 9: "valorant.exe", 5: "riotclientservices.exe"}
    with (
        mock.patch("time.monotonic", side_effect=range(1000, 9000)),
        mock.patch("time.sleep"),
        mock.patch("subprocess.run") as ended,
        mock.patch(f"{__name__}.programs", return_value=running) as listed,
        mock.patch(f"{__name__}.is_client", side_effect=lambda pid: pid == 5),
    ):
        check(not close_riot(), "a client that stayed open counted as closed")
        check(ended.call_args.args[0][1:] == ["/F", "/PID", "5", "/PID", "9"], ended.call_args)
        listed.return_value = {9: "valorant.exe"}
        check(close_riot(), "a slow VALORANT left the closed client closed")
        listed.side_effect = [running, {4: "explorer.exe"}]
        check(close_riot(), "programs that took a moment to close")

    with mock.patch("subprocess.Popen") as opened:
        opened.return_value.pid = 71
        with mock.patch(f"{__name__}.note"):
            check(open_client("client.exe", 5011) == 71, "the client that opened isn't known")
        check("--client-config-url=http://127.0.0.1:5011" in opened.call_args.args[0])

    images = {71: f"C:/Riot Games/{_RIOT_EXES[0]}"}
    client = Client()
    client.pid = 71
    with mock.patch(f"{__name__}.image_of", side_effect=lambda pid: images.get(pid, "")):
        client.forget_closed()
        check(client.pid == 71 and client.is_open(), "a client that is open was forgotten")
        gone = images.pop(71)
        client.forget_closed()
        images[71] = gone
        check(not client.is_open(), "a new client passed for the old one by its pid")
    print("offline_programs self-check OK")


if __name__ == "__main__":
    _self_check()
