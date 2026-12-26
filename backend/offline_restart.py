# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Restarting the Riot Client and VALORANT, so that their chat goes through the proxy."""

from __future__ import annotations

import time
from typing import TYPE_CHECKING, Any

from common.system import refuses_to_end
from offline_log import note
from offline_programs import client_path, close_riot, open_client, riot_pids
from offline_relay import LOOKS, saved_look

if TYPE_CHECKING:
    from offline_proxy import Proxy

_NEEDS_ADMIN = 740
_NOT_ADMIN = (
    'If "Run this program as an administrator" is ticked for RiotClientServices.exe or '
    "VALORANT.exe, under Properties and then Compatibility, untick it."
)


def _refused(message: str) -> dict[str, Any]:
    return {"ok": False, "message": message}


def restart_riot(proxy: Proxy, look: str | None) -> dict[str, Any]:
    """Close Riot's programs and open the client through `proxy`, showing friends `look`."""
    note(f"launch: asked for, as {look!r}", loud=True)
    path = client_path()
    if not path:
        return _refused("Couldn't find the Riot Client. Is VALORANT installed?")
    proxy.config.look_up_name()
    if proxy.config.fault:
        # The reason goes with the status, for as long as it holds.
        return _refused("Nothing was closed, and Appear Offline is still off.")
    if any(refuses_to_end(pid) for pid in riot_pids()):
        return _refused(
            "Windows won't let Overseer close the Riot Client or VALORANT, which "
            f"happens when one of them runs as administrator. {_NOT_ADMIN} Quit both yourself, "
            "and then turn this on again."
        )
    look = (look or "").strip().lower()
    if look not in LOOKS or look == "online":
        look = saved_look()
    # This catches everything because the answer goes back to the window, and
    # a missing certificate, a port that won't open and a bad PEM all fail
    # differently.
    try:
        proxy.start()
    except Exception as e:
        note(f"launch: the proxy didn't start ({e!r})")
        return _refused(str(e))
    if look != proxy.relay.look:
        proxy.relay.set_look(look)
    note(f"launch: closing Riot, then starting {path}", loud=True)
    if not close_riot():
        note("launch: Riot's programs wouldn't close")
        return _refused(
            "Overseer couldn't close the Riot Client and VALORANT, so friends may "
            "still see you online. Quit both yourself, and then turn this on again."
        )
    # Riot's processes take a moment to let go of their files.
    time.sleep(3.0)
    return _open(proxy, path)


def _open(proxy: Proxy, path: str) -> dict[str, Any]:
    client = proxy.client
    client.stranded, client.told_host = None, False
    try:
        client.pid = open_client(path, proxy.config.port)
    except (OSError, ValueError) as e:
        note(f"launch: {path} didn't start ({e!r})")
        if getattr(e, "winerror", None) == _NEEDS_ADMIN:
            return _refused(
                "Windows only starts the Riot Client as administrator, and Overseer "
                f"can't do that. {_NOT_ADMIN} Then turn this on again."
            )
        return _refused(f"Couldn't start the Riot Client: {e}")
    return {
        "ok": True,
        "message": "The Riot Client is opening with Appear Offline. Sign in as usual, and press "
        f"Play if VALORANT doesn't start. Your friends will see you as {proxy.relay.look}.",
    }


def _check_refusals() -> None:
    from unittest import mock

    from common.check import check
    from offline_proxy import Proxy

    proxy = Proxy()
    with (
        mock.patch("offline_config.led_away", return_value=["203.0.113.9"]) as away,
        mock.patch(f"{__name__}.refuses_to_end", return_value=False) as refuses,
        mock.patch(f"{__name__}.close_riot") as closed,
    ):
        check(restart_riot(proxy, None)["ok"] is False and not closed.called, "Riot was closed")
        check("DNS" in (proxy.status()["fault"] or ""), "no reason was given")
        away.return_value = []
        refuses.return_value = True
        said = restart_riot(proxy, None)["message"]
        check("administrator" in said and not closed.called)
        check(not proxy.up, "a refused launch left the proxy up")


def _check_restart() -> None:
    from unittest import mock

    from common.check import check
    from offline_proxy import Proxy

    proxy = Proxy()
    proxy.up = True
    proxy.relay.set_look("away")
    proxy.switch(enabled=False)
    with (
        mock.patch("offline_config.led_away", return_value=[]),
        mock.patch(
            "offline_programs.image_of", return_value="C:/Riot Games/RiotClientServices.exe"
        ),
        mock.patch(f"{__name__}.refuses_to_end", return_value=False),
        mock.patch(f"{__name__}.close_riot", return_value=True) as closed,
        mock.patch.object(proxy, "start"),
        mock.patch("time.sleep"),
        mock.patch("subprocess.Popen", side_effect=OSError(0, "elevation", None, 740)) as popen,
    ):
        check("untick" in restart_riot(proxy, None)["message"], "sent round in circles")
        check(proxy.client.pid == 0, "a failed launch")
        closed.return_value = False
        check(restart_riot(proxy, None)["ok"] is False and popen.call_count == 1, "it stayed open")
        closed.return_value = True
        popen.side_effect = None
        popen.return_value.pid = 71
        proxy.client.told_host = True
        check(restart_riot(proxy, None)["ok"] and proxy.running() and proxy.relay.look == "away")
        check(popen.call_args.args[0][0] == "Riot.exe", popen.call_args)
        check(not proxy.client.told_host, "a new client passed for one that knows its chat host")


def _self_check() -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch("offline_log._LOG", Path(tmp) / "engine.log"),
        mock.patch("offline_relay._LOOK_FILE", Path(tmp) / "status"),
        mock.patch(f"{__name__}.client_path", return_value="Riot.exe"),
        mock.patch(f"{__name__}.riot_pids", return_value=[7]),
    ):
        _check_refusals()
        _check_restart()
    print("offline_restart self-check OK")


if __name__ == "__main__":
    _self_check()
