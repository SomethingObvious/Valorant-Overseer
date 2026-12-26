# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The web requests Appear Offline makes, with certificates that outlast the backend's."""

from __future__ import annotations

import functools
import os
from typing import Any

import requests
from common.riot import RETRY, no_roots, own_headers
from offline_log import note
from requests.adapters import HTTPAdapter


@functools.cache
def _http() -> requests.Session:
    session = requests.Session()
    session.auth = own_headers
    session.mount("https://", HTTPAdapter(max_retries=RETRY))
    return session


def _roots() -> str | bool:
    # The helper can outlive the file the backend named for it, or ask while
    # that is being written, so each request looks at it again.
    chosen = os.environ.get("REQUESTS_CA_BUNDLE") or os.environ.get("CURL_CA_BUNDLE")
    why = no_roots(chosen) if chosen else None
    if why:
        note(f"{chosen} has no roots to read ({why}), so the bundled ones are used")
    return requests.certs.where() if why else True


def fetch(url: str, *, wait: float = 15, headers: dict[str, Any] | None = None) -> Any:
    """Return the answer to a GET, which can take `wait` seconds once it is connected."""
    return _http().get(url, headers=headers, timeout=(5, wait), verify=_roots())


def _check_roots() -> None:
    import tempfile
    from pathlib import Path
    from unittest import mock

    from common.check import check

    bundled = requests.certs.where()
    with tempfile.TemporaryDirectory() as tmp:
        named = Path(tmp) / "named.pem"
        with (
            mock.patch.dict(os.environ, {"REQUESTS_CA_BUNDLE": str(named)}),
            mock.patch(f"{__name__}.note"),
        ):
            check(_roots() == bundled, "a roots file that went stops every call")
            named.write_bytes(Path(bundled).read_bytes())
            check(_roots() is True, "a roots file that's back wasn't used")
            named.unlink()
            named.mkdir()
            (named / "plain.pem").write_bytes(Path(bundled).read_bytes())
            check(_roots() == bundled, "a folder OpenSSL finds nothing in was used")
            (named / "plain.pem").rename(named / "0123abcd.0")
            check(_roots() is True, "a folder made for OpenSSL was passed over")
            for name in ("REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE"):
                os.environ.pop(name, None)
            with mock.patch(f"{__name__}.no_roots", return_value="no file") as looked:
                check(_roots() is True and not looked.called, "a file nobody named was looked for")


def _check_retries() -> None:
    import socket

    from common.check import check

    kept_open = _http().get_adapter("https://clientconfig.rpg.riotgames.com")
    check(kept_open.max_retries.connect == 2, "one lost lookup ends it")
    with socket.create_server(("127.0.0.1", 0)) as silent, requests.Session() as asks_once:
        asks_once.trust_env = False
        asks_once.mount("http://", kept_open)
        try:
            asks_once.get(f"http://127.0.0.1:{silent.getsockname()[1]}", timeout=0.2)
        except requests.RequestException as e:
            slow = e
        check(isinstance(slow, requests.Timeout), f"a slow answer is a {type(slow).__name__}")


if __name__ == "__main__":
    _check_roots()
    _check_retries()
    print("offline_web self-check OK")
