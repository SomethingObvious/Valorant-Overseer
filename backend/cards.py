# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Player card art, fetched once per card into a folder on this machine."""

from __future__ import annotations

import logging
import re
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import overseerlog
import requests
from common.check import check
from common.png import LeftAloneError, is_whole, save_png

LOG = overseerlog.get_logger("cards")

FOLDER = Path(__file__).resolve().parent / "data" / "cards"
_CARD_ID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
_IN_URL = re.compile(r"/playercards/([0-9a-fA-F-]{36})/")
_POOL = ThreadPoolExecutor(max_workers=2, thread_name_prefix="cards")
# When each card was last asked for. A download that fails waits this long.
_ASKED: dict[str, float] = {}
_ASK_AGAIN = 300.0
_LOCK = threading.Lock()


def art(card_id: str | None) -> str | None:
    """Return the card's banner on disk, or None while it is still being fetched."""
    # The id comes from Riot and ends up in a file name, so anything that is
    # not exactly a uuid is refused rather than cleaned up.
    card = (card_id or "").lower()
    if not _CARD_ID.fullmatch(card):
        return None
    path = FOLDER / f"{card}.png"
    if is_whole(path):
        return str(path)
    with _LOCK:
        now = time.monotonic()
        if now - _ASKED.get(card, -_ASK_AGAIN) < _ASK_AGAIN:
            return None
        _ASKED[card] = now
    _POOL.submit(_fetch, card, path)
    return None


def _fetch(card: str, path: Path) -> None:
    url = f"https://media.valorant-api.com/playercards/{card}/wideart.png"
    try:
        save_png(url, path, timeout=10)
    except LeftAloneError:
        with _LOCK:
            _ASKED.pop(card, None)
    except (requests.RequestException, ValueError):
        LOG.warning("could not fetch player card %s", card, exc_info=True)
    except OSError:
        # Windows refuses the replace while another process has the file open,
        # which rarely lasts. The next board asks again.
        LOG.warning("could not save player card %s", card, exc_info=True)
        with _LOCK:
            _ASKED.pop(card, None)


def attach(board: dict[str, Any]) -> dict[str, Any]:
    """Add `cardArt` to every player whose card is on disk."""
    for p in board.get("players") or []:
        if not isinstance(p, dict):
            continue
        found = _IN_URL.search(str(p.get("playerCard") or ""))
        local = art(found.group(1)) if found else None
        if local:
            p["cardArt"] = local
    return board


def _self_check() -> None:
    for bad in ("", None, "../../etc", "d93ad22d-4db7-b6bc-5e9c-e5959bb9dd7", "x" * 36):
        check(art(bad) is None, bad)
    with _LOCK:
        check(not _ASKED, _ASKED)
    board = {"players": [{"playerCard": "not a card"}, "not a player"]}
    check("cardArt" not in attach(board)["players"][0])

    from unittest import mock

    card = "d93ad22d-4db7-b6bc-5e9c-e5959bb9dd7a"
    with (
        mock.patch.object(requests, "get", return_value=mock.Mock(content=b"\x89PNG")),
        mock.patch.object(Path, "mkdir", side_effect=PermissionError("read-only")),
    ):
        with _LOCK:
            _ASKED[card] = 0.0
        _fetch(card, FOLDER / f"{card}.png")
    with _LOCK:
        check(card not in _ASKED, _ASKED)
    with mock.patch(f"{__name__}.save_png", side_effect=LeftAloneError("a moment ago")):
        _ASKED[card] = 0.0
        _fetch(card, FOLDER / f"{card}.png")
    check(card not in _ASKED, "a card that was never asked for waits five minutes")
    with (
        mock.patch.object(_POOL, "submit") as asked,
        mock.patch(f"{__name__}.is_whole", return_value=False),
        mock.patch.object(time, "monotonic", side_effect=[1000.0, 1299.0, 1300.0]),
    ):
        for times in (1, 1, 2):
            check(art(card) is None and asked.call_count == times, (times, asked.call_count))
    _ASKED.clear()
    print("cards self-check OK (ids checked before they touch a path, failed saves retried)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
