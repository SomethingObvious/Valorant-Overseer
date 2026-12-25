# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The web sessions the reads of Riot go through, and the certificates they trust."""

from __future__ import annotations

import os
import ssl
import threading
from pathlib import Path
from typing import Any

import requests
import urllib3
from common import console_logger, data_path, patiently
from common.riot import RETRY, drop_bad_roots, own_headers
from requests.adapters import HTTPAdapter
from urllib3.util.ssl_ import create_urllib3_context

# The Riot client serves its local API on 127.0.0.1 with a self-signed
# certificate, so the loopback calls pass verify=False. The *.a.pvp.net calls
# carry the entitlements and access tokens and must verify.
urllib3.disable_warnings(urllib3.exceptions.InsecureRequestWarning)

_SESSIONS = threading.local()
_TLS: dict[bool, ssl.SSLContext] = {}
_TLS_LOCK = threading.Lock()
_SERVER_AUTH = "1.3.6.1.5.5.7.3.1"

_log = console_logger("riot_client")


def _chosen_roots() -> str | None:
    # Another tool can leave either of these naming a file that has gone, and
    # requests then fails every call.
    chosen = (os.environ.get(name) for name in ("REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE"))
    return next((path for path in chosen if path and Path(path).exists()), None)


def _tls(*, verified: bool) -> ssl.SSLContext:
    with _TLS_LOCK:
        if verified not in _TLS:
            context = create_urllib3_context(
                cert_reqs=ssl.CERT_REQUIRED if verified else ssl.CERT_NONE
            )
            if verified:
                roots = Path(_chosen_roots() or requests.certs.where())
                if roots.is_dir():
                    context.load_verify_locations(capath=str(roots))
                else:
                    context.load_verify_locations(cafile=str(roots))
            _TLS[verified] = context
        return _TLS[verified]


class _OneContext(HTTPAdapter):
    def __init__(self, context: ssl.SSLContext, **kwargs: Any) -> None:
        self.context = context
        super().__init__(**kwargs)

    def init_poolmanager(self, *args: Any, **kwargs: Any) -> None:
        super().init_poolmanager(*args, ssl_context=self.context, **kwargs)

    def proxy_manager_for(self, proxy: str, **kwargs: Any) -> Any:
        return super().proxy_manager_for(proxy, ssl_context=self.context, **kwargs)

    def send(self, request: Any, *args: Any, **kwargs: Any) -> Any:
        kwargs["verify"] = self.context.verify_mode == ssl.CERT_REQUIRED
        return super().send(request, *args, **kwargs)

    def cert_verify(self, conn: Any, url: str, verify: Any, cert: Any) -> None:
        del url, cert
        conn.cert_reqs = "CERT_REQUIRED" if verify else "CERT_NONE"
        conn.ca_certs = conn.ca_cert_dir = None


def session() -> requests.Session:
    """Return this thread's session, which checks every server but the client on this PC."""
    kept: requests.Session | None = getattr(_SESSIONS, "session", None)
    if kept is None:
        kept = requests.Session()
        kept.auth = own_headers
        kept.mount("https://", _OneContext(_tls(verified=True), max_retries=RETRY))
        kept.mount("https://127.0.0.1:", _OneContext(_tls(verified=False)))
        _SESSIONS.session = kept
    return kept


def _windows_roots() -> str:
    # The bundled roots and then each of Windows' own that sites may use, as PEM.
    roots = Path(requests.certs.where()).read_text(encoding="utf-8")
    trying = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    for der, kind, trust in ssl.enum_certificates("ROOT"):
        for_sites = trust is True or (not isinstance(trust, bool) and _SERVER_AUTH in trust)
        if kind != "x509_asn" or not for_sites:
            continue
        # One that won't parse would have OpenSSL refuse the whole file.
        try:
            trying.load_verify_locations(cadata=der)
        except (ssl.SSLError, ValueError) as e:
            _log(f"a damaged certificate in Windows' roots was left out ({e!r})")
            continue
        roots += ssl.DER_cert_to_PEM_cert(der)
    return roots


def trust_windows_roots() -> None:
    """Have every web request trust the roots Windows trusts, beside the bundled ones."""
    drop_bad_roots(_log)
    if _chosen_roots():
        return
    path = Path(data_path("roots.pem"))
    tmp = path.with_suffix(".tmp")
    try:
        roots = _windows_roots()
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp.write_text(roots, encoding="utf-8")
        ssl.create_default_context(cafile=str(tmp))
        patiently(lambda: tmp.replace(path))
    except (OSError, ValueError) as e:
        _log(f"Windows' roots couldn't be added ({e!r}), so only the bundled ones are trusted")
        return
    os.environ["REQUESTS_CA_BUNDLE"] = str(path)


def _check_roots() -> None:
    import tempfile
    from unittest import mock

    from common.check import check

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch.dict(os.environ),
        mock.patch(f"{__name__}.data_path", return_value=str(Path(tmp) / "roots.pem")),
    ):
        theirs = Path(tmp) / "theirs.pem"
        bundled = Path(requests.certs.where()).read_text(encoding="utf-8")
        theirs.write_text(bundled, encoding="utf-8")
        os.environ.pop("CURL_CA_BUNDLE", None)
        os.environ["REQUESTS_CA_BUNDLE"] = str(theirs)
        trust_windows_roots()
        check(os.environ["REQUESTS_CA_BUNDLE"] == str(theirs), "a chosen bundle was replaced")
        ours = ssl.PEM_cert_to_DER_cert(bundled[bundled.index("-----BEGIN") :].partition("\n\n")[0])
        rooted = [(b"0\x03not", "x509_asn", True), (ours, "x509_asn", True)]
        for broken in ("", None):
            os.environ["REQUESTS_CA_BUNDLE"] = str(theirs)
            if broken is None:
                theirs.unlink()
            else:
                theirs.write_text(broken, encoding="utf-8")
            with mock.patch("ssl.enum_certificates", return_value=rooted):
                trust_windows_roots()
            made = Path(os.environ.pop("REQUESTS_CA_BUNDLE", ""))
            trusted = made.read_text(encoding="utf-8") if made.name == "roots.pem" else ""
            check(trusted == bundled + ssl.DER_cert_to_PEM_cert(ours), (broken, made))


def _check_sessions() -> None:
    from unittest import mock

    from common.check import check

    request = requests.Request("GET", "https://127.0.0.1:1/", headers={"Authorization": "Basic x"})
    with mock.patch("requests.sessions.get_netrc_auth", return_value=("them", "pw")):
        prepared = session().prepare_request(request)
    check(prepared.headers["Authorization"] == "Basic x", ".netrc replaced the client's sign-in")
    riot = session().get_adapter("https://pd.na.a.pvp.net/")
    local = session().get_adapter("https://127.0.0.1:1234/")
    check(isinstance(riot, _OneContext) and riot.max_retries.connect == 2, riot)
    check(isinstance(local, _OneContext) and not local.max_retries.total, local)
    check(riot.context.verify_mode == ssl.CERT_REQUIRED and riot.context.check_hostname)
    check(not riot.context.verify_flags & ssl.VERIFY_X509_STRICT, "an older root is refused")
    check(riot.poolmanager.connection_pool_kw["ssl_context"] is riot.context)
    check(local.context.verify_mode == ssl.CERT_NONE and local.context is not riot.context)
    others: list[Any] = []
    asked = threading.Thread(
        target=lambda: others.append(session().get_adapter("https://pd.eu.a.pvp.net"))
    )
    asked.start()
    asked.join()
    check(others[0] is not riot and others[0].context is riot.context, "one context per thread")
    check(not riot.max_retries.is_retry("GET", 429, has_retry_after=True), riot.max_retries)


if __name__ == "__main__":
    _check_roots()
    _check_sessions()
    print("riot_web self-check OK")
