# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Riot's art for an agent or a map newer than this build, from valorant-api."""

from __future__ import annotations

import logging
import os
import time
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import overseerlog
import requests
import valapi
from common.check import check
from common.jsonstore import data_path
from common.png import is_whole, save_png

LOG = overseerlog.get_logger("backend")

ART = Path(data_path("art"))
_MEDIA = "media.valorant-api.com"
# How long a saved picture goes before the server is asked for a redrawn one.
_FRESH = 86400.0


def slug(name: object) -> str:
    """Return the key the window files art under: letters and digits, lowercased."""
    return "".join(c for c in str(name or "").lower() if c.isascii() and c.isalnum())


def _keep(url: object, path: Path) -> bool:
    saved = path.stat().st_mtime if is_whole(path) else None
    if saved is not None and 0 <= time.time() - saved < _FRESH:
        return True
    address = urlparse(str(url or ""))
    if address.scheme != "https" or address.netloc != _MEDIA:
        return saved is not None
    try:
        if not save_png(str(url), path, since=saved):
            path.touch()
    except (requests.RequestException, OSError, ValueError) as e:
        LOG.warning("could not fetch %s: %r", url, e)
        return saved is not None
    return True


def fetch(kind: object, name: object) -> dict[str, Any]:
    """Fetch the art for the agent, map or weapon `name`, once, and say whether it is here."""
    key = slug(name)
    if not 0 < len(key) <= 40:
        return {"ok": False}
    if kind == "agent":
        for agent in valapi.get("agents?isPlayableCharacter=true") or []:
            if slug(agent.get("displayName")) == key:
                portrait = _keep(agent.get("displayIcon"), ART / "agents" / f"{key}.png")
                _keep(agent.get("killfeedPortrait"), ART / "killfeed" / f"{key}.png")
                return {"ok": portrait}
    elif kind == "map":
        for plan in valapi.get("maps") or []:
            if slug(plan.get("displayName")) == key:
                return {"ok": _keep(plan.get("listViewIcon"), ART / "maps" / f"{key}.png")}
    elif kind == "weapon":
        for gun in valapi.weapons():
            if slug(gun["name"]) == key:
                return {"ok": _keep(gun["icon"], ART / "weapons" / f"{key}.png")}
    return {"ok": False}


def refresh() -> None:
    """Ask for a redrawn copy of each saved picture, since the window only asks for missing ones."""
    for kind, folder in (("agent", "agents"), ("map", "maps"), ("weapon", "weapons")):
        for path in (ART / folder).glob("*.png"):
            fetch(kind, path.stem)


def _saves(url: str, path: Path) -> bool:
    try:
        return save_png(url, path)
    except OSError:
        return False


def _check_saved(out: Path) -> None:
    from unittest import mock

    from urllib3.exceptions import ReadTimeoutError

    url = "http://localhost/a.png"
    synced: list[bool] = []
    answer = mock.Mock(status_code=200, content=b"\x89PNG")
    reset = requests.ConnectionError("reset")
    stalled = requests.ConnectionError(ReadTimeoutError(mock.Mock(), url, "stalled"))
    for fault, asked in ((reset, 2), (requests.Timeout(), 1), (stalled, 1)):
        with (
            mock.patch.object(requests, "get", side_effect=fault) as got,
            mock.patch("common.png._no_answer", {}),
        ):
            check(not _saves(url, out) and not _saves(url, out))
            check(got.call_count == asked, (fault, got.call_count))
    with (
        mock.patch.object(requests, "get", return_value=answer),
        mock.patch("common.png.os.fsync", side_effect=lambda _: synced.append(out.exists())),
    ):
        check(_saves(url, out) and synced == [False], "a picture wasn't synced before its rename")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    check(slug("KAY/O") == "kayo" and slug(None) == "")
    media = "https://media.valorant-api.com/agents/x/"
    agents = [
        {
            "displayName": "New/Comer",
            "displayIcon": media + "a.png",
            "killfeedPortrait": media + "k.png",
        },
        {"displayName": "Elsewhere", "displayIcon": media.replace(_MEDIA, "elsewhere.example")},
    ]
    maps = [{"displayName": "Newmap", "listViewIcon": "https://media.valorant-api.com/maps/m.png"}]
    fetched: list[str] = []
    down: list[bool] = []

    def fake_save(url: str, path: Path, since: float | None = None) -> bool:
        if down:
            raise requests.ConnectionError(url)
        fetched.append(url)
        if since:
            return False
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"png IEND")
        return True

    def listed(path: str) -> Any:
        return maps if path == "maps" else agents

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch(f"{__name__}.ART", Path(tmp)),
        mock.patch(f"{__name__}.save_png", side_effect=fake_save),
        mock.patch.object(valapi, "get", side_effect=listed),
        mock.patch.object(
            valapi,
            "weapons",
            return_value=[{"name": "New Gun", "icon": f"https://{_MEDIA}/weapons/g.png"}],
        ),
    ):
        check(fetch("agent", "newcomer") == {"ok": True})
        check(fetch("agent", "newcomer") == {"ok": True} and len(fetched) == 2, "fetched once")
        old = time.time() - 2 * _FRESH
        portrait = Path(tmp) / "agents" / "newcomer.png"
        os.utime(portrait, (old, old))
        down.append(True)
        check(fetch("agent", "newcomer") == {"ok": True}, "the saved picture stands in")
        down.clear()
        check(fetch("agent", "newcomer") == {"ok": True} and len(fetched) == 3, "asked again")
        check(portrait.stat().st_mtime > old + 1, "and then left for a day")
        os.utime(portrait, (old, old))
        refresh()
        check(len(fetched) == 4, "nothing asked for a redrawn picture")
        portrait.write_bytes(bytes(40))
        check(fetch("agent", "newcomer") == {"ok": True} and is_whole(portrait), "zeros stayed")
        check(fetch("agent", "elsewhere") == {"ok": False}, "only valorant-api's media host")
        check(fetch("map", "Newmap") == {"ok": True})
        check(fetch("weapon", "newgun") == {"ok": True})
        check(fetch("agent", "x" * 41) == {"ok": False})
        check(fetch("skin", "newcomer") == {"ok": False})
    with tempfile.TemporaryDirectory() as tmp:
        _check_saved(Path(tmp) / "a.png")
    print("art self-check OK (fetched once, one host, odd asks)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
