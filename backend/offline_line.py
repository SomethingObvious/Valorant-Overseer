# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""How the backend finds Appear Offline's helper process, and asks it things."""

from __future__ import annotations

import contextlib
import http.client
import json
import os
from pathlib import Path
from typing import Any

from common import write_atomic
from common.system import image_of
from offline_log import HOME

_HELPER_FILE = Path(os.getenv("OVERSEER_OFFLINE_HELPER_STATE", str(HOME / "helper.json")))
SPEAKS = 3


def helper() -> dict[str, Any] | None:
    """Return the pid, port, and key of the helper that runs, or None."""
    try:
        found = json.loads(_HELPER_FILE.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    fits = (
        isinstance(found, dict)
        # One from the release before still hides you, and it answers all but
        # "fault". Only a launch needs this version's own.
        and found.get("speaks") in (SPEAKS - 1, SPEAKS)
        and isinstance(found.get("port"), int)
        and 0 < found["port"] < 65536
        and isinstance(found.get("pid"), int)
        and found.get("key")
    )
    return found if fits else None


def forget_helper(key: str) -> None:
    """Delete the helper's file, if it is still the one with `key`."""
    if (helper() or {}).get("key") != key:
        return
    with contextlib.suppress(OSError):
        _HELPER_FILE.unlink()


def write_helper(port: int, key: str) -> None:
    """Say that this process is the helper, which answers on `port` to those with `key`."""
    state = {"speaks": SPEAKS, "pid": os.getpid(), "port": port, "key": key}
    if not write_atomic(str(_HELPER_FILE), state, prefix=".helper-"):
        msg = f"{_HELPER_FILE} couldn't be written, so nothing could reach the helper"
        raise OSError(msg)


def keep_helper(port: int, key: str) -> None:
    """Write the helper's file again if it has gone."""
    # An older version's helper deletes this one's file as it ends.
    with contextlib.suppress(OSError):
        if not _HELPER_FILE.exists():
            write_helper(port, key)


def ask_helper(what: str, given: dict[str, Any] | None = None, wait: float = 3.0) -> Any:
    """Return the helper's answer to `what`, or None when there is no answer."""
    found = helper()
    if not found:
        return None
    # After a restart of the PC another program can have the port, and
    # anything it says would pass for the helper's answer.
    if not Path(image_of(found["pid"])).name.lower().startswith("python"):
        forget_helper(found["key"])
        return None
    line = http.client.HTTPConnection("127.0.0.1", found["port"], timeout=wait)
    try:
        line.request(
            "POST",
            "/",
            body=json.dumps({"do": what, **(given or {})}).encode("utf-8"),
            headers={"Content-Type": "application/json", "X-Overseer-Key": found["key"]},
        )
        got = line.getresponse()
        answer = json.loads(got.read().decode("utf-8")) if got.status == 200 else None
    except ConnectionRefusedError:
        # Nothing listens there, so the helper that wrote the file was ended
        # without cleaning up. Windows takes two seconds to refuse, and the
        # status is asked for with every board.
        forget_helper(found["key"])
        return None
    except (OSError, http.client.HTTPException, ValueError):
        return None
    finally:
        line.close()
    return answer if isinstance(answer, dict) else None


def _check_file(state: Path) -> None:
    from unittest import mock

    from common.check import check

    write_helper(1, "newer")
    forget_helper("gone")
    check(state.exists(), "a newer helper's file was deleted")
    old = {"speaks": SPEAKS - 1, "pid": os.getpid(), "port": 1, "key": "old"}
    state.write_text(json.dumps(old), encoding="utf-8")
    check(helper() == old, "the last release's helper hid you unseen")
    old["speaks"] = SPEAKS + 1
    state.write_text(json.dumps(old), encoding="utf-8")
    check(helper() is None, "a newer version's helper was taken")
    forget_helper("gone")
    check(state.exists(), "a newer version's file was deleted")
    for port, taken in ((0, False), (-1, False), (65536, False), (65535, True)):
        state.write_text(json.dumps({**old, "speaks": SPEAKS, "port": port}), encoding="utf-8")
        check((helper() is not None) is taken, f"a helper on port {port} read as {not taken}")
    state.unlink()
    keep_helper(1, "mine")
    check((helper() or {}).get("key") == "mine", "a helper whose file went can't be reached")
    refusing = mock.Mock(**{"exists.side_effect": PermissionError("held")})
    with mock.patch(f"{__name__}._HELPER_FILE", refusing):
        keep_helper(1, "mine")


def _check_ask(state: Path) -> None:
    import socket
    from unittest import mock

    from common.check import check

    with socket.socket() as free:
        free.bind(("127.0.0.1", 0))
        port = free.getsockname()[1]
    write_helper(port, "gone")
    check(ask_helper("status") is None and not state.exists(), "asked again")
    write_helper(port, "rebooted")
    with (
        mock.patch(f"{__name__}.image_of", return_value="C:/other.exe"),
        mock.patch("http.client.HTTPConnection") as asked,
    ):
        check(ask_helper("status") is None and not state.exists(), "another program's")
        check(not asked.called, "it was asked")
    write_helper(port, "answers")
    with mock.patch("http.client.HTTPConnection") as asked:
        answer = asked.return_value.getresponse.return_value
        answer.read.return_value = b'{"error": "not found"}'
        for code, taken in ((404, False), (200, True)):
            answer.status = code
            check((ask_helper("status") is not None) is taken, code)


if __name__ == "__main__":
    import tempfile
    from unittest import mock as _mock

    with tempfile.TemporaryDirectory() as _tmp:
        _state = Path(_tmp) / "helper.json"
        with _mock.patch(f"{__name__}._HELPER_FILE", _state):
            _check_file(_state)
            _check_ask(_state)
    print("offline_line self-check OK")
