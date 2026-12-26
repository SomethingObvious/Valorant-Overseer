# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Chat between the Riot Client and Riot, carried through this PC so that it can hide you."""

from __future__ import annotations

import asyncio
import codecs
import contextlib
import ssl
import threading
import time
from typing import TYPE_CHECKING, Any

import requests
from offline_log import HOME, note
from offline_stand_in import (
    STAND_IN_JID,
    add_stand_in,
    drop_stand_in,
    from_stand_in,
    said_to_stand_in,
    stand_in_presence,
)
from offline_stream import (
    LONGEST_STANZA,
    client_version,
    cut,
    disguise,
    hide_presences,
    private_of,
    whole,
)

if TYPE_CHECKING:
    from collections.abc import Callable

    from offline_programs import Client

_LOOK_FILE = HOME / "status"
LOOKS = ("online", "offline", "away", "mobile")
_FIRST_LOOK = "offline"


def saved_look() -> str:
    """Return how you hid the last time, as offline when that isn't known."""
    try:
        look = _LOOK_FILE.read_text(encoding="utf-8").strip().lower()
    except (OSError, ValueError):
        return _FIRST_LOOK
    return look if look in LOOKS and look != "online" else _FIRST_LOOK


def _save_look(look: str) -> None:
    try:
        _LOOK_FILE.parent.mkdir(parents=True, exist_ok=True)
        _LOOK_FILE.write_text(look, encoding="utf-8")
    except OSError as e:
        note(f"look: {look} wasn't saved to {_LOOK_FILE} ({e!r})")


def _told(look: str) -> str:
    if look == "online":
        return "Appear Offline is paused, so your friends see you ONLINE again."
    if look == "away":
        return "Your friends now see you as AWAY."
    return f"Your friends now see you as {look.upper()}."


class _Lane:
    # One direction of a chat link. Overseer's own lines wait here while a
    # stanza passing through is unfinished, since landing in the middle of one
    # breaks the stream.
    def __init__(self, out: Any) -> None:
        self.out = out
        self.unfinished = b""
        self.waiting: list[bytes] = []

    async def carry(self, data: bytes) -> None:
        self.out.write(data)
        rest = self.unfinished + data
        self.unfinished = rest[whole(rest) :]
        if len(self.unfinished) > LONGEST_STANZA:
            self.unfinished = b""
        if not self.unfinished:
            for line in self.waiting:
                self.out.write(line)
            self.waiting.clear()
        await self.out.drain()

    async def add(self, line: bytes) -> None:
        if self.unfinished:
            self.waiting.append(line)
            return
        self.out.write(line)
        await self.out.drain()


class _Link:
    def __init__(self, to_client: Any, to_riot: Any) -> None:
        self.to_client = _Lane(to_client)
        self.to_riot = _Lane(to_riot)
        self.version: str | None = None
        # Set by Riot's friends list, which only a link that is signed in gets.
        # Any program on this PC can open the chat port.
        self.listed = False
        self.shown = False
        self.presence: str | None = None
        self.private: dict[str, Any] | None = None
        self.private_at = 0.0

    def saw(self, stanza: str) -> None:
        # Only presences wait there, and this one is newer.
        self.to_riot.waiting.clear()
        self.presence = stanza
        self.private, self.private_at = private_of(stanza), time.time()

    async def tell(self, data: bytes, what: str) -> None:
        try:
            await self.to_client.add(data)
        except OSError as e:
            note(f"chat: the {what} didn't reach the client ({e!r})")


def _riot_tls() -> ssl.SSLContext:
    # Windows fetches a root it doesn't have yet only for programs that ask
    # it, and Python doesn't, so the bundled ones stand beside Windows' own.
    context = ssl.create_default_context()
    context.verify_flags &= ~ssl.VERIFY_X509_STRICT
    context.load_verify_locations(requests.certs.where())
    return context


class Relay:
    """The chat links that are open, and how you show on them."""

    def __init__(self, client: Client) -> None:
        """Start closed, for `client` to connect to once `open` has run."""
        self.client = client
        self.port: int | None = None
        # Riot's chat server, learned from the config as it passes through.
        self.riot_host: str | None = None
        self.riot_port = 5223
        self.loop: asyncio.AbstractEventLoop | None = None
        self.look = _FIRST_LOOK
        self.links: list[_Link] = []
        self.later: set[asyncio.Task[None]] = set()

    def open(self, tls: ssl.SSLContext) -> None:
        """Listen for the client on a thread of its own, showing the look saved last."""
        self.look = saved_look()
        # Windows' default loop closes the listening socket when a client
        # waiting on it resets.
        loop = self.loop = asyncio.SelectorEventLoop()
        opened = threading.Event()

        async def listen() -> None:
            server = await asyncio.start_server(self.pass_on, "127.0.0.1", 0, ssl=tls)
            self.port = server.sockets[0].getsockname()[1]
            opened.set()
            await server.serve_forever()

        threading.Thread(
            target=loop.run_until_complete, args=(listen(),), name="offline-chat", daemon=True
        ).start()
        if not opened.wait(10):
            msg = "Appear Offline couldn't open its chat port on 127.0.0.1."
            raise RuntimeError(msg)

    def signed_in(self) -> list[_Link]:
        """Return the links that Riot has sent the friends list on."""
        return [link for link in list(self.links) if link.listed]

    def own_private(self) -> dict[str, Any] | None:
        """Return the private part of your newest presence, or None."""
        links = [link for link in self.signed_in() if link.private]
        newest = max(links, key=lambda link: link.private_at, default=None)
        return dict(newest.private or {}) if newest else None

    def set_look(self, look: str) -> dict[str, Any]:
        """Show friends `look` from now on, on every link that is open."""
        look = (look or "").strip().lower()
        if look not in LOOKS:
            return {
                "ok": False,
                "message": f"There's no '{look}'. Pick online, offline, away or mobile.",
            }
        self.look = look
        # Online is a pause, and the look from before it is the one to go back to.
        if look != "online":
            _save_look(look)
        note(f"look: now {look}")
        if self.loop is not None:
            for link in list(self.links):
                asyncio.run_coroutine_threadsafe(self._announce(link), self.loop)
        return {"ok": True, "status": look, "enabled": look != "online"}

    def switch(self, *, enabled: bool) -> dict[str, Any]:
        """Hide you as before, or show you as online."""
        if not enabled:
            return self.set_look("online")
        if self.look != "online":
            return self.set_look(self.look)
        return self.set_look(saved_look())

    async def pass_on(self, from_client: Any, to_client: Any) -> None:
        """Carry one connection to Riot's chat server and back until either side ends it."""
        riot = await self._reach_riot()
        if riot is None:
            to_client.close()
            return
        from_riot, to_riot = riot
        link = _Link(to_client, to_riot)
        self.links.append(link)
        ended = await asyncio.gather(
            self._then_close(link, self.outbound(from_client, link), to_riot),
            self._then_close(link, self.inbound(from_riot, link), to_client),
            return_exceptions=True,
        )
        faults = [repr(e) for e in ended if isinstance(e, Exception)]
        note("chat: the connection ended" + (f" with {faults}" if faults else ""))
        for stream in (to_client, to_riot):
            try:
                stream.close()
            except Exception as e:
                note(f"chat: a stream wouldn't close ({e!r})")

    async def _reach_riot(self) -> tuple[Any, Any] | None:
        host, port = self.riot_host, self.riot_port
        if not host:
            note("chat: the client came before its config named a chat host", loud=True)
            return None
        try:
            riot = await asyncio.open_connection(host, port, ssl=_riot_tls(), server_hostname=host)
        except (OSError, ValueError) as e:
            note(f"chat: Riot's {host}:{port} didn't answer ({e!r})")
            return None
        note(f"chat: passing the client through to {host}:{port}", loud=True)
        return riot

    async def _then_close(self, link: _Link, pump: Any, other: Any) -> None:
        # When either side hangs up, the other ends too. Otherwise a closed
        # client would leave a session open on Riot's chat server with its last
        # presence, and the client would not notice Riot hanging up.
        try:
            await pump
        finally:
            # Riot can take half a minute to answer the close, and nobody is
            # hidden by a link that has lost a side.
            with contextlib.suppress(ValueError):
                self.links.remove(link)
            other.close()

    async def outbound(self, reader: Any, link: _Link) -> None:
        """Pass on what the client says, with its presences disguised."""
        text = codecs.getincrementaldecoder("utf-8")()
        held = ""
        while data := await reader.read(65536):
            parts, held = cut(held + text.decode(data), ("message", "iq", "presence"))
            for name, part in parts:
                if name == "message" and link.listed:
                    await self._command(said_to_stand_in(part), link)
            theirs = drop_stand_in("".join(part for _, part in parts))
            if link.version is None and (version := client_version(theirs)):
                link.version = version
                note(f"c2s: the client is VALORANT {version}")
                if link.shown:
                    await self.show_stand_in(link)
            sent, _ = hide_presences(theirs, self.look, link.saw)
            if sent:
                await link.to_riot.carry(sent.encode("utf-8"))
            if link.listed and not link.shown:
                await self.show_stand_in(link)
        held += text.decode(b"", final=True)
        if held:
            await link.to_riot.carry(held.encode("utf-8"))

    async def inbound(self, reader: Any, link: _Link) -> None:
        """Pass on what Riot says, with the stand-in added to the friends list."""
        held = b""
        while data := await reader.read(65536):
            data, held = held + data, b""
            if not link.listed:
                # The tag that opens the list can be cut in two by a read.
                last = data.rfind(b"<")
                if last >= 0 and b">" not in data[last:]:
                    data, held = data[:last], data[last:]
                listed = add_stand_in(data)
                if listed is not None:
                    data, link.listed = listed, True
                    self.client.stranded = None
                    note("s2c: the stand-in is at the top of the friend list", loud=True)
                    self._soon(self._welcome(link))
            await link.to_client.carry(data)
        if held:
            await link.to_client.carry(held)

    async def show_stand_in(self, link: _Link) -> None:
        """Show the client the stand-in as online."""
        link.shown = True
        await link.tell(stand_in_presence(link.version, self.look), "stand-in's presence")

    async def _welcome(self, link: _Link) -> None:
        await asyncio.sleep(6)
        await link.tell(
            from_stand_in(
                f"Valorant Overseer is on, and your friends see you as {self.look.upper()}. "
                "Message me online, offline, away or mobile to change it."
            ),
            "welcome",
        )

    async def _command(self, said: str | None, link: _Link) -> None:
        if said is None:
            return
        # Only a look on its own is an order, since "am I online?" names one too.
        said = said.strip(" \t\r\n.!").lower()
        if said in LOOKS:
            self.set_look(said)
            return
        await link.tell(
            from_stand_in(
                f"Your friends see you as {self.look.upper()}. Send online, offline, away, or "
                "mobile on its own to change it."
            ),
            "reply",
        )

    def _soon(self, work: Any) -> None:
        task = asyncio.create_task(work)
        self.later.add(task)
        task.add_done_callback(self.later.discard)

    async def _announce(self, link: _Link) -> None:
        try:
            if link.presence:
                again = disguise(link.presence, self.look)
                await link.to_riot.add(again.encode("utf-8"))
        except OSError as e:
            note(f"chat: your presence as {self.look} didn't reach Riot ({e!r})")
        if not link.listed:
            return
        if link.shown:
            await link.tell(stand_in_presence(link.version, self.look), "stand-in's presence")
        await link.tell(from_stand_in(_told(self.look)), "change of look")


def _stream() -> tuple[Any, list[bytes]]:
    from unittest import mock

    wrote: list[bytes] = []
    return mock.Mock(write=wrote.append, drain=mock.AsyncMock()), wrote


def _feed(*pieces: bytes, between: Callable[[int], Any] | None = None) -> Any:
    # Reads as `pieces` and then the end, with `between` run before each read
    # but the first.
    from unittest import mock

    fed = iter(pieces)
    count = 0

    async def read(_size: int) -> bytes:
        nonlocal count
        if count and between is not None:
            await between(count)
        count += 1
        return next(fed, b"")

    return mock.Mock(read=read)


def _relay() -> Relay:
    from offline_programs import Client

    return Relay(Client())


async def _check_split_roster() -> None:
    from unittest import mock

    from common.check import check

    relay = _relay()
    relay.client.stranded = "its config named another address"
    client, got = _stream()
    link = _Link(client, mock.Mock())
    roster = b"<iq><query xmlns='jabber:iq:riotgames:roster'><item jid='a'/><item jid='b'/>"

    async def between(count: int) -> None:
        if count == 3:
            await relay.show_stand_in(link)

    pieces = [roster[:20], roster[20:60], roster[60:], b"</query></iq>"]
    with mock.patch.object(relay, "_welcome", mock.AsyncMock()):
        await relay.inbound(_feed(*pieces, between=between), link)
    sent = b"".join(got)
    check(link.listed and STAND_IN_JID.encode() in sent, "a list cut in its tag was missed")
    check(relay.client.stranded is None, "a client that signed in was given up on")
    check(sent.index(b"</iq>") < sent.index(b"<presence"), sent)


async def _check_orders() -> None:
    from unittest import mock

    from common.check import check

    relay = _relay()
    client, told = _stream()
    link = _Link(client, _stream()[0])
    relay.links.append(link)
    # Another program on this PC, which never signs in.
    order = f"<message to='{STAND_IN_JID}'><body>online</body></message>"
    with mock.patch.object(relay, "set_look") as looked:
        await relay.outbound(_feed(order.encode()), link)
        check(not looked.called and not told, "a link that isn't signed in gave orders")
        link.listed = link.shown = True
        for said, wants in (("am I online?", 0), ("Online status", 0), (" Online. ", 1)):
            asked = order.replace("online", said).encode()
            await relay.outbound(_feed(asked), link)
            check(looked.call_count == wants, said)


async def _check_split_client() -> None:
    import base64

    from common.check import check

    relay = _relay()
    riot, got = _stream()
    client, told = _stream()
    link = _Link(client, riot)
    link.listed = link.shown = True
    relay.links.append(link)
    friend = "<message to='a@b' type='chat'><body>you online later?</body></message>"
    ours = f"<message to='{STAND_IN_JID}'><body>status</body></message>"
    blob = base64.b64encode(b'{"partyId": "p"}').decode()
    playing = f"<presence><games><valorant><p>{blob}</p></valorant></games></presence>"

    async def between(count: int) -> None:
        if count == 1:
            check(link.private == {"partyId": "p"}, link.private)
            check(relay.own_private() == {"partyId": "p"}, "your own link didn't count as yours")
            link.listed = False
            check(relay.own_private() is None, "any link counted as yours")
            link.listed = True
        if count == 2:
            check(link.private is None, "a closed game's presence was kept")

    pieces = [
        playing.encode(),
        b"<presence><show>chat</show></presence>",
        (friend + ours[:30]).encode(),
        ours[30:].encode(),
    ]
    await relay.outbound(_feed(*pieces, between=between), link)
    sent = b"".join(got).decode()
    check(friend in sent and STAND_IN_JID not in sent, sent)
    check(relay.look == _FIRST_LOOK, "a friend's message changed how you show")
    check(b"OFFLINE" in b"".join(told), told)


async def _check_lane() -> None:
    from common.check import check

    riot, got = _stream()
    lane = _Lane(riot)
    await lane.carry(b"<iq><a/>")
    await lane.add(b"<presence/>")
    await lane.carry(b"</iq>")
    check(b"".join(got) == b"<iq><a/></iq><presence/>", got)
    link = _Link(None, riot)
    await link.to_riot.carry(b"<iq>")
    await link.to_riot.add(b"<presence id='old'/>")
    link.saw("<presence id='new'/>")
    check(not link.to_riot.waiting, "an older presence would follow a newer one")


async def _check_early_hide() -> None:
    from common.check import check

    # Chat came back while hiding was paused, and the list isn't in yet.
    relay = _relay()
    relay.loop, relay.look = asyncio.get_running_loop(), "online"
    riot, got = _stream()
    client, told = _stream()
    link = _Link(client, riot)
    link.saw("<presence><show>chat</show></presence>")
    relay.links.append(link)
    relay.set_look("offline")
    await asyncio.sleep(0.05)
    check(b"<show>offline</show>" in b"".join(got), "friends went on seeing you online")
    check(not told, "a link that isn't signed in was written to")


async def _check_client_gone() -> None:
    from unittest import mock

    from common.check import check

    relay = _relay()
    relay.riot_host = "localhost"
    answered = asyncio.Event()

    async def read(_size: int) -> bytes:
        await answered.wait()
        return b""

    riot = (mock.Mock(read=read), _stream()[0])
    with mock.patch("asyncio.open_connection", mock.AsyncMock(return_value=riot)):
        linked = asyncio.create_task(relay.pass_on(_feed(), _stream()[0]))
        await asyncio.sleep(0.05)
    check(not linked.done() and not relay.links, "a closed client counted until Riot hung up")
    answered.set()
    await linked


def _check_look() -> None:
    from common.check import check

    relay = _relay()
    relay.set_look("away")
    relay.switch(enabled=False)
    check(relay.look == "online" and saved_look() == "away", saved_look())
    relay.switch(enabled=True)
    check(relay.look == "away", relay.look)


def _check_listener() -> None:
    import socket
    import struct

    from common.check import check

    met: list[int] = []

    async def meet(_reader: Any, writer: Any) -> None:
        met.append(1)
        writer.close()

    loop = asyncio.SelectorEventLoop()
    server = loop.run_until_complete(asyncio.start_server(meet, "127.0.0.1", 0))
    at = server.sockets[0].getsockname()
    first, reset = socket.create_connection(at), socket.create_connection(at)
    # A linger of zero seconds makes close() a reset.
    reset.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("hh", 1, 0))
    reset.close()
    loop.run_until_complete(asyncio.sleep(0.2))
    with first, socket.create_connection(at, timeout=2):
        loop.run_until_complete(asyncio.sleep(0.2))
    server.close()
    loop.run_until_complete(asyncio.sleep(0))
    loop.close()
    check(len(met) >= 2, f"a reset closed the listener after {met}")


def _self_check() -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    from common.check import check

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch("offline_log._LOG", Path(tmp) / "engine.log"),
        mock.patch(f"{__name__}._LOOK_FILE", Path(tmp) / "status"),
    ):
        for checks in (
            _check_split_roster,
            _check_orders,
            _check_split_client,
            _check_lane,
            _check_early_hide,
            _check_client_gone,
        ):
            asyncio.run(checks())
        _check_look()
        _check_listener()
    trusted = _riot_tls()
    check(trusted.verify_mode == ssl.CERT_REQUIRED and trusted.check_hostname)
    check(not trusted.verify_flags & ssl.VERIFY_X509_STRICT, "an older root is refused")
    print("offline_relay self-check OK")


if __name__ == "__main__":
    _self_check()
