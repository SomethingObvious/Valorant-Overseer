# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Who a player is: their Riot ID and account level."""

from __future__ import annotations

import os
import time
from typing import Any

import requests
from common import console_logger
from common.check import check
from common.riot import own_headers
from lookups import MANY, RETRY_SECS, cache_put, due
from match_details import detail
from match_tally import player_in
from vconstants import ROUTING

# How soon a name that didn't come is asked for again.
NAME_RETRY_SECS = 10.0
# Riot IDs found and when, by puuid. A lobby asked the name service for the
# same names every tick, and a name rarely changes.
_NAMES: dict[str, tuple[str, float]] = {}
_NAME_SECS = 3600.0
_NAMES_MAX = 500
_NAMES_FAILED = {"at": 0.0}
_ACCOUNTS: dict[str, tuple[str | None, float]] = {}
LEVELS: dict[str, int] = {}
# Players whose level couldn't be found, and when. They are left alone for a
# minute.
_NO_LEVEL: dict[str, float] = {}

_log = console_logger("reveal")


def fallback_name(puuid: str) -> str:
    """Return what a player is called while Riot gives no name."""
    return f"Player-{(puuid or '????')[:4].upper()}"


def riot_names(auth: Any, asked: list[str], *, again: bool = False) -> dict[str, str] | None:
    """Return the Riot IDs Riot's name service gives for `asked`, or None if it's out of reach."""
    try:
        rows = auth.pd_put("/name-service/v2/players", asked)
        if again and isinstance(rows, dict) and rows.get("errorCode"):
            rows = auth.pd_put("/name-service/v2/players", asked, refresh=True)
    except Exception as e:
        _log(f"name lookup failed for {len(asked)} players: {type(e).__name__}: {e}")
        return None
    if not isinstance(rows, list):
        why = rows.get("errorCode") if isinstance(rows, dict) else None
        _log(f"name service answered {why or 'nothing'} for {len(asked)} players")
        return None
    found: dict[str, str] = {}
    for row in rows:
        if not isinstance(row, dict):
            continue
        game, tag = row.get("GameName") or "", row.get("TagLine") or ""
        if row.get("Subject"):
            # Blank for an account without a name, such as a deleted one.
            found[row["Subject"]] = (f"{game}#{tag}" if tag else game) if game.strip() else ""
    return found


def reveal_names(auth: Any, puuids: list[str]) -> dict[str, Any]:
    """Return the Riot IDs Riot's name service gives for `puuids`, kept once known."""
    kept = {p: _NAMES[p] for p in puuids if p in _NAMES}
    names = {p: name for p, (name, _) in kept.items()}
    now = time.time()
    asked = [p for p in puuids if p not in kept or not 0 <= now - kept[p][1] < _NAME_SECS]
    # A request that gets no answer costs the board eight seconds, so one for
    # names already on show waits longer.
    wait = RETRY_SECS if names.keys() >= set(asked) else NAME_RETRY_SECS
    if not asked or 0 <= now - _NAMES_FAILED["at"] < wait:
        return names
    found = riot_names(auth, asked, again=True)
    if found is None:
        _NAMES_FAILED["at"] = time.time()
        return names
    missing = [p for p in asked if p not in found]
    if len(missing) <= 3:
        for puuid in missing:
            one = riot_names(auth, [puuid])
            if one is None:
                _NAMES_FAILED["at"] = time.time()
                break
            found.update(one)
    names.update({p: name for p, name in found.items() if name or p not in names})
    for puuid in asked:
        if found.get(puuid):
            cache_put(_NAMES, _NAMES_MAX, puuid, (found[puuid], now))
    return names


def reveal_via_account_api(puuid: str) -> str | None:
    """Return a Riot ID from the account API, when RIOT_API_KEY is set, kept until a restart."""
    kept = _ACCOUNTS.get(puuid)
    if kept and (kept[1] == float("inf") or not due(kept[1])):
        return kept[0]
    key = os.getenv("RIOT_API_KEY", "").strip()
    if not key:
        return None
    cluster = ROUTING.get(os.getenv("RIOT_REGION", "na").strip().lower(), "americas")
    url = f"https://{cluster}.api.riotgames.com/riot/account/v1/accounts/by-puuid/{puuid}"
    name: str | None = None
    # Kept for good, unless Riot was busy or out of reach, which says
    # nothing about this player.
    until = float("inf")
    try:
        got = requests.get(url, headers={"X-Riot-Token": key}, timeout=8, auth=own_headers)
        if got.ok:
            account = got.json()
            if account.get("gameName"):
                name = "#".join(filter(None, (account["gameName"], account.get("tagLine"))))
        elif got.status_code in (401, 403):
            _log("account-v1 rejected the key (check RIOT_API_KEY)")
        elif got.status_code == 429 or got.status_code >= 500:
            _log(f"account-v1 answered HTTP {got.status_code} for {puuid[:8]}")
            until = time.time() + RETRY_SECS
    except (OSError, ValueError, AttributeError) as e:
        _log(f"account-v1 lookup failed for {puuid[:8]}: {type(e).__name__}: {e}")
        until = time.time() + RETRY_SECS
    cache_put(_ACCOUNTS, MANY, puuid, (name, until))
    return name


def resolve_identity(
    puuid: str, name_service: dict[str, Any], ident: dict[str, Any]
) -> tuple[str, int, bool]:
    """Return a player's name, level and whether the level is hidden."""
    name = name_service.get(puuid) or reveal_via_account_api(puuid)
    return (
        name or fallback_name(puuid),
        ident.get("AccountLevel", 0) or 0,
        ident.get("HideAccountLevel", False),
    )


def level_from_history(auth: Any, puuid: str) -> int:
    """Return a player's account level from their match history, kept once found."""
    cached = LEVELS.get(puuid)
    if cached is not None:
        return cached
    if time.monotonic() - _NO_LEVEL.get(puuid, -RETRY_SECS) < RETRY_SECS:
        return 0
    level = 0
    try:
        # The board waits on this, so it doesn't wait for Riot's limit.
        hist = auth.pd_get(
            f"/match-history/v1/history/{puuid}?startIndex=0&endIndex=1", background=True
        )
        entries = hist.get("History") if isinstance(hist, dict) else None
        mid = entries[0].get("MatchID") if entries else None
        md = detail(auth, mid, background=True) if mid else None
        if isinstance(md, dict):
            level = int((player_in(md, puuid) or {}).get("accountLevel", 0) or 0)
        if not level and (isinstance(md, dict) or md == "failed" or entries == []):
            cache_put(_NO_LEVEL, MANY, puuid, time.monotonic())
    except Exception as e:
        # A 0 from here looks like an account that really is level 0, so
        # the failure has to leave a trace.
        _log(f"level lookup failed for {puuid[:8]}: {type(e).__name__}: {e}")
    if level > 0:
        cache_put(LEVELS, MANY, puuid, level)
    return level


def _check_names() -> None:
    from unittest import mock

    asker = mock.Mock()
    asker.pd_put.return_value = [{"Subject": "a", "GameName": "Ace", "TagLine": "1"}]
    check(reveal_names(asker, ["a", "b"]) == {"a": "Ace#1"})
    asker.pd_put.reset_mock()
    asker.pd_put.return_value = []
    check(reveal_names(asker, ["a", "b"]) == {"a": "Ace#1"})
    check([c.args[1] for c in asker.pd_put.call_args_list] == [["b"], ["b"]])
    _NAMES.clear()


def _check_names_kept() -> None:
    from unittest import mock

    auth = mock.Mock()
    # One name service failure keeps the old name, and an hour asks again.
    auth.pd_put.return_value = [{"Subject": "a", "GameName": "Old", "TagLine": "1"}]
    reveal_names(auth, ["a"])
    with mock.patch.object(time, "time", return_value=time.time() + _NAME_SECS + 1):
        auth.pd_put.return_value = []
        check(reveal_names(auth, ["a"]) == {"a": "Old#1"}, "a failed lookup lost the name")
        auth.pd_put.return_value = [{"Subject": "a", "GameName": "New", "TagLine": "1"}]
        check(reveal_names(auth, ["a"]) == {"a": "New#1"}, "a changed name wasn't picked up")
    # A name service that is down is asked once, and then left alone.
    later = time.time() + 3 * _NAME_SECS
    with mock.patch.object(auth, "pd_put", side_effect=requests.Timeout("slow")) as asked:
        for waited, who, calls in ((0, "a", 1), (20, "a", 1), (20, "b", 2), (90, "a", 3)):
            with mock.patch.object(time, "time", return_value=later + waited):
                got = reveal_names(auth, [who])
            check((got.get("a"), asked.call_count) == ("New#1" if who == "a" else None, calls))
    # An error is no answer either, and neither is silence halfway through.
    ace = {"Subject": "a", "GameName": "Ace", "TagLine": "1"}
    for answers in ([{"httpStatus": 503}], [[ace], requests.Timeout("slow")]):
        _NAMES_FAILED["at"] = 0.0
        _NAMES.clear()
        with mock.patch.object(auth, "pd_put", side_effect=answers) as asked:
            for _ in range(2):
                reveal_names(auth, ["a", "b", "c"])
        check(asked.call_count == len(answers), asked.call_args_list)


def _check_account_api() -> None:
    from unittest import mock

    sova = mock.Mock(ok=True, status_code=200)
    sova.json.return_value = {"gameName": "Sova", "tagLine": "NA1"}
    answers = [requests.Timeout("slow"), mock.Mock(ok=False, status_code=429), sova]
    with (
        mock.patch.dict(os.environ, {"RIOT_API_KEY": "key"}),
        mock.patch.object(requests, "get", side_effect=answers) as get,
        mock.patch.object(time, "time", return_value=1000.0) as clock,
    ):
        for _ in answers[:2]:
            check(reveal_via_account_api("them") is None)
            clock.return_value += RETRY_SECS - 1
            check(reveal_via_account_api("them") is None)
            clock.return_value += 1
        check(reveal_via_account_api("them") == "Sova#NA1")
        clock.return_value += 86400
        check(reveal_via_account_api("them") == "Sova#NA1")
    check(get.call_count == 3, get.call_args_list)


def _check_levels() -> None:
    from unittest import mock

    from match_details import FAILED, UNANSWERED

    auth = mock.Mock(puuid="me")
    # A level Riot gives as 0 is asked for once a minute, and one that nobody
    # answered for is asked for again.
    for answer, calls in (({"httpStatus": 503}, 2), ({"History": []}, 1)):
        auth.pd_get.reset_mock()
        auth.pd_get.return_value = answer
        check(level_from_history(auth, "new") == level_from_history(auth, "new") == 0)
        check(auth.pd_get.call_count == calls, (answer, auth.pd_get.call_args_list))
        _NO_LEVEL.clear()
    # One history lookup and one for its match, unless Riot's limit was in the way.
    newest = {"History": [{"MatchID": "lost"}]}
    for answer, calls in (({"httpStatus": 404}, 2), ({"httpStatus": 503}, 2), ({"status": 429}, 4)):
        auth.pd_get.reset_mock()
        auth.pd_get.side_effect = [newest, answer] * 2
        check(level_from_history(auth, "new") == level_from_history(auth, "new") == 0)
        check(auth.pd_get.call_count == calls, (answer, auth.pd_get.call_args_list))
        check("new" not in LEVELS, "a level nobody gave was kept")
        for noted in (_NO_LEVEL, FAILED, UNANSWERED):
            noted.clear()
    auth.pd_get.side_effect = None
    auth.pd_get.return_value = {"errorCode": "RATE_LIMITED", "status": 429}
    check(level_from_history(auth, "new") == 0 and auth.pd_get.call_args.kwargs["background"])


if __name__ == "__main__":
    _check_names()
    _check_names_kept()
    _check_account_api()
    _check_levels()
    print("identity self-check OK (names kept, asked for again, and levels)")
