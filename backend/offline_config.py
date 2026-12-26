# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The Riot Client's config, passed on from Riot with its chat led through this PC."""

from __future__ import annotations

import base64
import functools
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import TYPE_CHECKING, Any

import requests
from offline_cert import CHAT_DOMAIN, led_away, name_fault
from offline_log import note
from offline_programs import client_on
from offline_web import fetch

if TYPE_CHECKING:
    from offline_programs import Client
    from offline_relay import Relay

_RIOT_CONFIG = "https://clientconfig.rpg.riotgames.com"
_CHAT_AFFINITY = "https://riot-geo.pas.si.riotgames.com/pas/v1/service/chat"
_PASSED_ON = ("Authorization", "X-Riot-Entitlements-JWT", "User-Agent")


def _claims(token: str) -> dict[str, Any]:
    payload = token.split(".")[1]
    claims = json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))
    return claims if isinstance(claims, dict) else {}


def _account_of(auth: str) -> str:
    try:
        return str(_claims(auth)["sub"])
    except (IndexError, KeyError, ValueError):
        return ""


def _own_chat_host(affinities: dict[str, Any], auth: str) -> str | None:
    # The answer is a bare JWT whose payload names the account's affinity.
    # It is a signed token for this account, so it is never logged.
    for _ in range(2):
        try:
            got = fetch(_CHAT_AFFINITY, headers={"Authorization": auth})
            affinity = _claims(got.text)["affinity"]
            host = affinities.get(affinity)
        except (OSError, IndexError, KeyError, ValueError, TypeError) as e:
            note(f"config: this account's chat host wasn't found ({e!r})")
            if isinstance(e, requests.Timeout):
                # The Riot Client is waiting for its config meanwhile.
                break
            continue
        note(f"config: this account's chat is {affinity} on {host}")
        if isinstance(host, str):
            return host
    return None


class Config:
    """What the client is told about chat, and where its chat really goes."""

    def __init__(self, client: Client, relay: Relay) -> None:
        """Lead `client` to `relay`, once `open` has run."""
        self.client = client
        self.relay = relay
        self.port: int | None = None
        # Whose own chat host the relay has. Once an account's is looked up,
        # only another's replaces it.
        self.host_for: str | None = None
        # Why the chat domain doesn't lead to this PC, as of the last look.
        self.fault: str | None = None

    def open(self) -> None:
        """Serve the config on a thread of its own."""
        server = ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(_Questions, self))
        self.port = server.server_address[1]
        threading.Thread(target=server.serve_forever, name="offline-config", daemon=True).start()

    def look_up_name(self) -> str:
        """Look up the chat domain, and return the address the client is given for chat."""
        away = led_away()
        fault = name_fault(away)
        if fault and fault != self.fault:
            note(f"config: {CHAT_DOMAIN} leads to {away or 'nowhere'}")
        self.fault = fault
        # Handing out the real chat host would show you online, and this name
        # would send your sign-in to another machine. The certificate isn't for
        # 127.0.0.1, so with that the client can't connect at all.
        return "127.0.0.1" if away else CHAT_DOMAIN

    def asked_from(self, port: int) -> None:
        """Take the Riot Client that asks from `port` as the one served here."""
        # A client that updates restarts itself, and the new one asks for its
        # config here only when it was started with the same switches. The old
        # one can still be closing then.
        if self.relay.signed_in() and self.client.is_open():
            return
        pid = client_on(port)
        if pid and pid != self.client.pid:
            note(f"config: the Riot Client is {pid} now")
            self.client.pid, self.client.told_host = pid, False

    def lost(self) -> None:
        """Note that the client didn't get a config it asked for."""
        # A client that knows its chat host signs in through here all the same.
        if not self.client.told_host and not self.relay.signed_in():
            self.client.stranded = (
                "The Riot Client couldn't get its settings from Riot, so it may have signed "
                "in to chat without Appear Offline, and your friends may see you online."
            )

    def redirect(self, config: Any, auth: str | None) -> Any:
        """Return `config` with chat led through here, and learn where Riot had it."""
        if not isinstance(config, dict):
            return config
        host = config.get("chat.host")
        affinities = config.get("chat.affinities")
        if host is None and affinities is None:
            return config
        to = self.look_up_name()
        self.client.told_host = True
        self.client.stranded = (
            f"The Riot Client looked for chat while {CHAT_DOMAIN} led somewhere else, and it "
            "can't sign in to chat until it restarts."
            if to != CHAT_DOMAIN
            else None
        )
        if isinstance(host, str):
            if self.host_for is None:
                self.relay.riot_host = host
            config["chat.host"] = to
            note(f"config: chat goes to {to} in place of {host}")
        if isinstance(config.get("chat.port"), int):
            self.relay.riot_port, config["chat.port"] = config["chat.port"], self.relay.port
        if isinstance(affinities, dict):
            if config.get("chat.affinity.enabled") and auth:
                self._learn_own_host(affinities, auth, host)
            config["chat.affinities"] = dict.fromkeys(affinities, to)
        return config

    def _learn_own_host(self, affinities: dict[str, Any], auth: str, usual: Any) -> None:
        account = _account_of(auth)
        # Asked again when chat isn't up, in case Riot moved the account.
        known = account and account == self.host_for and self.relay.signed_in()
        own = None if known else _own_chat_host(affinities, auth)
        if own:
            self.relay.riot_host, self.host_for = own, account
        elif account != self.host_for and isinstance(usual, str):
            self.relay.riot_host, self.host_for = usual, None


class _Questions(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def __init__(self, config: Config, *args: Any) -> None:
        self.config = config
        super().__init__(*args)

    def log_message(self, *_args: Any) -> None:
        """Quiet, as engine.log says what matters."""

    def do_GET(self) -> None:
        # Pasted onto Riot's host, a target like @other.host/ would send the
        # account's tokens to another server.
        if not self.path.startswith("/"):
            self.send_error(400)
            return
        passed = {name: self.headers[name] for name in _PASSED_ON if name in self.headers}
        note(f"config: {self.path[:80]} asked for")
        self.config.asked_from(self.client_address[1])
        try:
            riot = fetch(_RIOT_CONFIG + self.path, headers=passed, wait=20)
        except OSError as e:
            note(f"config: Riot didn't answer for {self.path[:80]} ({e!r})")
            self.config.lost()
            self.send_error(502)
            return
        if riot.status_code == 429 or riot.status_code >= 500:
            note(f"config: Riot answered {riot.status_code} for {self.path[:80]}")
            self.config.lost()
        kind = riot.headers.get("Content-Type", "application/json")
        body = riot.content
        if "json" in kind.lower():
            try:
                redirected = self.config.redirect(riot.json(), passed.get("Authorization"))
                body = json.dumps(redirected).encode("utf-8")
            except (ValueError, TypeError) as e:
                note(f"config: {self.path[:80]} went through as it was ({e!r})")
        self.send_response(riot.status_code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def _made() -> tuple[Config, Any]:
    # A config of its own, and a signed-in link to put on its relay.
    from unittest import mock

    from offline_programs import Client
    from offline_relay import Relay

    client = Client()
    return Config(client, Relay(client)), mock.Mock(listed=True)


def _named(*found: str) -> Any:
    from unittest import mock

    rows = [(2, 1, 6, "", (at, 0)) for at in found]
    return mock.patch("socket.getaddrinfo", return_value=rows)


def _sample() -> dict[str, Any]:
    return {
        "chat.host": "na.example",
        "chat.affinity.enabled": True,
        "chat.affinities": {"na": "na.example", "eu": "eu.example"},
    }


def _check_client() -> None:
    from unittest import mock

    from common.check import check

    config, _link = _made()
    client = config.client
    images: dict[int, str] = {72: "C:/Riot Games/RiotClientServices.exe"}
    heard = "  TCP    127.0.0.1:5011   127.0.0.1:80   ESTABLISHED   73\r\n"
    with (
        mock.patch("offline_programs.image_of", side_effect=lambda pid: images.get(pid, "")),
        mock.patch("subprocess.run") as netstat,
    ):
        netstat.return_value.stdout = heard.encode()
        config.asked_from(5011)
        check(not client.is_open(), "another program's question counted as the client's")
        images[73] = images[72]
        config.asked_from(501)
        check(not client.is_open(), "another port's owner was taken")
        # The one before it is still closing.
        client.pid, client.told_host = 72, True
        config.asked_from(5011)
        check(client.pid == 73 and client.is_open(), "a client that restarted itself was lost")
        check(not client.told_host, "a new client passed for one that knows its chat host")


def _check_redirect() -> None:
    from unittest import mock

    from common.check import check

    config, link = _made()
    relay = config.relay
    relay.links.append(link)

    def signed(who: str) -> str:
        claims = base64.urlsafe_b64encode(json.dumps({"sub": who}).encode()).decode()
        return f"Bearer a.{claims.rstrip('=')}.b"

    with _named("127.0.0.1"), mock.patch(f"{__name__}._own_chat_host") as asked:
        for who, answers, own in (
            ("one", ["ap.example"], "ap.example"),
            # Known already, so nothing is asked while the client waits.
            ("one", [], "ap.example"),
            ("two", ["eu.example"], "eu.example"),
            ("three", [None], "na.example"),
        ):
            asked.side_effect = answers
            changed = config.redirect(_sample(), signed(who))
            check(relay.riot_host == own, (who, relay.riot_host))
            check(set(changed["chat.affinities"].values()) == {CHAT_DOMAIN}, changed)
            check(changed["chat.host"] == CHAT_DOMAIN and config.fault is None, changed)
        check(config.client.told_host, "a client that has its chat host counts as without one")
        # Chat is down, and Riot can have moved the account.
        relay.links.clear()
        for answer, own in (("ap2.example", "ap2.example"), (None, "ap2.example")):
            config.host_for = "one"
            asked.side_effect = [answer]
            config.redirect(_sample(), signed("one"))
            check(relay.riot_host == own, f"chat goes to {relay.riot_host}, not {own}")
    with _named("203.0.113.9"), mock.patch(f"{__name__}._own_chat_host", return_value=None):
        changed = config.redirect(_sample(), None)
        hosts = {changed["chat.host"], *changed["chat.affinities"].values()}
        check(hosts == {"127.0.0.1"} and config.fault, "a sign-in was sent to another machine")
        check(config.redirect({"a": 1}, None) == {"a": 1})
    with _named("127.0.0.1"):
        # The name is right again, and the client still has the other address.
        config.look_up_name()
        check(config.client.stranded and not config.fault, "a client was led to nobody unsaid")
        config.redirect(_sample(), None)
        check(config.client.stranded is None, config.client.stranded)


def _check_affinity() -> None:
    from unittest import mock

    from common.check import check

    for why, times in (
        (OSError("no roots"), 2),
        (requests.ConnectionError("down"), 2),
        (requests.ReadTimeout("slow"), 1),
    ):
        with mock.patch(f"{__name__}.fetch", side_effect=why) as asked:
            check(_own_chat_host({}, "") is None)
            check(asked.call_count == times, f"{why!r} asked again")


def _check_answers() -> None:
    from unittest import mock

    from common.check import check

    config, link = _made()
    client = config.client
    client.told_host = True
    asking = mock.Mock(path="/api", headers={}, client_address=("127.0.0.1", 501), config=config)
    with mock.patch(f"{__name__}.fetch") as web, mock.patch.object(config, "asked_from"):
        web.side_effect = requests.ConnectionError("no such host")
        _Questions.do_GET(asking)
        check(client.stranded is None, "another setting that failed hid the chat config")
        client.told_host = False
        _Questions.do_GET(asking)
        check(asking.send_error.call_args.args == (502,))
        check("see you online" in (client.stranded or ""), "a lost config went unsaid")
        web.side_effect = None
        answer = web.return_value
        answer.headers, answer.content = {"Content-Type": "text/plain"}, b"later"
        for code, lost in ((404, False), (429, True), (503, True)):
            client.stranded, answer.status_code = None, code
            _Questions.do_GET(asking)
            check(bool(client.stranded) is lost, f"lost is {not lost} after a {code}")
            check(asking.send_response.call_args.args == (code,), "it wasn't passed on")
        client.stranded = None
        config.relay.links.append(link)
        _Questions.do_GET(asking)
        check(client.stranded is None, "a client that is signed in was given up on")
        web.reset_mock()
        asking.path = "@other.example/"
        _Questions.do_GET(asking)
        check(asking.send_error.call_args.args == (400,) and not web.called, "tokens went astray")


def _check_served() -> None:
    from unittest import mock

    from common.check import check

    config, _link = _made()
    config.relay.port = 7
    config.open()
    answer = mock.Mock(status_code=200, headers={"Content-Type": "application/json"})
    answer.json.return_value = {**_sample(), "chat.port": 5223}
    with (
        mock.patch(f"{__name__}.led_away", return_value=[]),
        mock.patch(f"{__name__}.fetch", return_value=answer),
        mock.patch.object(config, "asked_from"),
        requests.Session() as asks,
    ):
        asks.trust_env = False
        with mock.patch(f"{__name__}._own_chat_host", return_value=None):
            got = asks.get(f"http://127.0.0.1:{config.port}/api", timeout=5).json()
    check((got["chat.host"], got["chat.port"]) == (CHAT_DOMAIN, 7), got)


def _self_check() -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch("offline_log._LOG", Path(tmp) / "engine.log"),
    ):
        _check_client()
        _check_redirect()
        _check_affinity()
        _check_answers()
        _check_served()
    print("offline_config self-check OK")


if __name__ == "__main__":
    _self_check()
