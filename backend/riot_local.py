# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The Riot Client on this PC: whether it runs, its lockfile, and its own API."""

from __future__ import annotations

import base64
import math
import os
import time
from pathlib import Path
from typing import Any

import requests
from common import console_logger
from common.system import process_names
from riot_web import session

_log = console_logger("riot_client")

# What the calls to the client on this PC pass as their proxies. Windows'
# proxy setting covers 127.0.0.1 unless somebody excepts it, and a proxy on
# another machine then looks for the client there and finds nothing.
_DIRECT = {"no_proxy": "127.0.0.1"}

_RIOT_EXE = "riotclientservices.exe"
_RIOT_UP: dict[str, Any] = {"at": -math.inf, "up": False}
# Listing the processes takes about 15 ms, and every board asks a few times.
_RIOT_UP_SECS = 2.0


class ClientNotReadyError(Exception):
    """The Riot client isn't answering, or has no entitlements to hand out yet."""


def lockfile_path() -> Path:
    """Return where the client keeps its lockfile while it runs."""
    return Path(os.getenv("LOCALAPPDATA", "")) / r"Riot Games\Riot Client\Config\lockfile"


def read_lockfile() -> dict[str, Any]:
    """Return the client's lockfile, which names its port and password."""
    keys = ["name", "PID", "port", "password", "protocol"]
    try:
        text = lockfile_path().read_text(encoding="utf-8")
        return dict(zip(keys, text.split(":"), strict=True))
    except (FileNotFoundError, PermissionError, ValueError) as e:
        msg = "the Riot client is still starting"
        raise ClientNotReadyError(msg) from e


def riot_running() -> bool:
    """Return whether the client's process runs, as of the last two seconds."""
    now = time.monotonic()
    if now - _RIOT_UP["at"] >= _RIOT_UP_SECS:
        try:
            up = _RIOT_EXE in process_names()
        except OSError as e:
            _log(f"the process list failed ({e!r}), so the Riot client counts as open")
            up = True
        _RIOT_UP.update(at=now, up=up)
    return bool(_RIOT_UP["up"])


def ask_client(lockfile: dict[str, Any], endpoint: str) -> requests.Response:
    """Return a GET from the client's own API on 127.0.0.1."""
    token = base64.b64encode(("riot:" + lockfile["password"]).encode()).decode()
    try:
        return session().get(
            f"https://127.0.0.1:{lockfile['port']}{endpoint}",
            headers={"Authorization": f"Basic {token}"},
            verify=False,
            timeout=5,
            proxies=_DIRECT,
        )
    except requests.ConnectionError as e:
        # The lockfile outlives a client that crashed or was ended from
        # Task Manager, and nothing listens on the port it names.
        msg = "the Riot client isn't answering"
        raise ClientNotReadyError(msg) from e


def _self_check() -> None:
    import tempfile
    from unittest import mock

    from common.check import check

    for running in ({"explorer.exe"}, {_RIOT_EXE}):
        _RIOT_UP["at"] = -math.inf
        with mock.patch(f"{__name__}.process_names", return_value=running):
            check(riot_running() is (_RIOT_EXE in running), running)
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "lockfile"
        path.write_text("Riot Client:1:2:pw:https", encoding="utf-8")
        with mock.patch(f"{__name__}.lockfile_path", return_value=path):
            lockfile = read_lockfile()
            for text in ("Riot Client:1", None):
                if text is None:
                    path.unlink()
                else:
                    path.write_text(text, encoding="utf-8")
                try:
                    read: Any = read_lockfile()
                except ClientNotReadyError:
                    read = None
                check(read is None, f"a lockfile holding {text!r} was read")
    with mock.patch(f"{__name__}.session") as web:
        ask_client(lockfile, "/x")
        check(web.return_value.get.call_args.args == ("https://127.0.0.1:2/x",))
        check(web.return_value.get.call_args.kwargs.get("proxies") == _DIRECT)
        web.return_value.get.side_effect = requests.ConnectionError("refused")
        try:
            answered = bool(ask_client(lockfile, "/x"))
        except ClientNotReadyError:
            answered = False
        check(not answered, "a client that is gone read as a failure")
    print("riot_local self-check OK")


if __name__ == "__main__":
    _self_check()
