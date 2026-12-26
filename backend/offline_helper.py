# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The helper process, which holds Appear Offline's proxy for as long as Riot's programs run."""

from __future__ import annotations

import functools
import json
import os
import secrets
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any

from offline_line import forget_helper, keep_helper, write_helper
from offline_log import note
from offline_programs import riot_pids
from offline_proxy import Proxy
from offline_restart import restart_riot

# How long Riot's programs are closed for before the helper ends.
_LINGER = 45


def _riot_open() -> bool:
    # This catches everything because the helper never ends if the watch
    # thread dies. Not knowing counts as open, so the helper stays when in
    # doubt.
    try:
        return bool(riot_pids())
    except Exception as e:
        note(f"helper: the process list failed ({e!r}), so Riot counts as open")
        return True


class _ProxyHost:
    def __init__(self) -> None:
        self.key = secrets.token_urlsafe(32)
        self.proxy = Proxy()
        # Held through a launch, so the helper doesn't end itself in the middle
        # of one.
        self.launching = threading.Lock()

    def answer(self, asked: dict[str, Any]) -> dict[str, Any]:
        what = str(asked.get("do"))
        if what == "status":
            return self.proxy.status()
        if what == "launch":
            with self.launching:
                # The launch this one waited for can have done it already.
                if self.proxy.running():
                    return self.proxy.switch(enabled=True)
                return restart_riot(self.proxy, asked.get("status"))
        if what == "switch":
            return self.proxy.switch(enabled=bool(asked.get("enabled", True)))
        if what == "presence":
            return {"private": self.proxy.relay.own_private()}
        return {"ok": False, "message": "The helper doesn't know that."}

    def watch(self, server: ThreadingHTTPServer) -> None:
        closed_at: float | None = None
        while True:
            time.sleep(10)
            now = time.monotonic()
            keep_helper(server.server_address[1], self.key)
            if self.proxy.up:
                # Whatever fails here, this thread is what ends the helper.
                try:
                    self.proxy.upkeep()
                except Exception as e:
                    note(f"helper: its upkeep failed ({e!r})")
            # Nothing depends on a helper whose launch was refused.
            if self.launching.locked() or (self.proxy.up and _riot_open()):
                closed_at = None
                continue
            closed_at = closed_at or now
            if now - closed_at >= _LINGER:
                note("helper: Riot and VALORANT are closed, so the helper ends")
                server.shutdown()
                return


class _Questions(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def __init__(self, host: _ProxyHost, *args: Any) -> None:
        self.host = host
        super().__init__(*args)

    def log_message(self, *_args: Any) -> None:
        """Quiet, as engine.log says what matters."""

    def answer(self, code: int, body: dict[str, Any]) -> None:
        data = json.dumps(body).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self) -> None:
        sent = str(self.headers.get("X-Overseer-Key") or "")
        if self.path != "/" or not secrets.compare_digest(sent.encode(), self.host.key.encode()):
            self.answer(403, {"ok": False, "message": "Not for you."})
            return
        try:
            size = min(int(self.headers.get("Content-Length") or 0), 1 << 20)
            result = self.host.answer(json.loads(self.rfile.read(size).decode("utf-8")))
        except Exception as e:
            note(f"helper: a question failed ({e!r})")
            result = {"ok": False, "message": str(e)}
        self.answer(200, result)


def run_helper() -> int:
    """Answer the backend's questions until Riot's programs have closed."""
    host = _ProxyHost()
    server = ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(_Questions, host))
    write_helper(server.server_address[1], host.key)
    note(f"helper: up as {os.getpid()} on {server.server_address[1]}")
    threading.Thread(target=host.watch, args=(server,), name="offline-watch", daemon=True).start()
    try:
        server.serve_forever(poll_interval=0.5)
    finally:
        server.server_close()
        forget_helper(host.key)
    return 0


def _check_watch() -> None:
    from unittest import mock

    from common.check import check
    from offline_line import helper as written

    clock = [1000.0]
    host = _ProxyHost()

    def tick(seconds: float) -> None:
        clock[0] += seconds
        if clock[0] == 1500:
            host.launching.release()

    server = mock.Mock(server_address=("127.0.0.1", 1))
    host.launching.acquire()
    host.proxy.up = True
    with (
        mock.patch("time.monotonic", side_effect=lambda: clock[0]),
        mock.patch("time.sleep", side_effect=tick),
        mock.patch(f"{__name__}._riot_open", return_value=False) as still_open,
        mock.patch.object(host.proxy, "upkeep", side_effect=OSError("no roots")) as tended,
    ):
        host.watch(server)
        check(server.shutdown.called and clock[0] >= 1545, f"ended {clock[0] - 1500} s after")
        check(tended.called, "a certificate that runs out isn't renewed")
        key = (written() or {}).get("key")
        check(key == host.key, "a helper whose file went can't be reached")
        # A launch that was refused never brought the proxy up.
        server.shutdown.reset_mock()
        still_open.return_value, clock[0] = True, 2000.0
        host.proxy.up = False
        host.watch(server)
        check(server.shutdown.called, "a helper nothing uses stayed for the Riot Client")
        check(clock[0] <= 2060, f"it stayed for {clock[0] - 2000} s, and setup says a minute")


def _check_second_launch() -> None:
    from unittest import mock

    from common.check import check

    host = _ProxyHost()
    host.proxy.up = True
    host.proxy.relay.links.append(mock.Mock(listed=True))
    with (
        mock.patch(f"{__name__}.restart_riot") as restarts,
        mock.patch.object(host.proxy.relay, "set_look", return_value={"ok": True}) as shown,
    ):
        check(host.answer({"do": "launch"})["ok"] and shown.called)
        check(not restarts.called, "the Riot Client that just opened was closed again")


def _check_answers() -> None:
    from unittest import mock

    from common.check import check, until
    from offline_line import ask_helper
    from offline_line import helper as written

    ended = threading.Thread(target=run_helper, daemon=True)
    stop = threading.Event()

    def watch(_helper: _ProxyHost, server: ThreadingHTTPServer) -> None:
        stop.wait(20)
        server.shutdown()

    launched = {"ok": True, "message": "Starting"}
    with (
        mock.patch.object(_ProxyHost, "watch", watch),
        mock.patch(f"{__name__}.restart_riot", return_value=launched) as restarts,
    ):
        ended.start()
        check(until(lambda: written() is not None), "the helper never said where it is")
        off = {"running": False, "status": "offline", "enabled": True, "connected": False}
        check(ask_helper("status") == {**off, "fault": None}, "the status changed its shape")
        check(ask_helper("presence") == {"private": None})
        check(ask_helper("switch", {"enabled": False})["ok"] is False)
        check(ask_helper("launch", {"status": "away"}) == launched)
        check(restarts.call_args.args[1] == "away", restarts.call_args)
        check("know" in ask_helper("dance")["message"])
        stranger = mock.Mock(path="/", headers={"X-Overseer-Key": "bad"}, host=_ProxyHost())
        _Questions.do_POST(stranger)
        check(stranger.answer.call_args.args[0] == 403, "a wrong key was answered")
        stop.set()
        ended.join(5)
    check(not ended.is_alive() and written() is None, "a helper that ended left its file")


def _self_check() -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch("offline_log._LOG", Path(tmp) / "engine.log"),
        mock.patch("offline_line._HELPER_FILE", Path(tmp) / "helper.json"),
    ):
        _check_watch()
        Path(tmp, "helper.json").unlink()
        _check_second_launch()
        _check_answers()
    print("offline_helper self-check OK")


if __name__ == "__main__":
    _self_check()
