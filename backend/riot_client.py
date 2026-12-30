# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Riot's servers, asked with the sign-in of the VALORANT client on this PC."""

from __future__ import annotations

import math
import os
import re
import time
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any

import requests
from board_pulse import note_move
from common import console_logger
from common.riot import own_headers
from riot_budget import BUDGET, Budget, family
from riot_chat import own_private
from riot_local import ClientNotReadyError, ask_client, lockfile_path, read_lockfile, riot_running
from riot_log import GameNotStartedError, last_run, read_region, version_from_log
from riot_web import session

if TYPE_CHECKING:
    from collections.abc import Callable


@dataclass
class _Version:
    # The log VALORANT had begun when the version was found, and whether the
    # version came from the running game.
    name: str | None = None
    run: bytes = b""
    sure: bool = False


_VERSION = _Version()

# The client's token, by the lockfile it came through: the headers, whose
# they are and when they were fetched. Every tick makes a new LocalAuth. The
# lockfile can stay the same when somebody signs in to another account, so
# they are only kept for one tick's worth of calls.
_TOKENS: dict[tuple[str, str], tuple[dict[str, Any], str, float]] = {}
_TOKEN_SECS = 5.0

_THROTTLED = {"errorCode": "RATE_LIMITED", "status": 429}

_ID = re.compile(r"[0-9a-fA-F]{8}-[0-9a-fA-F-]{27}")
_REFUSED: set[tuple[str, int]] = set()

_log = console_logger("riot_client")


def _retry_after(resp: requests.Response) -> float:
    # Capped like the learned window, since a hold this long stops every
    # lookup, and an "inf" would make time.sleep raise.
    try:
        return min(300.0, max(0.0, float(resp.headers.get("Retry-After") or 0)))
    except (TypeError, ValueError):
        return 0.0


def _note_answer(name: str, resp: requests.Response) -> None:
    # Logged once for each kind of call until one like it works, because a
    # server that is down answers every tick the same way.
    path = _ID.sub("*", name.partition("?")[0])
    if resp.ok:
        _REFUSED.difference_update([seen for seen in list(_REFUSED) if seen[0] == path])
    elif (path, resp.status_code) not in _REFUSED:
        _REFUSED.add((path, resp.status_code))
        _log(f"HTTP {resp.status_code} for {path}")


def _body(resp: requests.Response) -> dict[str, Any]:
    try:
        return resp.json()
    except ValueError:
        return {}


def _token_refused(resp: requests.Response) -> bool:
    # Riot answers an expired token with a 400 and this code in its body.
    if resp.status_code == 401:
        return True
    if resp.status_code != 400:
        return False
    try:
        return resp.json().get("errorCode") == "BAD_CLAIMS"
    except (AttributeError, ValueError):
        return False


def _version_from_api() -> str | None:
    try:
        got = requests.get(
            "https://valorant-api.com/v1/version", timeout=6, auth=own_headers
        ).json()
        return (got.get("data") or {}).get("riotClientVersion") or None
    except (OSError, ValueError, AttributeError) as e:
        _log(f"no version from valorant-api ({e!r})")
        return None


class LocalAuth:
    """The VALORANT client on this PC, and Riot's servers reached with its tokens."""

    def __init__(self, *, region: bool = True) -> None:
        """Read the lockfile, and the region from the client's log unless `region` is off."""
        self.lockfile = read_lockfile()
        self.played_by: str | None = None
        self.kept_headers: dict[str, Any] | None = None
        self.puuid = ""
        self.req_count = 0
        if not region:
            return
        _, self.shard, glz, self.played_by = read_region()
        self.pd_url = f"https://pd.{self.shard}.a.pvp.net"
        self.glz_url = f"https://glz-{glz[0]}.{glz[1]}.a.pvp.net"

    @staticmethod
    def available() -> bool:
        """Return whether the Riot client is running."""
        # A client that crashed leaves its lockfile behind.
        return lockfile_path().is_file() and riot_running()

    def client_version(self) -> str:
        """Return the client's version, from its presence, valorant-api or its log."""
        # A patch comes between two runs of VALORANT, so what the running game
        # says holds for that run, and the other two only until it says.
        kept = _VERSION.name if _VERSION.run == last_run() else None
        if kept and _VERSION.sure:
            return kept
        where, found = "local presence", self._version_from_presence()
        sure = found is not None
        if not found and not kept:
            where, found = "valorant-api", _version_from_api()
            if not found:
                where, found = "ShooterGame.log", version_from_log()
        if found:
            if found != _VERSION.name:
                _log(f"client version ({where}): {found}")
            _VERSION.name, _VERSION.sure, _VERSION.run = found, sure, last_run()
        return _VERSION.name or "release-09.00"

    def _version_from_presence(self) -> str | None:
        # Only yours, since a friend can be on another version and the
        # stand-in Appear Offline adds says "unknown".
        private = own_private(self) or {}
        party = private.get("partyPresenceData") or {}
        found = party.get("partyClientVersion") or private.get("partyClientVersion")
        return str(found) if found and found != "unknown" else None

    def headers(self, *, refresh: bool = False) -> dict[str, Any]:
        """Return the headers Riot's servers want, with this account's tokens."""
        if self.kept_headers and not refresh:
            return self.kept_headers
        key = (str(self.lockfile.get("port")), str(self.lockfile.get("password")))
        kept = _TOKENS.get(key)
        if refresh or not kept or not 0 <= time.time() - kept[2] < _TOKEN_SECS:
            kept = _TOKENS[key] = (*self._fetch_headers(), time.time())
        self.puuid = kept[1]
        if self.played_by and self.played_by.lower() != str(kept[1]).lower():
            # The region came from a game another account played, and theirs
            # can be a different one.
            msg = "VALORANT hasn't started for this account yet"
            raise GameNotStartedError(msg)
        self.kept_headers = kept[0]
        return self.kept_headers

    def _fetch_headers(self) -> tuple[dict[str, Any], str]:
        resp = ask_client(self.lockfile, "/entitlements/v1/token")
        try:
            ent = resp.json()
        except ValueError:
            ent = None
        if not isinstance(ent, dict) or not all(
            k in ent for k in ("subject", "accessToken", "token")
        ):
            msg = f"entitlements not ready (HTTP {resp.status_code})"
            raise ClientNotReadyError(msg)
        self.puuid = ent["subject"]
        headers = {
            "Authorization": f"Bearer {ent['accessToken']}",
            "X-Riot-Entitlements-JWT": ent["token"],
            "X-Riot-ClientPlatform": (
                "ew0KCSJwbGF0Zm9ybVR5cGUiOiAiUEMiLA0KCSJwbGF0Zm9ybU9TIjog"
                "IldpbmRvd3MiLA0KCSJwbGF0Zm9ybU9TVmVyc2lvbiI6ICIxMC4wLjE5"
                "MDQyLjEuMjU2LjY0Yml0IiwNCgkicGxhdGZvcm1DaGlwc2V0IjogIlVua25vd24iDQp9"
            ),
            "X-Riot-ClientVersion": self.client_version(),
            "User-Agent": "ShooterGame/13 Windows/10.0.19043.1.256.64bit",
        }
        return headers, self.puuid

    def _send(self, name: str, ask: Callable[[dict[str, Any]], requests.Response]) -> Any:
        # Riot can ask for a pause while this waited its turn, and a call sent
        # into it only makes the pause longer.
        if BUDGET.held_secs(name) > 0:
            return None
        try:
            used = self.headers()
            self.req_count += 1
            resp = ask(used)
            if _token_refused(resp):
                fresh = self.headers(refresh=True)
                if fresh != used:
                    self.req_count += 1
                    resp = ask(fresh)
        finally:
            note_move()
        _note_answer(name, resp)
        return resp

    def _ask(self, name: str, ask: Callable[[dict[str, Any]], requests.Response]) -> dict[str, Any]:
        resp = self._send(name, ask)
        if resp is None:
            return dict(_THROTTLED)
        if resp.status_code == 429:
            BUDGET.hold(name, _retry_after(resp) or 3.0)
            return dict(_THROTTLED)
        return _body(resp)

    def glz_get(self, endpoint: str) -> dict[str, Any]:
        """Return a GET from the glz server, the one that runs matches and parties."""
        name = f"glz:{endpoint}"
        if BUDGET.held_secs(name) > 0:
            return dict(_THROTTLED)
        BUDGET.throttle(name)
        url = self.glz_url + endpoint
        return self._ask(name, lambda h: session().get(url, headers=h, timeout=8))

    def pd_get(
        self,
        endpoint: str,
        *,
        retries: int = 0,
        background: bool = False,
        urgent: bool = False,
        patience: float = math.inf,
    ) -> dict[str, Any]:
        """Return a GET from the pd server, retrying a 429 `retries` times with backoff.

        One that Riot's limit would hold back for longer than `patience` seconds
        isn't sent, and comes back as a 429.
        """
        budgeted = family(endpoint) == "other"
        url = self.pd_url + endpoint
        pause = 3.0
        for _ in range(retries + 1):
            if not background:
                sent = BUDGET.throttle(endpoint, budget=budgeted, urgent=urgent, patience=patience)
                if not sent:
                    return dict(_THROTTLED)
            elif BUDGET.held_secs(endpoint) > 0 or (budgeted and BUDGET.take(background=True) > 0):
                return dict(_THROTTLED)
            else:
                BUDGET.throttle(endpoint, background=True)
            resp = self._send(endpoint, lambda h: session().get(url, headers=h, timeout=8))
            if resp is None:
                continue
            if resp.status_code != 429:
                return _body(resp)
            asked = _retry_after(resp) or pause
            BUDGET.hold(endpoint, asked)
            if budgeted:
                BUDGET.lockout(asked)
            pause += 3.0
        return dict(_THROTTLED)

    def pd_put(self, endpoint: str, payload: Any, *, refresh: bool = False) -> dict[str, Any]:
        """Return a PUT to the pd server."""
        if BUDGET.held_secs(endpoint) > 0:
            return dict(_THROTTLED)
        BUDGET.throttle(endpoint)
        if refresh:
            self.headers(refresh=True)
        url = self.pd_url + endpoint
        return self._ask(endpoint, lambda h: session().put(url, headers=h, json=payload, timeout=8))

    def storefront(self) -> dict[str, Any]:
        """Return the player's current storefront (read-only POST with empty body)."""
        if not self.puuid:
            self.headers()
        endpoint = f"/store/v3/storefront/{self.puuid}"
        if BUDGET.held_secs(endpoint) > 0:
            return dict(_THROTTLED)
        BUDGET.throttle(endpoint)
        url = self.pd_url + endpoint
        return self._ask(endpoint, lambda h: session().post(url, headers=h, json={}, timeout=8))

    def shared_get(self, endpoint: str) -> dict[str, Any]:
        """Return a GET from the shard's shared server, the one that lists the acts."""
        name = f"shared:{endpoint}"
        url = f"https://shared.{self.shard}.a.pvp.net{endpoint}"
        return self._ask(name, lambda h: session().get(url, headers=h, timeout=8))

    def local_get(self, endpoint: str) -> dict[str, Any]:
        """Return a GET from the client's own API on 127.0.0.1."""
        resp = ask_client(self.lockfile, endpoint)
        _note_answer(f"local:{endpoint}", resp)
        return resp.json()


class RiotClient:
    """What the environment says: the Riot API key and where data comes from."""

    def __init__(self) -> None:
        """Read RIOT_API_KEY and DATA_SOURCE from the environment."""
        self.api_key = os.getenv("RIOT_API_KEY", "").strip()
        self.source_pref = os.getenv("DATA_SOURCE", "auto").strip().lower()


def _signed_in() -> LocalAuth:
    auth = object.__new__(LocalAuth)
    auth.pd_url, auth.glz_url = "https://pd.eu.a.pvp.net", "https://glz-eu-1.eu.a.pvp.net"
    auth.kept_headers, auth.req_count, auth.puuid = {"Authorization": "Bearer old"}, 0, "me"
    return auth


def _answer(status: int, body: Any = None, **headers: str) -> Any:
    from unittest import mock

    got = mock.Mock(status_code=status, ok=status < 400, headers=headers)
    got.json.return_value = {} if body is None else body
    return got


def _check_holds(budget: Budget) -> None:
    from unittest import mock

    from common.check import check

    auth = _signed_in()
    names = "/name-service/v2/players"
    busy = _answer(429, **{"Retry-After": "30"})
    with mock.patch(f"{__name__}.session") as opened:
        web = opened.return_value
        budget.hold("/match-history/x", 60.0)
        web.put.return_value = _answer(200, [])
        found: Any = auth.pd_put(names, [])
        check(found == [] and budget.held_secs(names) == 0, "history held the names")
        web.put.return_value = busy
        for _ in range(3):
            check(auth.pd_put(names, []).get("status") == 429)
        check(web.put.call_count == 2, "names were asked for in a pause")

        def paused_meanwhile(endpoint: str, **_more: bool) -> None:
            budget.hold(endpoint, 30.0)

        with mock.patch.object(budget, "throttle", side_effect=paused_meanwhile):
            check(auth.pd_get("/mmr/v1/players/x").get("status") == 429)
        check(not web.get.called, "a rank was asked for in a pause")

        with mock.patch.object(budget, "take") as taken:
            check(auth.pd_get("/match-details/x", background=True).get("status") == 429)
            check(not taken.called, "a lookup that never went out was counted")
        budget.holds["other"] = 0.0

        def held_meanwhile(**_more: bool) -> float:
            budget.hold("/match-details/x", 30.0)
            return 0.0

        with (
            mock.patch.object(budget, "take", side_effect=held_meanwhile),
            mock.patch("time.sleep", side_effect=AssertionError("a deeper read waited out a hold")),
        ):
            check(auth.pd_get("/match-details/x", background=True).get("status") == 429)
        check(not web.get.called, "a deeper read went out in a pause")

        web.get.return_value = busy
        check(auth.glz_get("/parties/v1/parties/p").get("status") == 429)
        check(auth.glz_get("/parties/v1/parties/p").get("status") == 429)
        check(web.get.call_count == 1, web.get.call_count)
        budget.holds["other"] = 0.0
        web.post.return_value = _answer(200, {"AccessoryStore": {}})
        check(auth.storefront() == {"AccessoryStore": {}})
        budget.hold(f"/store/v3/storefront/{auth.puuid}", 30.0)
        check(auth.storefront().get("status") == 429)
        check(web.post.call_count == 1, web.post.call_count)
    check(29 < budget.held_secs("glz:/x") <= 30, budget.holds)
    for said, held in (("inf", 300.0), ("99999", 300.0), ("nan", 0.0), ("soon", 0.0)):
        check(_retry_after(_answer(429, **{"Retry-After": said})) == held, said)


def _check_answers(budget: Budget) -> None:
    from contextvars import copy_context
    from unittest import mock

    from board_pulse import board_moved, for_board
    from common.check import check, refused

    auth = _signed_in()
    with mock.patch(f"{__name__}.session") as opened, mock.patch(f"{__name__}._log") as logged:
        web = opened.return_value
        web.get.return_value = _answer(429, **{"Retry-After": "30"})
        auth.glz_get("/parties/v1/parties/p")
        check(budget.held_secs("/match-details/") == 0, budget.holds)
        budget.holds["glz"] = 0.0
        logged.reset_mock()
        web.get.return_value = _answer(503)
        auth.glz_get("/core-game/v1/players/0b5e55ed-6a3e-4f1a-9c00-00000000a11e")
        auth.glz_get("/core-game/v1/players/0b5e55ed-6a3e-4f1a-9c00-00000000a11f")
        said = [str(call.args[0]) for call in logged.call_args_list]
        check(said == ["HTTP 503 for glz:/core-game/v1/players/*"], said)

        fresh = {"Authorization": "Bearer new"}

        def refreshed(*, refresh: bool = False) -> dict[str, Any]:
            return fresh if refresh else {"Authorization": "Bearer old"}

        web.get.side_effect = [_answer(400, {"errorCode": "BAD_CLAIMS"}), _answer(200, {"a": 1})]
        with mock.patch.object(auth, "headers", side_effect=refreshed):
            check(auth.glz_get("/session/v1/x") == {"a": 1}, "an expired token wasn't replaced")
            check(web.get.call_args.kwargs["headers"] == fresh)
            web.get.side_effect = [_answer(400, {"errorCode": "MISSING"})]
            check(auth.glz_get("/session/v1/x") == {"errorCode": "MISSING"}, "asked again")

        waiting = copy_context()
        waiting.run(for_board)
        web.get.side_effect = requests.ConnectionError("dead")
        refused(lambda: waiting.run(auth.glz_get, "/x"), requests.ConnectionError)
        check(board_moved() > 0, "a lookup that failed didn't count as the board moving")


def _check_version(_budget: Budget) -> None:
    from unittest import mock

    from common.check import check

    auth = _signed_in()
    with (
        mock.patch(f"{__name__}._VERSION", _Version()),
        mock.patch(f"{__name__}.last_run", return_value=b"monday") as run,
        mock.patch.object(auth, "_version_from_presence", return_value=None) as running,
        mock.patch(f"{__name__}._version_from_api", return_value="old") as api,
        mock.patch(f"{__name__}._log"),
    ):
        check([auth.client_version() for _ in range(2)] == ["old"] * 2 and api.call_count == 1)
        running.return_value = "monday's"
        check(auth.client_version() == "monday's", "the running game's version was passed over")
        running.return_value = "patched"
        check(auth.client_version() == "monday's", "asked again in the same run")
        run.return_value = b"tuesday"
        check(auth.client_version() == "patched", "a patch kept the old version")


def _check_sign_in(_budget: Budget) -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    from common.check import check

    def not_ready(ask: Callable[[], object]) -> bool:
        try:
            ask()
        except ClientNotReadyError:
            return True
        return False

    with tempfile.TemporaryDirectory() as tmp:
        log, lockfile = Path(tmp) / "ShooterGame.log", Path(tmp) / "lockfile"
        lockfile.write_text("Riot Client:1:2:pw:https", encoding="utf-8")
        with (
            mock.patch("riot_log.log_path", return_value=log),
            mock.patch("riot_local.lockfile_path", return_value=lockfile),
            mock.patch(f"{__name__}.lockfile_path", return_value=lockfile),
        ):
            mine, theirs = "a" * 8 + "-1111-1111-1111-" + "1" * 12, "b" * 8 + "-2" * 14
            log.write_text(
                "Log file open, another account's\n"
                f"LogHttp: GET https://pd.na.a.pvp.net/account-xp/v1/players/{mine}\n"
                "LogHttp: GET https://glz-na-1.na.a.pvp.net/session/v1/sessions/me\n",
                encoding="utf8",
            )
            for who, plays in ((mine, True), (theirs, False)):
                with mock.patch.object(LocalAuth, "_fetch_headers", return_value=({"A": "b"}, who)):
                    _TOKENS.clear()
                    signed = LocalAuth()
                    try:
                        read = bool(signed.headers())
                    except GameNotStartedError:
                        read = False
                    log.rename(tmp + "/gone")
                    anywhere = LocalAuth(region=False)
                    anywhere.headers()
                    Path(tmp, "gone").rename(log)
                check(read is plays, f"{who} read as playing: {read}")
                check(signed.req_count == 0, "a sign-in that asked Riot nothing was counted")
                check(signed.puuid == anywhere.puuid == who, "whose sign-in it is went missing")
            _TOKENS.clear()
            check(signed.pd_url == "https://pd.na.a.pvp.net", signed.pd_url)
            check(signed.glz_url == "https://glz-na-1.na.a.pvp.net", signed.glz_url)
            for up in (False, True):
                with mock.patch(f"{__name__}.riot_running", return_value=up):
                    check(LocalAuth.available() is up, "a crashed client's lockfile counted")
            lockfile.write_text("Riot Client:1", encoding="utf-8")
            check(not_ready(LocalAuth), "half a lockfile was read as a whole one")
            lockfile.unlink()
            check(not_ready(LocalAuth), "a lockfile that has gone read as a failure")
    with mock.patch("riot_local.session") as opened:
        opened.return_value.get.side_effect = requests.ConnectionError("refused")
        check(not_ready(signed.headers), "a client that is gone read as a failure")
        check(not_ready(lambda: signed.local_get("/x")), "and so did what was asked after")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    # Every hold and lookup is saved, and the real file is the app's.
    for checks in (_check_holds, _check_answers, _check_version, _check_sign_in):
        with tempfile.TemporaryDirectory() as tmp:
            budget = Budget(f"{tmp}/kept.json")
            with mock.patch(f"{__name__}.BUDGET", budget):
                checks(budget)
    print("riot_client self-check OK (holds, answers, tokens renewed, versions, sign-in)")


if __name__ == "__main__":
    _self_check()
