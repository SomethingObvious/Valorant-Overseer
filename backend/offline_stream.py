# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Stanzas in a stream of chat, found and rewritten as text while they pass through."""

from __future__ import annotations

import re
from typing import TYPE_CHECKING, Any

from common.riot import decode_private
from offline_log import note

if TYPE_CHECKING:
    from collections.abc import Callable

_GAMES = re.compile(
    r"<(valorant|league_of_legends|bacon|lion|keystone|riot_client)\b[^>]*?(?:/>|>.*?</\1>)",
    re.DOTALL,
)
_STATUS = re.compile(r"<status\s*/>|<status>.*?</status>", re.DOTALL)
_SHOW = re.compile(r"<show\b[^>]*/>|<show\b[^>]*>.*?</show>", re.DOTALL)
_PRIVATE = re.compile(r"<valorant\b[^>]*>.*?<p>([A-Za-z0-9+/=]+)</p>.*?</valorant>", re.DOTALL)

# CDATA and comments come first, since what they hold isn't markup.
_TAG = re.compile(
    rb"<!\[CDATA\[.*?\]\]>|<!--.*?-->"
    rb"|<(/?)([^\s<>/]+)(?:[^<>\"']|\"[^\"]*\"|'[^']*')*?(/?)>",
    re.DOTALL,
)
# Far past any friends list, so the count of open tags has gone wrong.
LONGEST_STANZA = 16 << 20


def _close_of(text: str, start: int, name: str) -> int:
    head = text.find(">", start)
    if head < 0:
        return -1
    if text[head - 1] == "/":
        return head + 1
    shut = text.find(f"</{name}>", head)
    return -1 if shut < 0 else shut + len(name) + 3


def _partial_open(text: str, names: tuple[str, ...]) -> str:
    for size in range(min(len(text), max(map(len, names)) + 1), 0, -1):
        end = text[-size:]
        if any(f"<{name}".startswith(end) for name in names):
            return end
    return ""


def cut(text: str, names: tuple[str, ...]) -> tuple[list[tuple[str, str]], str]:
    """Split `text` at its whole `names` stanzas, each named, and return what is unfinished."""
    parts: list[tuple[str, str]] = []
    at = 0
    # Whole names, since <presences> isn't a presence.
    opening = re.compile(rf"<({'|'.join(names)})(?=[\s/>]|\Z)")
    while True:
        found = opening.search(text, at)
        if found is None:
            held = _partial_open(text[at:], names)
            parts.append(("", text[at : len(text) - len(held)]))
            return parts, held
        start, name = found.start(), found[1]
        parts.append(("", text[at:start]))
        end = _close_of(text, start, name)
        if end < 0:
            return parts, text[start:]
        parts.append((name, text[start:end]))
        at = end


def whole(data: bytes) -> int:
    """Return how far `data` goes before the start of a stanza that isn't all there."""
    # The stream's own tag stays open for as long as the connection does.
    depth = at = 0
    for tag in _TAG.finditer(data):
        if tag[1]:
            depth = max(0, depth - 1)
        elif tag[2] and not (tag[3] or tag[2] == b"stream:stream" or tag[2].startswith(b"?")):
            depth += 1
        if depth == 0:
            at = tag.end()
    return len(data) if depth == 0 and b"<" not in data[at:] else at


def _addressed(stanza: str) -> bool:
    return re.search(r"\bto=", stanza[: stanza.find(">") + 1]) is not None


def disguise(stanza: str, look: str) -> str:
    """Return a presence as `look` shows it to friends, which online leaves alone."""
    if look == "online" or "<presence" not in stanza or _addressed(stanza):
        return stanza
    show = f"<show>{look}</show>"
    shown, found = _SHOW.subn(show, stanza, count=1)
    head = stanza[: stanza.find(">") + 1]
    if not found and " type=" not in head:
        # A presence that doesn't say reads as online.
        shown = (
            f"{head[:-2]}>{show}</presence>"
            if head.endswith("/>")
            else head + show + stanza[len(head) :]
        )
    plain = _GAMES.sub("", _STATUS.sub("", shown))
    if plain != stanza:
        note(f"presence: shown as {look} ({len(stanza)} to {len(plain)} bytes)")
    return plain


def hide_presences(
    text: str,
    look: str = "offline",
    seen: Callable[[str], None] | None = None,
) -> tuple[str, str]:
    """Disguise every whole presence in `text`. Returns what to send and what to hold back."""
    parts, held = cut(text, ("presence",))
    sent = []
    for name, part in parts:
        if name and seen is not None and not _addressed(part):
            seen(part)
        sent.append(disguise(part, look) if name else part)
    return "".join(sent), held


def private_of(stanza: str) -> dict[str, Any] | None:
    """Return the private part VALORANT put in a presence, or None."""
    blob = _PRIVATE.search(stanza)
    return decode_private(blob[1]) if blob else None


def client_version(stanza: str) -> str | None:
    """Return the version of VALORANT that sent a presence, or None."""
    party = (private_of(stanza) or {}).get("partyPresenceData")
    version = party.get("partyClientVersion") if isinstance(party, dict) else None
    return version if isinstance(version, str) and version else None


def _check_presences() -> None:
    from common.check import check

    games = (
        "<games><valorant><st>in game</st><p>YWJj</p></valorant>"
        "<league_of_legends><st>online</st></league_of_legends>"
        "<keystone><st>online</st></keystone></games>"
    )
    mine = f'<presence from="x"><show>chat</show><status>hi</status>{games}</presence>'
    sent, held = hide_presences(mine)
    check(held == "", held)
    check("<show>offline</show>" in sent and "<status" not in sent, sent)
    check(not any(f"<{g}" in sent for g in ("valorant", "keystone", "league_of_legends")), sent)

    room = f"<presence to='room@muc' from='x'><show>chat</show>{games}</presence>"
    check(hide_presences(room) == (room, ""), "a room's presence changed")

    first, rest = mine[:40], mine[40:]
    sent, held = hide_presences(first)
    check(sent == "" and held == first, (sent, held))
    sent, held = hide_presences(held + rest)
    check(held == "" and "<valorant" not in sent and "<keystone" not in sent, sent)
    sent, held = hide_presences("<iq/><pres")
    check((sent, held) == ("<iq/>", "<pres"), (sent, held))

    sent, held = hide_presences('<presence type="unavailable"/>')
    check((sent, held) == ('<presence type="unavailable"/>', ""), sent)

    for bare in ("<presence/>", f"<presence id='1'>{games}</presence>", "<presence></presence>"):
        sent, _ = hide_presences(bare)
        check(sent.count("<show>offline</show>") == 1 and sent.endswith("</presence>"), sent)
    sent, _ = hide_presences("<presence><show xmlns='x'>chat</show></presence>")
    check(sent == "<presence><show>offline</show></presence>", sent)
    other = "<iq id='1'><presences><a/></presences></iq><message>hi</message>"
    check(hide_presences(other) == (other, ""), "an element named like a presence was held")

    seen: list[str] = []
    hide_presences(mine, seen=seen.append)
    hide_presences(room, seen=seen.append)
    check(len(seen) == 1 and seen[0] == mine, seen)
    for look in ("away", "mobile"):
        sent, _ = hide_presences(mine, look)
        check(f"<show>{look}</show>" in sent and "<valorant" not in sent, (look, sent))
    sent, _ = hide_presences(mine, "online")
    check(sent == mine, "online changed a presence")


def _check_whole() -> None:
    from common.check import check

    for data, goes in (
        (b"<?xml version='1.0'?><stream:stream to='x'>", 43),
        (b"<iq><query a='>'/>", 0),
        (b'<iq/> <iq><query a="b"/></iq>', 29),
        (b"<iq/><message><bo", 5),
        (b"<iq/><mess", 5),
        (b" ", 1),
        (b"</stream:stream>", 16),
        (b"<iq><![CDATA[<hi>]]></iq>", 25),
        (b"<iq><!-- <a> --></iq>", 21),
        (b"<iq/><iq><![CDATA[<hi>", 5),
    ):
        check(whole(data) == goes, (data, whole(data)))


if __name__ == "__main__":
    import tempfile
    from pathlib import Path
    from unittest import mock

    with (
        tempfile.TemporaryDirectory() as _tmp,
        mock.patch("offline_log._LOG", Path(_tmp) / "engine.log"),
    ):
        _check_presences()
        _check_whole()
    print("offline_stream self-check OK")
