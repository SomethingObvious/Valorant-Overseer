# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Appear Offline's proxy as a whole: its start, and whether it hides you or why it doesn't."""

from __future__ import annotations

import threading
from typing import Any

from offline_cert import ServedCert, ensure_cert, saved_cert_fits
from offline_config import Config
from offline_log import clear_log, note
from offline_programs import Client
from offline_relay import Relay


class Proxy:
    """The config server, the chat relay, and the certificate that go together."""

    def __init__(self) -> None:
        """Start closed. `start` opens the ports."""
        self.starting = threading.Lock()
        self.up = False
        self.client = Client()
        self.relay = Relay(self.client)
        self.config = Config(self.client, self.relay)
        self.cert = ServedCert()

    def start(self) -> None:
        """Open the ports, or serve the newest certificate when they are open."""
        with self.starting:
            cert = ensure_cert()
            if self.up:
                self.cert.load()
                return
            clear_log()
            self.relay.open(self.cert.serve(cert))
            self.config.open()
            self.up = True
            ports = f"config on {self.config.port}, chat on {self.relay.port}"
            note(f"proxy up, {ports}", loud=True)

    def running(self) -> bool:
        """Return whether chat goes through here, or will when the client signs in."""
        if not self.up:
            return False
        waiting = not self.client.stranded and self.client.is_open()
        return bool(self.relay.signed_in()) or waiting

    def trouble(self) -> str | None:
        """Return why chat can't sign in through here, or None."""
        if self.relay.signed_in():
            return None
        if self.config.fault:
            return self.config.fault
        # Read once, as a sign-in on another thread clears it.
        stranded = self.client.stranded
        if stranded and self.client.is_open():
            return f"{stranded} Close VALORANT, and then turn Appear Offline on to restart it."
        if self.up and not saved_cert_fits():
            return (
                "Appear Offline's certificate is out of date, and a new one couldn't be "
                "downloaded, so chat can't sign in. Check your internet connection."
            )
        return None

    def status(self) -> dict[str, Any]:
        """Return what the window shows of Appear Offline."""
        return {
            "running": self.running(),
            "status": self.relay.look,
            "enabled": self.relay.look != "online",
            "connected": bool(self.relay.signed_in()),
            "fault": self.trouble(),
        }

    def switch(self, *, enabled: bool) -> dict[str, Any]:
        """Hide you or show you as online, once the proxy is up."""
        if not self.up:
            return {"ok": False, "message": "Appear Offline isn't running."}
        return self.relay.switch(enabled=enabled)

    def upkeep(self) -> None:
        """Forget a client that closed, and look at the name and the certificate again."""
        self.client.forget_closed()
        if not self.relay.signed_in():
            self.config.look_up_name()
        self.cert.renew()


def _check_running() -> None:
    from unittest import mock

    from common.check import check

    images: dict[int, str] = {}
    client_exe = "C:/Riot Games/RiotClientServices.exe"
    proxy = Proxy()
    proxy.up = True
    with (
        mock.patch("offline_programs.image_of", side_effect=lambda pid: images.get(pid, "")),
        mock.patch(f"{__name__}.saved_cert_fits", return_value=True) as fits,
    ):
        check(not proxy.running(), "running with no chat and no launch")
        images[72] = client_exe
        check(not proxy.running(), "a client that talks to Riot directly counted as hidden")
        proxy.client.pid = 72
        check(proxy.running() and proxy.status()["fault"] is None, proxy.status())
        fits.return_value = False
        check("certificate" in (proxy.status()["fault"] or ""), "a lapsed one went unsaid")
        fits.return_value = True
        proxy.client.stranded = "It lost its config."
        check("Close VALORANT" in (proxy.trouble() or ""), proxy.trouble())
        check(not proxy.running(), "a client without its config counted as hidden")

        def signs_in() -> bool:
            proxy.client.stranded = None
            return True

        with mock.patch.object(proxy.client, "is_open", side_effect=signs_in):
            check((proxy.trouble() or "").startswith("It lost"), "a sign-in left None in the text")
        check(proxy.trouble() is None and proxy.running(), proxy.trouble())
        # Gone, and another opened from its own icon, which never asks here.
        images.clear()
        proxy.client.forget_closed()
        images[72] = client_exe
        check(not proxy.running(), "a new client passed for the old one by its pid")

        link = mock.Mock(listed=False, private={"partyId": "made up"})
        proxy.relay.links.append(link)
        check(not proxy.running() and proxy.relay.own_private() is None, "any link counted")
        link.listed = True
        check(proxy.running() and proxy.relay.own_private() == link.private, "yours didn't")
        proxy.config.fault = "The name leads away."
        check(proxy.trouble() is None, "a client that is signed in was told of a fault")
        proxy.relay.links.clear()
        check(proxy.trouble() == proxy.config.fault, proxy.trouble())


def _check_start(cert: Any) -> None:
    from unittest import mock

    from common.check import check

    proxy = Proxy()
    check(proxy.switch(enabled=True)["ok"] is False, "a proxy that is closed was switched")
    with (
        mock.patch(f"{__name__}.ensure_cert", return_value=cert),
        mock.patch.object(proxy.cert, "serve") as served,
        mock.patch.object(proxy.cert, "load") as loaded,
        mock.patch.object(proxy.relay, "open") as opened,
    ):
        proxy.start()
        check(proxy.up and proxy.config.port and opened.call_args.args == (served.return_value,))
        check(not loaded.called)
        proxy.start()
        check(loaded.called and opened.call_count == 1, "a newer one wasn't loaded")


if __name__ == "__main__":
    import tempfile
    from pathlib import Path
    from unittest import mock as _mock

    with (
        tempfile.TemporaryDirectory() as _tmp,
        _mock.patch("offline_log._LOG", Path(_tmp) / "engine.log"),
    ):
        _check_running()
        _check_start(Path(_tmp) / "chat.pem")
    print("offline_proxy self-check OK")
