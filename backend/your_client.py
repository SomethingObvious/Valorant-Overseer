# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What VALORANT's client says of you: where you are, the score, your party, and its queue."""

from __future__ import annotations

import time
from typing import Any

import board_cache
from common import console_logger
from common.check import check
from common.riot import decode_private, encode_private
from common.system import process_names
from lookups import RETRY_SECS, said_no
from riot_chat import party_snapshot

IN_MATCH = ("PREGAME", "INGAME")
# Riot can list a match, and post its rating, a while after it ends. Until it
# does, a match list or a rank read this soon after one may be the old one.
SETTLE_SECS = 120.0
SEEN: dict[str, Any] = {
    "state": "",
    "matched": 0.0,
    # When the last match ended, its id, its queue, and who was in it.
    "left": 0.0,
    "last": "",
    "queue": "",
    "who": (),
    # Whose client it was.
    "me": "",
    "score": None,
}
GLZ_STATE: dict[str, Any] = {"at": 0.0, "state": ""}

PARTY: dict[str, Any] = {
    "who": "",
    "id": "",
    "seen": None,
    "at": 0.0,
    "heard": 0.0,
    "members": [],
    "owner": "",
}
_PARTY_SECS = 300.0
_GAME_EXE = "valorant-win64-shipping.exe"
_QUEUE: dict[str, Any] = {"at": 0.0, "data": None}

_log = console_logger("reveal")


def settling(puuid: str) -> bool:
    """Whether a player's last ranked match is so new that Riot may not have rated it."""
    return (
        0 <= time.time() - SEEN["left"] < SETTLE_SECS
        and SEEN["queue"] == "competitive"
        and puuid in SEEN["who"]
    )


def game_running() -> bool:
    """Whether VALORANT is open, or can't be looked for."""
    try:
        return _GAME_EXE in process_names()
    except Exception as e:
        _log(f"couldn't list processes to look for VALORANT: {e!r}")
        return True


def heard_lately() -> bool:
    """Whether VALORANT is open and your presence was readable a moment ago, with chat down now."""
    # The Riot Client's chat is down for a while as it opens, with no game open.
    return 0 <= time.time() - PARTY["heard"] < board_cache.HOLD_SECS and game_running()


def decoded(private: Any) -> dict[str, Any]:
    """Return a presence's private part decoded, or isValid False when it won't decode."""
    return decode_private(private) or {"isValid": False}


class YourClient:
    """The signed-in account and its tokens, asked where you are and who is with you."""

    def __init__(self, auth: Any) -> None:
        """Use `auth` for every call, fetching its tokens now so a closed client fails early."""
        self.auth = auth
        self.auth.headers()
        self.puuid = self.auth.puuid
        if PARTY["who"] != self.puuid:
            # The party of the account that was signed in before.
            PARTY.update(who=self.puuid, id="", seen=None, at=0.0, heard=0.0, members=[], owner="")
            _QUEUE["data"] = None

    def _own_private(self, presences: list[Any]) -> dict[str, Any] | None:
        own = next(
            (
                p
                for p in presences
                if p.get("puuid") == self.puuid and p.get("product") in (None, "valorant")
            ),
            None,
        )
        return None if own is None else decoded(own.get("private"))

    def game_state(self, presences: list[Any]) -> str:
        """Return where you are: MENUS, PREGAME or INGAME, from your own presence."""
        own = self._own_private(presences) or {"isValid": False}
        said = own.get("matchPresenceData", own).get("sessionLoopState", "MENUS")
        quiet = not said or not own.get("isValid", True)
        if quiet and (SEEN["state"] in IN_MATCH or not presences):
            # Chat being down is no sign that a match ended, or that none began.
            return self._state_from_glz()
        return said or "MENUS"

    def _state_from_glz(self) -> str:
        # Asked every second for as long as chat is down.
        if not 0 <= time.time() - GLZ_STATE["at"] < 5.0:
            GLZ_STATE.update(state=self._ask_glz_state(), at=time.time())
        return str(GLZ_STATE["state"])

    def _ask_glz_state(self) -> str:
        for state, where in (("INGAME", "core-game"), ("PREGAME", "pregame")):
            try:
                answer = self.auth.glz_get(f"/{where}/v1/players/{self.puuid}")
            except Exception as e:
                _log(f"couldn't ask for the match: {type(e).__name__}: {e}")
                answer = {}
            if answer.get("MatchID"):
                return state
            if not said_no(answer):
                # It didn't say you're not in one, so nothing has changed.
                return str(SEEN["state"] or "MENUS")
        return "MENUS"

    def own_party(self, presences: list[Any]) -> tuple[str, list[str]]:
        """Your party's id and every member of it, from the party service."""
        own = self._own_private(presences)
        if own is None or not own.get("isValid"):
            # Chat being down says nothing about who is in your party. In the
            # menus it can also mean that VALORANT closed.
            down = own is not None or not presences
            if SEEN["state"] in IN_MATCH or (down and heard_lately()):
                return PARTY["id"], PARTY["members"]
            return "", []
        data = own.get("partyPresenceData", own)
        party = data.get("partyId", "")
        if PARTY["id"] != party:
            PARTY.update(id=party, seen=None, at=0.0, members=[], owner="")
        PARTY["heard"] = time.time()
        # One member swapped for another changes the version and not the size.
        seen = (data.get("partySize"), data.get("partyVersion"))
        if not party:
            return "", []
        kept = PARTY["members"]
        if kept and PARTY["seen"] == seen and 0 <= time.time() - PARTY["at"] < _PARTY_SECS:
            return party, kept
        try:
            answer = self.auth.glz_get(f"/parties/v1/parties/{party}")
        except Exception as e:
            _log(f"party lookup failed: {type(e).__name__}: {e}")
            return party, kept
        rows = answer.get("Members") if isinstance(answer, dict) else None
        listed = [m for m in rows or [] if isinstance(m, dict) and m.get("Subject")]
        if not listed:
            return party, kept
        members = [m["Subject"] for m in listed]
        owner = next((m["Subject"] for m in listed if m.get("IsOwner")), "")
        PARTY.update(seen=seen, at=time.time(), members=members, owner=owner)
        return party, members

    def valorant_open(self, presences: list[Any]) -> bool:
        """Return whether VALORANT itself is running, by your own presence in it."""
        return any(
            p.get("puuid") == self.puuid and p.get("product") == "valorant" for p in presences
        )

    def party_members(self, presences: list[Any]) -> list[Any]:
        """Return the members of your party, from your friends' presences."""
        party, members = self.own_party(presences)
        levels: dict[str, int] = {}
        for p in presences if party else ():
            private = decoded(p.get("private"))
            if private.get("isValid") and (
                private.get("partyPresenceData", private).get("partyId", "") == party
            ):
                levels[p["puuid"]] = private.get("playerPresenceData", private).get(
                    "accountLevel", 0
                )
        for member in (self.puuid, *members):
            levels.setdefault(member, 0)
        return [{"puuid": p, "level": n} for p, n in levels.items()]

    def match_score(self, presences: list[Any]) -> dict[str, Any] | None:
        """Return the score of your match as your presence shows it, or None."""
        own = self._own_private(presences) or {"isValid": False}
        match = own.get("matchPresenceData", own)
        score = None
        for where in (match, own):
            ally = where.get("partyOwnerMatchScoreAllyTeam")
            enemy = where.get("partyOwnerMatchScoreEnemyTeam")
            if ally is not None or enemy is not None:
                ally, enemy = int(ally or 0), int(enemy or 0)
                score = {"ally": ally, "enemy": enemy, "round": ally + enemy + 1}
                break
        if not own.get("isValid", True):
            # Chat being down doesn't take the score back, so a presence that
            # isn't valid only counts when it's further into the match.
            kept = SEEN["score"]
            later = score and score["round"] > (kept["round"] if kept else 1)
            if not later or match.get("sessionLoopState") != "INGAME":
                score = kept
        SEEN["score"] = score
        return dict(score) if score else None

    def queue_status(self) -> dict[str, Any]:
        """Return your party's queue state, kept for three seconds."""
        now = time.time()
        kept = _QUEUE["data"]
        if kept is not None and 0 <= now - _QUEUE["at"] < 3.0:
            return kept
        try:
            snap = party_snapshot(self.auth)
        except Exception as e:
            _log(f"party snapshot failed: {type(e).__name__}: {e}")
            snap = {"available": False, "throttled": True}
        lately = 0 <= now - _QUEUE["at"] < RETRY_SECS
        if (
            snap.pop("throttled", None)
            and kept
            and (_same_party(kept, snap) if snap["available"] else lately)
        ):
            return kept
        _QUEUE.update(at=now, data=snap)
        return snap


def _same_party(kept: dict[str, Any], snap: dict[str, Any]) -> bool:
    # Your own presence says whether you left a party or its custom lobby,
    # even when the party can't be asked about.
    was, now = ("CUSTOM" in str(side.get("state")) for side in (kept, snap))
    return kept.get("partyId") == snap.get("partyId") and was == now


def _bare() -> tuple[YourClient, Any]:
    from unittest import mock

    auth = mock.Mock(puuid="me", shard="na", req_count=0)
    return YourClient(auth), auth


def _check_decoded() -> None:
    import base64

    check(decoded(encode_private({"isValid": True})) == {"isValid": True})
    for raw in (b"\xff\xfe", b"nope", b"[1]"):
        check(decoded(base64.b64encode(raw).decode()) == {"isValid": False}, raw)
    check(decoded("not base64!") == {"isValid": False})
    for hostile in (
        "[" * 3000,
        '{"a":' * 3000,
        '{"isValid": true, "partyPresenceData": null}',
        '{"isValid": true, "partyPresenceData": {"partySize": "9"}}',
        '{"isValid": true, "partyPresenceData": {"partyId": []}}',
        '{"isValid": true, "partySize": null, "partyId": "p"}',
    ):
        sent = base64.b64encode(hostile.encode()).decode()
        check(decoded(sent) == {"isValid": False}, hostile[:60])


def _check_state() -> None:
    import requests

    you, auth = _bare()
    SEEN["state"] = "INGAME"
    gone = {"httpStatus": 404, "errorCode": "RESOURCE_NOT_FOUND"}
    for answers, state in (
        ([{"MatchID": "m"}], "INGAME"),
        ([{"errorCode": "RATE_LIMITED", "status": 429}], "INGAME"),
        ([gone, {"MatchID": "m"}], "PREGAME"),
        ([gone, gone], "MENUS"),
    ):
        auth.glz_get.side_effect = answers
        GLZ_STATE["at"] = 0.0
        check(you.game_state([{"puuid": "me", "product": "lion"}]) == state, (answers, state))
    # A presence that doesn't say is no word that the match ended.
    blank = encode_private({"isValid": True, "matchPresenceData": {"sessionLoopState": None}})
    unsaid = [{"puuid": "me", "private": blank}]
    auth.glz_get.side_effect = [{"MatchID": "m"}]
    GLZ_STATE["at"] = 0.0
    check(you.game_state(unsaid) == "INGAME", "a null state ended the match")
    SEEN["state"] = "MENUS"
    check(you.game_state(unsaid) == "MENUS")
    # Said in the menus, and Overseer started in the middle of the match.
    hidden = encode_private({"isValid": False, "sessionLoopState": "INGAME"})
    off = [{"puuid": "me", "private": hidden}]
    asked = auth.glz_get.call_count
    GLZ_STATE["at"] = 0.0
    check(you.game_state(off) == "INGAME", "a match in progress read as the menus")
    check(auth.glz_get.call_count == asked, "the match server was asked from the menus")
    auth.glz_get.side_effect = requests.Timeout("slow")
    for before in ("", "MENUS"):
        SEEN["state"], GLZ_STATE["at"] = before, 0.0
        check(you.game_state([]) == "MENUS", before)
    asked = auth.glz_get.call_count
    for _ in range(3):
        you.game_state([])
    check(auth.glz_get.call_count == asked, "the match server is asked every second")
    SEEN["state"] = ""


def _check_party() -> None:
    from unittest import mock

    you, auth = _bare()

    def mine(version: int) -> list[dict[str, Any]]:
        party = {"partyId": "pp", "partySize": 2, "partyVersion": version}
        private = encode_private({"isValid": True, "partyPresenceData": party})
        return [{"puuid": "me", "private": private}]

    auth.glz_get.side_effect = [
        {"Members": [{"Subject": "me"}, {"Subject": "old", "IsOwner": True}]},
        {"httpStatus": 503},
        {"Members": [{"Subject": "me", "IsOwner": True}, {"Subject": "new"}]},
    ]
    check(you.own_party(mine(1))[1] == ["me", "old"] and PARTY["owner"] == "old")
    check(you.own_party(mine(2))[1] == ["me", "old"], "one failed request emptied the party")
    check(you.own_party(mine(2))[1] == ["me", "new"], "a swapped member was missed")

    SEEN["state"] = "MENUS"
    with mock.patch(f"{__name__}.game_running", return_value=True) as is_open:
        check(you.own_party([{"puuid": "me"}])[0] == "pp", "a chat outage emptied the lobby")
        check(you.own_party([{"puuid": "friend"}])[0] == "", "a closed game kept its party")
        check(you.own_party([])[0] == "pp", PARTY)
        is_open.return_value = False
        check(you.own_party([])[0] == "", "a Riot Client that just opened kept the party")
    # Another account signs in while the party is still held.
    other = YourClient(mock.Mock(puuid="other"))
    check(other.own_party([]) == ("", []), "the last account's party was shown")
    SEEN["state"] = ""


def _check_score() -> None:
    you, _ = _bare()
    # A presence that isn't valid counts only when it's further on.
    for valid, (ally, enemy), shown in (
        (False, (0, 0), None),
        (True, (4, 2), 7),
        (False, (3, 1), 7),
        (False, (9, 5), 15),
    ):
        match = {
            "sessionLoopState": "INGAME",
            "partyOwnerMatchScoreAllyTeam": ally,
            "partyOwnerMatchScoreEnemyTeam": enemy,
        }
        said = {"isValid": valid, "matchPresenceData": match, "partyPresenceData": {}}
        private = encode_private(said)
        got = you.match_score([{"puuid": "me", "product": "valorant", "private": private}])
        check((got or {}).get("round") == shown, (valid, ally, enemy, got))
    SEEN["score"] = None


def _check_queue() -> None:
    from unittest import mock

    import requests

    you, auth = _bare()
    kept = {"available": True, "map": "Ascent"}
    _QUEUE.update(at=time.time() - 5, data=kept)
    with mock.patch(f"{__name__}.party_snapshot", side_effect=requests.Timeout("slow")):
        check(you.queue_status() == kept, "one failed request lost the custom lobby's map")

    # Riot's party service fails while your own presence can still be read.
    def snapshot(
        own: dict[str, Any] | None, answer: dict[str, Any], *, ago: float = 5.0
    ) -> dict[str, Any]:
        auth.glz_get.side_effect, auth.glz_get.return_value = None, answer
        _QUEUE["at"] = time.time() - ago
        with mock.patch("riot_chat.own_private", return_value=own):
            return you.queue_status()

    _QUEUE.update(at=0.0, data=None)
    lobby = {"partyId": "pp", "partyPresenceData": {"partyState": "CUSTOM_GAME_SETUP"}}
    settings = {"CustomGameData": {"Settings": {"Map": "/Game/Maps/Ascent/Ascent"}}}
    whole = {"Members": [{"Subject": "me"}], "State": "CUSTOM_GAME_SETUP", **settings}
    check(snapshot(lobby, whole)["map"] == "Ascent")
    for own in (lobby, None):
        check(snapshot(own, {"httpStatus": 503}).get("map") == "Ascent", own)
    check(snapshot(lobby, {}, ago=90).get("map") == "Ascent", "you're still in that lobby")
    check("map" not in snapshot(None, {}, ago=90), "a lobby from before a restart kept its map")
    snapshot(lobby, whole)
    YourClient(mock.Mock(puuid="another"))
    check("map" not in snapshot(None, {}), "another account's lobby kept its map")
    snapshot(lobby, whole)
    for left in ({**lobby, "partyId": "new"}, {"partyId": "pp"}):
        check("map" not in snapshot(left, {"httpStatus": 503}), "a lobby you left kept its map")
        snapshot(lobby, whole)
        _QUEUE["at"] = 0.0
        auth.glz_get.side_effect = requests.Timeout("slow")
        with mock.patch("riot_chat.own_private", return_value=left):
            check("map" not in you.queue_status(), "a request that timed out kept its map")


if __name__ == "__main__":
    for part in (_check_decoded, _check_state, _check_party, _check_score, _check_queue):
        part()
    print("your_client self-check OK (presences, state, party, score, and custom lobby)")
