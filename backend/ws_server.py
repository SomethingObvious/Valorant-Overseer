# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The bridge the window reads the board through, a WebSocket on 127.0.0.1."""

from __future__ import annotations

import asyncio
import hmac
import json
import math
import secrets
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from http import HTTPStatus
from typing import TYPE_CHECKING, Any

import board_pulse
import overseerlog
import refresh
from common import console_logger, env_number
from common.check import check
from vconstants import APP_VERSION

if TYPE_CHECKING:
    from collections.abc import AsyncIterator, Callable

try:
    from websockets.exceptions import ConnectionClosed
    from websockets.legacy.server import WebSocketServerProtocol
    from websockets.legacy.server import serve as _serve
except ImportError as e:
    msg = "Overseer needs the websockets package. Run install.bat to repair the install."
    raise RuntimeError(msg) from e

LOG = overseerlog.get_logger("ws", "websocket")
_say = console_logger("ws", quiet_aware=False, also=LOG)

SPEAKS = 3

_HELLO_WAIT = 5.0
_SETTLE = 0.4
_PING_EVERY = 30
# A window reads a whole board in milliseconds, also while its screen is busy.
_SEND_WAIT = 10.0
# How many programs may be connected at once. The loop ends for good at 512
# sockets, and any program on this PC can open them without knowing the key.
_MOST = 64
# How long a build may go without a lookup or a wait of its own ending before
# it counts as hung and the pings stop. Without pings the window counts the backend as gone
# and starts a new one, where pings alone would keep a frozen board looking
# live.
_STUCK = 180.0
_UNREAD = frozenset({"riotRequests", "queue", "agents"})

# Close codes: the window reconnects after the first and gives up on the rest.
_CLOSE_KEY = 4401
_CLOSE_BROWSER = 4403
_CLOSE_SPEAKS = 4406


def _frame(kind: str, **fields: Any) -> str:
    text = json.dumps({"kind": kind, **fields}, default=str, ensure_ascii=False)
    # The window can't read half of an emoji, and would drop the whole message.
    return text.encode("utf-8", "replace").decode("utf-8")


def _read(raw: Any) -> dict[str, Any]:
    try:
        got = json.loads(raw)
    except (TypeError, ValueError, RecursionError) as e:
        LOG.warning("a message that isn't JSON was dropped: %r", e)
        return {}
    return got if isinstance(got, dict) else {}


async def _no_browsers(_path: str, headers: Any) -> Any:
    origin = getattr(headers, "get", lambda _key: None)("Origin")
    if origin is None:
        return None
    _say(f"turned away a browser from {origin}")
    body = b"No browsers"
    return HTTPStatus.FORBIDDEN, [("Content-Length", str(len(body)))], body


class _Line(WebSocketServerProtocol):
    def connection_made(self, transport: Any) -> None:
        if len(self.ws_server.websockets) >= _MOST:
            transport.abort()
        super().connection_made(transport)


class _Bridge:
    def __init__(
        self,
        boards: Callable[[], dict[str, Any]],
        answer: Callable[[str, dict[str, Any]], dict[str, Any]],
        pace: Callable[[float], float],
    ) -> None:
        self.key = secrets.token_urlsafe(32)
        self.watching: set[Any] = set()
        self.boards = boards
        self.answer = answer
        self.pace = pace
        self.every = env_number("WS_STATE_POLL", 4.0, low=0.5, high=60.0)
        # Windows' default loop closes the listening socket when a client
        # waiting on it resets.
        self.loop = asyncio.SelectorEventLoop()
        # Boards build on threads of their own. Questions share the default
        # pool, and on a bad connection a few slow profile lookups can fill
        # it, which would freeze the board while the pings still went out.
        self.board_pool = ThreadPoolExecutor(
            max_workers=2, thread_name_prefix="board", initializer=board_pulse.for_board
        )
        self.passed = time.monotonic()
        self.sent: str | None = None

    def stuck(self) -> bool:
        return time.monotonic() - max(self.passed, board_pulse.board_moved()) > _STUCK

    def rest(self, seconds: float) -> bool:
        # Nothing is being built, and the PC can sleep for hours in here. Set
        # on the pool's thread, so a wait that hung builds keep out still
        # counts against them.
        self.passed = math.inf
        return refresh.wait(seconds)

    async def send(self, ws: Any, text: str) -> bool:
        try:
            async with asyncio.timeout(_SEND_WAIT):
                await ws.send(text)
        except TimeoutError:
            # It would never answer a closing handshake, so the connection is
            # cut, and the window connects again once it reads.
            LOG.warning("dropped a window that took no message in %ss", _SEND_WAIT)
            ws.transport.abort()
        except ConnectionClosed:
            pass
        except Exception as e:
            LOG.warning("dropped a window whose send failed: %r", e)
        else:
            return True
        self.watching.discard(ws)
        return False

    async def tell(self, ws: Any, kind: str, **fields: Any) -> bool:
        try:
            text = _frame(kind, **fields)
        except (TypeError, ValueError) as e:
            LOG.warning("a %s message wouldn't encode: %r", kind, e)
            return False
        return await self.send(ws, text)

    async def tell_all(self, kind: str, **fields: Any) -> None:
        text = _frame(kind, **fields)
        await asyncio.gather(*(self.send(ws, text) for ws in list(self.watching)))

    async def turn_away(self, ws: Any, why: str, say: str, code: int) -> None:
        if await self.tell(ws, "refused", why=why, say=say, version=APP_VERSION):
            await ws.close(code=code, reason=why)

    async def hello(self, ws: Any) -> bool:
        try:
            got = _read(await asyncio.wait_for(ws.recv(), timeout=_HELLO_WAIT))
        except TimeoutError:
            await self.turn_away(ws, "late", "No key came. Restart Valorant Overseer.", _CLOSE_KEY)
            return False
        except ConnectionClosed:
            return False
        # Compared as bytes, since compare_digest raises on text outside
        # ASCII, and a wrong key with odd characters is still just wrong.
        sent = str(got.get("key") or "").encode("utf-8", "replace")
        if got.get("kind") != "hello" or not hmac.compare_digest(sent, self.key.encode()):
            await self.turn_away(
                ws, "key", "The bridge didn't know this key. Restart Valorant Overseer.", _CLOSE_KEY
            )
            return False
        if got.get("speaks") != SPEAKS:
            LOG.warning("a window speaking %r was turned away", got.get("speaks"))
            await self.turn_away(
                ws,
                "speaks",
                "This window and the backend are from different versions. Download "
                "Valorant-Overseer-Setup.exe from Overseer's page on GitHub and run it again.",
                _CLOSE_SPEAKS,
            )
            return False
        if self.stuck():
            # Taking the window back would keep it from starting a new backend.
            await self.turn_away(ws, "late", "The backend stopped answering.", _CLOSE_KEY)
            return False
        return await self.tell(ws, "welcome", speaks=SPEAKS, version=APP_VERSION)

    async def reply(self, ws: Any, asked: dict[str, Any]) -> None:
        what = str(asked.get("what") or "")
        given = asked.get("with")
        try:
            got = await self.loop.run_in_executor(
                None, self.answer, what, given if isinstance(given, dict) else {}
            )
            text = _frame("reply", n=asked.get("n"), answer=got)
        except Exception as e:
            LOG.exception("the %r question failed", what)
            await self.tell(ws, "reply", n=asked.get("n"), failed=str(e))
            return
        await self.send(ws, text)

    async def first_board(self, ws: Any) -> None:
        try:
            board = await self.loop.run_in_executor(self.board_pool, self.boards)
            await self.tell(ws, "board", board=board)
        except Exception:
            LOG.exception("a new window's first board failed")

    async def serve(self, ws: Any) -> None:
        if ws.request_headers.get("Origin") is not None:
            await ws.close(code=_CLOSE_BROWSER, reason="No browsers")
            return
        if not await self.hello(ws):
            return
        self.watching.add(ws)
        # The first board can be a failed build's, so the loop sends its next
        # one even when nothing on it changed.
        self.sent = None
        pending = {asyncio.create_task(self.first_board(ws))}
        try:
            async for raw in ws:
                got = _read(raw)
                if got.get("kind") == "ask":
                    task = asyncio.create_task(self.reply(ws, got))
                    pending.add(task)
                    task.add_done_callback(pending.discard)
        except ConnectionClosed:
            pass
        finally:
            self.watching.discard(ws)

    async def send_boards(self) -> None:
        failing = ""
        while True:
            self.passed = time.monotonic()
            try:
                board = await self.loop.run_in_executor(self.board_pool, self.boards)
                seen = json.dumps(
                    {k: v for k, v in board.items() if k not in _UNREAD},
                    sort_keys=True,
                    default=str,
                )
                if seen != self.sent:
                    self.sent = seen
                    await self.tell_all("board", board=board)
                failing = ""
            except Exception as e:
                if repr(e) != failing:
                    failing = repr(e)
                    LOG.exception("sending a board failed")
            self.passed = time.monotonic()
            waited = self.pace(self.every)
            if await self.loop.run_in_executor(self.board_pool, self.rest, waited):
                await asyncio.sleep(_SETTLE)
            refresh.clear()

    async def send_pings(self) -> None:
        said = False
        while True:
            await asyncio.sleep(_PING_EVERY)
            if self.stuck():
                if not said:
                    LOG.error("no board in %ss, so the pings stop for a restart", _STUCK)
                    said = True
                continue
            said = False
            await self.tell_all("ping")

    async def main(self, port: int, up: threading.Event) -> None:
        async with _serve(
            self.serve,
            "127.0.0.1",
            port,
            create_protocol=_Line,
            process_request=_no_browsers,
            ping_interval=None,
            max_queue=16,
            # The default 1 MiB is a few hundred brush strokes on one map. Past
            # it the socket closes, and the window sends the same drawing again
            # each time it reconnects.
            max_size=16 * 2**20,
        ):
            _say(f"listening on 127.0.0.1:{port}, speaking version {SPEAKS}, local windows only")
            up.set()
            await asyncio.gather(self.send_boards(), self.send_pings())


def _say_hello(port: int, key: str, wait: float = 6.0) -> None:
    from websockets.sync.client import connect

    with connect(f"ws://127.0.0.1:{port}", open_timeout=wait, close_timeout=2) as ws:
        ws.send(_frame("hello", key=key, speaks=SPEAKS))
        got = _read(ws.recv(timeout=wait))
    if got.get("kind") != "welcome":
        msg = f"it said {got.get('kind')!r} to a hello"
        raise RuntimeError(msg)


def start(
    *,
    board_provider: Callable[[], dict[str, Any]],
    ws_port: int,
    request_handler: Callable[[str, dict[str, Any]], dict[str, Any]],
    pace: Callable[[float], float],
) -> str:
    """Start the bridge on its own thread, and return its key once it answers a hello."""
    bridge = _Bridge(board_provider, request_handler, pace)
    up = threading.Event()
    failed: list[BaseException] = []

    def run() -> None:
        asyncio.set_event_loop(bridge.loop)
        try:
            bridge.loop.run_until_complete(bridge.main(ws_port, up))
        except Exception as e:
            failed.append(e)
            LOG.exception("VG-WS-001 the bridge stopped")
            _say(f"the bridge stopped: {e}")
            up.set()

    threading.Thread(target=run, daemon=True, name="overseer-ws").start()
    where = f"127.0.0.1:{ws_port}"
    if not up.wait(timeout=15) or failed:
        why = str(failed[0]) if failed else "it never started listening"
        msg = f"VG-WS-001 the bridge didn't start on {where}: {why}"
        raise RuntimeError(msg)
    try:
        _say_hello(ws_port, bridge.key)
    except Exception as e:
        msg = f"VG-WS-001 the bridge on {where} didn't answer a hello: {e}"
        raise RuntimeError(msg) from e
    LOG.info("the bridge on %s answered a hello", where)
    return bridge.key


async def _check_hung_window(bridge: _Bridge) -> None:
    from unittest import mock

    from websockets.legacy.client import connect

    limits: list[asyncio.Timeout] = []
    a_limit = asyncio.timeout

    def limited(secs: float) -> asyncio.Timeout:
        check(secs == _SEND_WAIT, secs)
        limits.append(a_limit(None))
        return limits[-1]

    async with _serve(bridge.serve, "127.0.0.1", 0, ping_interval=None) as server:
        where = f"ws://127.0.0.1:{next(iter(server.sockets)).getsockname()[1]}"
        windows = {}
        for _ in range(3):
            ws = await connect(where, ping_interval=None, close_timeout=1)
            await ws.send(_frame("hello", key=bridge.key, speaks=SPEAKS))
            kinds = [_read(await asyncio.wait_for(ws.recv(), 5))["kind"] for _ in range(2)]
            check(kinds == ["welcome", "board"], kinds)
            windows[ws.local_address[1]] = ws
        # The one that is sent to first holds up the most.
        first, *_ = bridge.watching
        hung = windows.pop(first.remote_address[1])
        # asyncio makes this call when a socket is full.
        first.pause_writing()
        with mock.patch("asyncio.timeout", limited):
            telling = asyncio.create_task(bridge.tell_all("ping"))
            for ws in windows.values():
                await asyncio.wait_for(ws.recv(), 5)
            check(not telling.done(), "no window was hung")
            limits[0].reschedule(bridge.loop.time())
            ended, _ = await asyncio.wait({telling}, timeout=5)
            check(ended, "a window that stopped reading held up every later board")
        check(first not in bridge.watching and len(bridge.watching) == 2, "the wrong one went")
        await asyncio.wait_for(hung.wait_closed(), 5)
        check(hung.close_code == 1006, "the hung window was sent a closing handshake")
        await bridge.tell_all("ping")
        for ws in windows.values():
            await asyncio.wait_for(ws.recv(), 5)
            await ws.close()


def _check_strangers(port: int, key: str) -> None:
    import contextlib
    import socket

    from common.check import refused, until
    from websockets.exceptions import InvalidStatus, WebSocketException
    from websockets.sync.client import connect
    from websockets.typing import Origin

    at = f"ws://127.0.0.1:{port}"
    said = refused(lambda: connect(at, origin=Origin("https://localhost")), InvalidStatus)
    check("403" in said, said)
    lines = []
    for _ in range(600):
        with contextlib.suppress(OSError):
            lines.append(socket.create_connection(("127.0.0.1", port), 5))
    check(len(lines) > 512, f"only {len(lines)} connections were tried")
    refused(lambda: _say_hello(port, key), Exception, "a flood had no limit")
    for line in lines:
        line.close()

    def let_in() -> bool:
        with contextlib.suppress(OSError, EOFError, WebSocketException):
            _say_hello(port, key)
            return True
        return False

    check(until(let_in), "a flood kept the window out after it ended")


async def _check_flood(bridge: _Bridge) -> None:
    import socket

    with socket.create_server(("127.0.0.1", 0)) as free:
        port = free.getsockname()[1]
    up = threading.Event()
    serving = asyncio.create_task(bridge.main(port, up))
    await asyncio.to_thread(up.wait, 10)
    await asyncio.to_thread(_check_strangers, port, bridge.key)
    check(not serving.done(), "strangers ended the bridge")
    serving.cancel()
    await asyncio.wait({serving})


if __name__ == "__main__":
    import logging
    from unittest import mock

    logging.disable()
    check(json.loads(_frame("x", title="a\ud83d \u00e9"))["title"] == "a? \u00e9")

    _bridge = _Bridge(dict, lambda _what, _with: {}, lambda every: every)
    check(not _bridge.stuck(), "a fresh loop isn't stuck")
    _bridge.passed -= _STUCK + 1
    check(_bridge.stuck(), "a loop with no pass in three minutes is")
    for _moved, _hung in (
        (time.monotonic() + 200, False),
        (time.monotonic() - 170, False),
        (0, True),
    ):
        with mock.patch.object(board_pulse, "board_moved", return_value=_moved):
            check(_bridge.stuck() is _hung, f"a build that last moved at {_moved}")
    _bridge.board_pool.submit(_bridge.rest, 0).result()
    with mock.patch("time.monotonic", return_value=time.monotonic() + 3600):
        check(not _bridge.stuck(), "a sleep between two builds read as a hung one")
    _bridge.passed = time.monotonic() - _STUCK - 1
    check(_bridge.board_pool.submit(board_pulse.FOR_BOARD.get).result(), "a build isn't a board's")

    class _Window:
        def __init__(self, *asks: dict[str, Any]) -> None:
            self.request_headers: dict[str, str] = {}
            self.asks = [_frame("hello", key=_bridge.key, speaks=SPEAKS)]
            self.asks += [_frame("ask", **ask) for ask in asks]
            self.got: list[dict[str, Any]] = []
            self.closed: int | None = None

        async def recv(self) -> str:
            return self.asks.pop(0)

        async def send(self, text: str) -> None:
            self.got.append(json.loads(text))

        async def close(self, *, code: int, reason: str) -> None:
            check(reason, "a close with no reason")
            self.closed = code

        async def __aiter__(self) -> AsyncIterator[str]:
            while self.asks:
                yield self.asks.pop(0)
            while not {"board", "reply"} <= {got["kind"] for got in self.got}:
                if any(got["kind"] == "reply" for got in self.got):
                    _built.set()
                await asyncio.sleep(0.01)

    _built = threading.Event()

    def _slow_board() -> dict[str, Any]:
        check(_built.wait(5), "a question waited for the first board")
        return {}

    _bridge.boards = _slow_board
    _late = _Window()
    _bridge.loop.run_until_complete(_bridge.serve(_late))
    check((_late.got[0]["kind"], _late.closed) == ("refused", _CLOSE_KEY), "a hung one took it")
    _bridge.passed = time.monotonic()
    _bridge.sent = "{}"
    _asking = _Window({"n": 1, "what": "history"})
    _bridge.loop.run_until_complete(asyncio.wait_for(_bridge.serve(_asking), 10))
    check([got["kind"] for got in _asking.got] == ["welcome", "reply", "board"], _asking.got)
    check(_bridge.sent is None, "the loop won't send the new window its next board")
    _endless: dict[str, Any] = {}
    _endless["itself"] = _endless
    _bridge.answer = lambda _what, _with: _endless
    _odd = _Window()
    _bridge.loop.run_until_complete(_bridge.reply(_odd, {"n": 2, "what": "history"}))
    check(_odd.got[0]["n"] == 2 and _odd.got[0]["failed"], "an answer JSON can't hold went unsaid")
    _odd = _Window()
    _odd.asks = [_frame("hello", key=_bridge.key, speaks=SPEAKS - 1)]
    check(not _bridge.loop.run_until_complete(_bridge.hello(_odd)), "an old window was let in")
    check("Setup.exe" in _odd.got[0]["say"] and _odd.closed == _CLOSE_SPEAKS, _odd.got)
    for _kind, _key in (("hello", ""), ("hello", _bridge.key[:-1]), ("ask", _bridge.key)):
        _stranger = _Window()
        _stranger.asks = [_frame(_kind, key=_key, speaks=SPEAKS)]
        _bridge.loop.run_until_complete(asyncio.wait_for(_bridge.serve(_stranger), 5))
        check([got["kind"] for got in _stranger.got] == ["refused"], "a stranger was let in")
        check(_stranger.closed == _CLOSE_KEY, _stranger.closed)
    _page = _Window()
    _page.request_headers["Origin"] = "https://localhost"
    _bridge.loop.run_until_complete(asyncio.wait_for(_bridge.serve(_page), 5))
    check(_page.closed == _CLOSE_BROWSER and not _page.got, "a web page was let in")
    _bridge.loop.close()
    for _served in (_check_hung_window, _check_flood):
        _bridge = _Bridge(dict, lambda _what, _with: {}, lambda _every: 0.05)
        _bridge.loop.run_until_complete(_served(_bridge))
        _bridge.loop.close()
    print(
        "ws_server self-check OK (pings stop when the board loop hangs, a hung bridge turns "
        "windows away, questions don't wait for a board, strangers are kept out)"
    )
