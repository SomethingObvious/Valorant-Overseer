# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Who plays together in your match: what Riot says, and what their last game shows."""

from __future__ import annotations

import time
from typing import Any

from common.check import check
from common.riot import encode_private
from kept_matches import YOURS
from match_details import DETAILS
from match_lists import LISTED
from your_client import YourClient, decoded


def party_map(
    you: YourClient, puuids: Any, presences: list[Any], *, custom: bool = False
) -> tuple[dict[str, Any], set[str]]:
    """Return each party Riot shows among `puuids`, and who Riot told the party of, alone or not."""
    own, everyone = you.own_party(presences)
    if custom:
        # Everybody in a custom lobby is in one party, on both teams.
        return {}, set()
    told = set(everyone).intersection(puuids) if own else set()
    parties: dict[str, list[Any]] = {}
    for p in presences:
        if p.get("puuid") not in puuids:
            continue
        priv = decoded(p.get("private"))
        if not priv.get("isValid"):
            continue
        party = priv.get("partyPresenceData", priv)
        size, pid = party.get("partySize", 0), party.get("partyId", "")
        if size > 1 and pid:
            parties.setdefault(pid, []).append(p["puuid"])
        elif size == 1:
            told.add(p["puuid"])
    if own and len(everyone) > 1:
        parties[own] = [m for m in puuids if m in everyone]
    found = {pid: m for pid, m in parties.items() if len(m) > 1}
    told.update(m for members in found.values() for m in members)
    return found, told


def _history_parties(puuids: list[str], team_of: dict[str, Any]) -> dict[str, list[str]]:
    out: dict[str, list[str]] = {}
    for puuid in puuids:
        hit = LISTED.get(puuid)
        md = DETAILS.get(hit[0][0]) if hit and hit[0] else None
        if not isinstance(md, dict):
            continue
        rows = {
            p.get("subject"): p.get("partyId")
            for p in md.get("players") or []
            if isinstance(p, dict)
        }
        pid = rows.get(puuid)
        mates = sorted(
            m for m in puuids if pid and rows.get(m) == pid and team_of.get(m) == team_of.get(puuid)
        )
        if pid and len(mates) > 1:
            out[str(pid)] = mates
    return out


def match_parties(
    you: YourClient,
    listed: list[dict[str, Any]],
    presences: list[Any],
    meta: dict[str, Any],
    *,
    custom: bool,
) -> tuple[dict[str, dict[str, Any]], set[str]]:
    """Return the party tag of everybody in one, and who Riot told the party of."""
    team_of = {p["Subject"]: p.get("TeamID") for p in listed}
    groups, told = party_map(you, list(team_of), presences, custom=custom)
    if presences:
        meta["told"] = (dict(groups), set(told))
    elif "told" in meta:
        # Chat is down, and this is what it last said.
        before, who = meta["told"]
        groups = {**before, **groups}
        told |= who
    sure = set(groups)
    meta["parties"] = {**meta.get("parties", {}), **_history_parties(list(team_of), team_of)}
    # In a custom match the whole lobby is one party, so there's no guess.
    if not custom:
        _add_earlier(groups, meta["parties"], told)
    if you.puuid:
        YOURS.update(next((ms for ms in groups.values() if you.puuid in ms), [you.puuid]))
    return _tags(groups, sure), told


def _add_earlier(
    groups: dict[str, list[str]], earlier: dict[str, list[str]], told: set[str]
) -> None:
    grouped = {m for members in groups.values() for m in members}
    for party, mates in earlier.items():
        members = [m for m in mates if m not in told]
        # One that is still together keeps its ID, and Riot's word on it.
        if party not in groups and len(members) > 1 and grouped.isdisjoint(members):
            groups[party] = members
            grouped.update(members)


def _tags(groups: dict[str, list[str]], sure: set[str]) -> dict[str, dict[str, Any]]:
    found: dict[str, dict[str, Any]] = {}
    for number, (party, members) in enumerate(groups.items(), 1):
        for m in members:
            found[m] = {
                "id": party,
                "number": number,
                "size": len(members),
                "earlier": party not in sure,
            }
    return found


def _presence(puuid: str, party: str = "p1", size: int = 5) -> dict[str, Any]:
    private = {"isValid": True, "partyPresenceData": {"partyId": party, "partySize": size}}
    return {"puuid": puuid, "private": encode_private(private)}


def _check_chat() -> None:
    from unittest import mock

    stack = ["me", "f1", "s1", "s2", "s3"]
    auth = mock.Mock(puuid="me")
    auth.glz_get.return_value = {"Members": [{"Subject": s} for s in stack]}
    you = YourClient(auth)
    chat = [_presence("me"), _presence("f1")]
    found, told = party_map(you, [*stack, "enemy"], chat)
    check(found == {"p1": stack}, found)
    check(told == set(stack), told)
    _, told = party_map(you, ["f2", "enemy"], [_presence("f2", "p2", 1)])
    check(told == {"f2"}, "a friend who queued alone wasn't noted")
    lobby = {m["puuid"] for m in you.party_members(chat)}
    check(lobby == set(stack), lobby)
    check(auth.glz_get.call_count == 1, auth.glz_get.call_args_list)
    you.own_party([_presence("me", size=4)])
    check(auth.glz_get.call_count == 2, auth.glz_get.call_args_list)


def _check_history() -> None:
    LISTED["x"] = (["last"], "competitive", time.time())
    DETAILS.put(
        "last",
        {
            "players": [
                {"subject": "x", "partyId": "d"},
                {"subject": "y", "partyId": "d"},
                {"subject": "z", "partyId": "e"},
            ]
        },
    )
    together = _history_parties(["x", "y", "z"], {"x": "Red", "y": "Red", "z": "Red"})
    check(together == {"d": ["x", "y"]}, together)
    check(_history_parties(["x", "y"], {"x": "Red", "y": "Blue"}) == {})


if __name__ == "__main__":
    _check_chat()
    _check_history()
    print("parties self-check OK (from chat, and from an earlier game)")
