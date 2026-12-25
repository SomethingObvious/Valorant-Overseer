# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What more than one module needs to talk to Riot and read its answers."""

from __future__ import annotations

import base64
import json
import os
import re
import ssl
from pathlib import Path
from typing import TYPE_CHECKING, Any

from urllib3.util import ssl_
from urllib3.util.retry import Retry

if TYPE_CHECKING:
    from collections.abc import Callable

# Windows drops a DNS answer for Riot's hosts now and then even on a steady
# line, so a resolve or connect that fails is tried twice more, about a second
# apart. A slow answer is not retried, because that would double an 8 second
# wait. It comes as a Timeout with read=False, and as a ConnectionError with
# read=0. A 429 has to come back as a response, since urllib3 otherwise raises
# on its Retry-After, and Budget.hold and Budget.lockout never see it.
RETRY = Retry(
    total=2,
    connect=2,
    read=False,
    status=0,
    other=0,
    backoff_factor=0.5,
    respect_retry_after_header=False,
)

# Python 3.13 also asks that a root be written the way RFC 5280 says, which
# older roots that antivirus and company proxies sign with aren't. They pass in
# every browser. The signatures, dates, and names are still checked.
vars(ssl_)["VERIFY_X509_STRICT"] = ssl.VerifyFlags(0)

_PARTS = ("matchPresenceData", "partyPresenceData", "playerPresenceData")
_NUMBERS = ("partySize", "accountLevel")
_WORDS = ("partyId", "sessionLoopState", "queueId")


def _sound(part: Any) -> bool:
    return (
        isinstance(part, dict)
        and all(isinstance(part.get(k, 0), int) for k in _NUMBERS)
        and all(isinstance(part.get(k, ""), str | None) for k in _WORDS)
    )


def decode_private(private: Any) -> dict[str, Any] | None:
    """Return a chat presence's private part, or None when it isn't one Riot would send.

    A friend's client decides what is in theirs, so its shape is checked here
    for everybody who reads it.
    """
    try:
        got = json.loads(base64.b64decode(str(private or "")))
    except (ValueError, RecursionError):
        return None
    sound = _sound(got) and all(_sound(got[k]) for k in _PARTS if k in got)
    return got if sound else None


def encode_private(private: dict[str, Any]) -> str:
    """Return a presence's private part the way Riot's chat carries it."""
    return base64.b64encode(json.dumps(private).encode()).decode()


def no_roots(chosen: str) -> str | None:
    """Say why the certificates at `chosen`, a file or a folder, can't be used."""
    try:
        if not Path(chosen).is_dir():
            ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT).load_verify_locations(cafile=chosen)
        # OpenSSL takes any folder, and then finds only the files named by
        # their hash.
        elif not any(re.fullmatch(r"[0-9a-f]{8}\.\d+", f.name) for f in Path(chosen).iterdir()):
            return "no file in it is named the way OpenSSL looks for"
    except (OSError, ValueError) as e:
        return repr(e)
    return None


def drop_bad_roots(say: Callable[[str], object]) -> None:
    """Forget a certificate bundle the environment names that is gone or can't be read."""
    # requests takes its roots from these and raises on every call when the
    # file isn't one it can load.
    for name in ("REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE"):
        chosen = os.environ.get(name)
        why = no_roots(chosen) if chosen else None
        if why:
            say(f"{name} names {chosen}, which has no roots to read ({why}), so it is passed over")
            del os.environ[name]


def own_headers(request: Any) -> Any:
    """Return `request` unchanged, as an `auth` that keeps .netrc from replacing its token."""
    return request
