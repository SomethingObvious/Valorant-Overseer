# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Pictures from valorant-api, saved whole or not at all."""

from __future__ import annotations

import os
import time
from email.utils import formatdate
from typing import TYPE_CHECKING
from urllib.parse import urlsplit

import requests
from common.jsonstore import patiently
from common.riot import own_headers
from urllib3.exceptions import ReadTimeoutError

if TYPE_CHECKING:
    from pathlib import Path

# A server that hangs costs each picture its whole time limit, and there can
# be over a hundred, so after one the rest fail at once for this long.
_LEFT_ALONE = 30.0
_no_answer: dict[str, float] = {}


class LeftAloneError(OSError):
    """The server didn't answer a moment ago, so this picture wasn't asked for."""


def is_whole(path: Path) -> bool:
    """Whether a saved picture is there to its end, which a power cut can take from it."""
    try:
        with path.open("rb") as fh:
            fh.seek(max(0, path.stat().st_size - 12))
            return b"IEND" in fh.read()
    except PermissionError:
        # In use, which a missing one never is.
        return True
    except OSError:
        return False


def save_png(url: str, path: Path, timeout: float = 15, since: float | None = None) -> bool:
    """Download a PNG to `path` through a `.part` file, so nobody reads half of one.

    Given `since`, it's only fetched if the server changed it after then, and
    False means it hadn't.
    """
    headers = {"If-Modified-Since": formatdate(since, usegmt=True)} if since else {}
    host = urlsplit(url).netloc
    if time.monotonic() < _no_answer.get(host, 0.0):
        msg = f"{host} didn't answer a moment ago"
        raise LeftAloneError(msg)
    try:
        answer = requests.get(url, timeout=timeout, headers=headers, auth=own_headers)
    except (requests.ConnectionError, requests.Timeout) as e:
        # A body that stalls comes as a ConnectionError around the timeout. A
        # connection that was only reset says nothing about the next one.
        stalled = e.args and isinstance(e.args[0], ReadTimeoutError)
        if stalled or isinstance(e, requests.Timeout):
            _no_answer[host] = time.monotonic() + _LEFT_ALONE
        raise
    if answer.status_code == requests.codes.not_modified:
        return False
    answer.raise_for_status()
    if not answer.content.startswith(b"\x89PNG"):
        msg = f"{url} is not a PNG"
        raise ValueError(msg)
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_suffix(".part")
    with part.open("wb") as fh:
        fh.write(answer.content)
        # NTFS keeps the rename through a power cut but not the data, and a
        # picture that exists is never fetched again.
        fh.flush()
        os.fsync(fh.fileno())
    patiently(lambda: part.replace(path))
    return True
