# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What the client's chat says about you and your friends, and your party's state."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime
from typing import TYPE_CHECKING, Any

import requests
from common import console_logger
from common.riot import decode_private, encode_private
from riot_local import ClientNotReadyError
from vconstants import map_name_from_path

if TYPE_CHECKING:
    from riot_client import LocalAuth


@dataclass
class _State:
    party_logged: bool = False


_STATE = _State()

_log = console_logger("riot_client")


def _offline_presence_private() -> dict[str, Any] | None:
    try:
        from offline_launch import captured_presence_private

        return captured_presence_private()
    except Exception as e:
        _log(f"offline presence lookup failed: {e!r}")
        return None


def _is_mine(presence: dict[str, Any], puuid: str) -> bool:
    return presence.get("puuid") == puuid and presence.get("product") in (None, "valorant")


def chat_presences(auth: LocalAuth) -> list[dict[str, Any]]:
    """Return everyone's chat presences, with yours as offline mode last saw it."""
    data = auth.local_get("/chat/v4/presences")
    presences = [dict(p) for p in ((data or {}).get("presences", []) or []) if isinstance(p, dict)]
    private = _offline_presence_private()
    if not private:
        return presences

    mine = next((p for p in presences if _is_mine(p, auth.puuid)), None)
    others = [p for p in presences if p is not mine]
    yours = {
        "puuid": auth.puuid,
        **(mine or {}),
        "product": "valorant",
        "private": encode_private(private),
    }
    return [yours, *others]


def iso_to_epoch(s: str | None) -> float | None:
    """Return the time an ISO date names, or None when it names none since 2000."""
    try:
        dt = datetime.fromisoformat(s or "")
        return dt.timestamp() if dt.year >= 2000 else None
    except (ValueError, TypeError, OverflowError, OSError):
        return None


def own_private(auth: LocalAuth) -> dict[str, Any] | None:
    """Return the private part of your own VALORANT presence, or None."""
    try:
        presences = chat_presences(auth)
    except (
        requests.RequestException,
        ClientNotReadyError,
        ValueError,
        AttributeError,
        TypeError,
    ) as e:
        _log(f"presence read failed: {e!r}")
        return None
    mine = (p["private"] for p in presences if _is_mine(p, auth.puuid) and p.get("private"))
    return decode_private(next(mine, None))


def _from_glz_party(snap: dict[str, Any], party: dict[str, Any]) -> None:
    if not _STATE.party_logged:
        _STATE.party_logged = True
        _log(f"party payload keys: {sorted(party)}")
    snap["state"] = party.get("State") or snap["state"]
    custom = (party.get("CustomGameData") or {}).get("Settings") or {}
    if "CUSTOM_GAME" in str(snap["state"]) and custom.get("Map"):
        snap["map"] = map_name_from_path(custom["Map"])


def party_snapshot(auth: LocalAuth) -> dict[str, Any]:
    """Return which party you're in, its state, and a custom game's map."""
    own = own_private(auth) or {}
    party_data = own.get("partyPresenceData") or {}
    party_id = party_data.get("partyId") or own.get("partyId")
    if not party_id:
        return {"available": False, "throttled": not own}
    snap = {
        "available": True,
        "partyId": party_id,
        "state": party_data.get("partyState") or "DEFAULT",
    }
    try:
        party = auth.glz_get(f"/parties/v1/parties/{party_id}")
    except requests.RequestException as e:
        # Your presence still says which party you're in.
        _log(f"party lookup failed: {type(e).__name__}: {e}")
        party = {}
    if isinstance(party, dict) and party.get("Members"):
        _from_glz_party(snap, party)
    else:
        # Not an answer, so the last one still stands.
        snap["throttled"] = True
    return snap


def _self_check() -> None:
    from unittest import mock

    from common.check import check

    friend = {"puuid": "them", "private": encode_private({"partyId": "theirs"})}
    yours = {"puuid": "me", "product": "valorant", "private": "stale", "state": "chat"}
    auth = mock.Mock(puuid="me")
    seen = {"partyId": "p", "queueId": "unrated"}
    for presences in ([friend, yours], [friend]):
        auth.local_get.return_value = {"presences": presences}
        with mock.patch(f"{__name__}._offline_presence_private", return_value=seen):
            read = chat_presences(auth)
            check(read[1:] == [friend] and own_private(auth) == seen, read)
            custom: dict[str, Any] = {"Members": [{}], "State": "CUSTOM_GAME_SETUP"}
            custom["CustomGameData"] = {"Settings": {"Map": "/Game/Maps/Ascent/Ascent"}}
            known = {"available": True, "partyId": "p"}
            for answer, said in (
                (custom, {"state": "CUSTOM_GAME_SETUP", "map": "Ascent"}),
                ({"Members": [{}], "State": "MATCHMAKING"}, {"state": "MATCHMAKING"}),
                ({"status": 429}, {"state": "DEFAULT", "throttled": True}),
            ):
                auth.glz_get.return_value = answer
                snap = party_snapshot(auth)
                check(snap == {**known, **said}, snap)
    with mock.patch(f"{__name__}._offline_presence_private", return_value=None):
        check(
            chat_presences(auth) == [friend] and own_private(auth) is None, "a friend's was yours"
        )
        auth.local_get.side_effect = ClientNotReadyError("gone")
        check(party_snapshot(auth) == {"available": False, "throttled": True})
    print("riot_chat self-check OK")


if __name__ == "__main__":
    _self_check()
