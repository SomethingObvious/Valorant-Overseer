# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The friend Appear Offline adds to your list, which shows that it works and takes orders."""

from __future__ import annotations

import re
import time
import uuid
from typing import Any

from common.riot import encode_private
from offline_stream import cut

_BODY = re.compile(r"<body>(.*?)</body>", re.DOTALL)
_ROSTER = re.compile(rb"(<query xmlns=['\"]jabber:iq:riotgames:roster['\"])\s*(/?)>")

_STAND_IN = "0b5e55ed-6a3e-4f1a-9c00-00000000a11e"
STAND_IN_JID = f"{_STAND_IN}@eu1.pvp.net"
_STAND_IN_FROM = f"{STAND_IN_JID}/overseer"
_STAND_IN_NAME = "&#9;Valorant Overseer Active"
_NOBODY = "00000000-0000-0000-0000-000000000000"


def drop_stand_in(text: str) -> str:
    """Return the client's chat without the stanzas for the stand-in, whom Riot never heard of."""
    parts, held = cut(text, ("message", "iq", "presence"))
    return "".join(part for name, part in parts if not (name and _STAND_IN in part)) + held


def said_to_stand_in(stanza: str) -> str | None:
    """Return what a message to the stand-in says, or None when it isn't to it."""
    if _STAND_IN not in stanza[: stanza.find(">") + 1]:
        return None
    body = _BODY.search(stanza)
    return body[1] if body else None


def add_stand_in(data: bytes) -> bytes | None:
    """Return the friend list with the stand-in at the top, or None when `data` has no list."""
    found = _ROSTER.search(data)
    if found is None:
        return None
    entry = (
        f"<item jid='{STAND_IN_JID}' name='{_STAND_IN_NAME}' subscription='both'"
        f" puuid='{_STAND_IN}'><group priority='9999'>Valorant Overseer</group>"
        f"<state>online</state><id name='{_STAND_IN_NAME}' tagline='OFFLINE'/>"
        f"<lol name='{_STAND_IN_NAME}'/><platforms><riot name='{_STAND_IN_NAME}'"
        " tagline='OFFLINE'/></platforms></item>"
    ).encode()
    # An account without friends can have its list closed in the one tag.
    shut = b"</query>" if found[2] else b""
    return data[: found.start()] + found[1] + b">" + entry + shut + data[found.end() :]


def _stand_in_private(version: str | None, look: str, now_ms: int) -> dict[str, Any]:
    owner = {
        "partyOwnerSessionLoopState": "MENUS",
        "partyOwnerMatchMap": "",
        "partyOwnerProvisioningFlow": "Invalid",
        "partyOwnerMatchScoreAllyTeam": 0,
        "partyOwnerMatchScoreEnemyTeam": 0,
    }
    party = {
        "partyId": _NOBODY,
        "isPartyOwner": True,
        "partyState": "DEFAULT",
        "partyAccessibility": "CLOSED",
        "partyLFM": False,
        "partyClientVersion": version or "unknown",
        "partyVersion": now_ms,
        "partySize": 1,
        "maxPartySize": 5,
        "queueEntryTime": "0001.01.01-00.00.00",
        "isPartyCrossPlayEnabled": False,
        "isPlayerCrossPlayEnabled": False,
        "partyPrecisePlatformTypes": 1,
        "customGameName": "Valorant Overseer Active",
        "customGameTeam": "",
        "tournamentId": "",
        "rosterId": "",
        **owner,
    }
    premier = {
        "rosterId": "",
        "rosterName": f"{look.capitalize()} Mode Active",
        "rosterTag": "Valorant Overseer Active",
        "rosterType": "VCT",
        "division": 0,
        "score": 0,
        "plating": 0,
        "showAura": False,
        "showTag": True,
        "showPlating": False,
    }
    return {
        "isValid": True,
        "isIdle": False,
        "queueId": "competitive",
        "provisioningFlow": "Invalid",
        "partyId": _NOBODY,
        "partySize": 1,
        "maxPartySize": 5,
        "partyOwnerMatchScoreAllyTeam": 0,
        "partyOwnerMatchScoreEnemyTeam": 0,
        "premierPresenceData": premier,
        "matchPresenceData": {
            "sessionLoopState": "MENUS",
            "provisioningFlow": "Invalid",
            "matchMap": "",
            "queueId": "competitive",
        },
        "partyPresenceData": party,
        "playerPresenceData": {
            "playerCardId": "d93ad22d-4db7-b6bc-5e9c-e5959bb9dd76",
            "playerTitleId": "e3ca05a4-4e44-9afe-3791-7d96ca8f71fa",
            "accountLevel": 999,
            "competitiveTier": 27,
            "leaderboardPosition": 1,
        },
    }


def stand_in_presence(version: str | None, look: str) -> bytes:
    """Return the stand-in's own presence, which shows it in VALORANT."""
    now = int(time.time() * 1000)
    private = encode_private(_stand_in_private(version, look, now))
    games = (
        f"<keystone><st>chat</st><s.t>{now}</s.t><s.p>keystone</s.p><pty/></keystone>"
        f"<league_of_legends><st>chat</st><s.t>{now}</s.t><s.p>league_of_legends</s.p>"
        "<s.c>live</s.c><p>{&quot;pty&quot;:true}</p></league_of_legends>"
        f"<valorant><st>chat</st><s.t>{now}</s.t><s.p>valorant</s.p><s.r>PC</s.r>"
        f"<p>{private}</p><pty/></valorant>"
        f"<bacon><st>chat</st><s.t>{now}</s.t><s.l>bacon_availability_online</s.l>"
        "<s.p>bacon</s.p></bacon>"
    )
    return (
        f"<presence from='{_STAND_IN_FROM}' id='b-{uuid.uuid4()}'><games>{games}</games>"
        "<show>chat</show><platform>riot</platform><status/></presence>"
    ).encode()


def from_stand_in(text: str) -> bytes:
    """Return a message the stand-in sends you."""
    sent = time.strftime("%Y-%m-%d %H:%M:%S.000", time.gmtime())
    return (
        f"<message from='{_STAND_IN_FROM}' stamp='{sent}' id='overseer-{uuid.uuid4()}'"
        f" type='chat'><body>{text}</body></message>"
    ).encode()


def _self_check() -> None:
    from common.check import check, present
    from offline_stream import client_version, whole

    roster = (
        b"<iq type='result'><query xmlns='jabber:iq:riotgames:roster'>"
        b"<item jid='real@pvp.net'/></query></iq>"
    )
    listed = present(add_stand_in(roster))
    check(listed.index(b"Valorant Overseer Active") < listed.index(b"real@pvp.net"))
    check(add_stand_in(b"<iq><nothing/></iq>") is None)
    alone = present(add_stand_in(b"<iq><query xmlns='jabber:iq:riotgames:roster'/></iq>"))
    check(alone.endswith(b"</item></query></iq>") and whole(alone) == len(alone), alone)

    to_it = f"<message to='{STAND_IN_JID}' type='chat'><body>offline</body></message>"
    real = "<message to='someone@eu1.pvp.net' type='chat'><body>hi</body></message>"
    check(drop_stand_in(to_it) == "")
    check(drop_stand_in(to_it + real) == real)
    check(drop_stand_in(f"<iq to='{STAND_IN_JID}' id='1'><q/></iq>{real}") == real)
    check(drop_stand_in(real + "<message to='x'") == real + "<message to='x'")

    blob = encode_private({"partyPresenceData": {"partyClientVersion": "release-10.11"}})
    check(
        client_version(f"<presence><valorant><p>{blob}</p></valorant></presence>")
        == "release-10.11"
    )
    check(client_version(stand_in_presence("release-10.11", "away").decode()) == "release-10.11")
    check(client_version("<presence><show>chat</show></presence>") is None)
    check(said_to_stand_in(to_it) == "offline" and said_to_stand_in(real) is None, to_it)
    print("offline_stand_in self-check OK")


if __name__ == "__main__":
    _self_check()
