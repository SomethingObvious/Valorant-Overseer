# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The name the chat proxy answers to, and the certificate that proves it."""

from __future__ import annotations

import contextlib
import ipaddress
import math
import os
import socket
import ssl
import time
import uuid
from datetime import UTC, datetime
from pathlib import Path
from typing import TYPE_CHECKING, Any

from common import file_time, patiently
from offline_log import HOME, note
from offline_web import fetch

if TYPE_CHECKING:
    from cryptography import x509

# A public name that resolves to 127.0.0.1, with a certificate anyone can
# download. The Riot Client checks the chat host's certificate against its
# name, so the proxy needs a real one.
CHAT_DOMAIN = "deceive-localhost.molenzwiebel.xyz"
CERT_URL = os.getenv("OVERSEER_OFFLINE_CERT_URL", "https://mln.cx/deceive/localhost.pfx")

_CERT = HOME / "chat.pem"
# A download a week keeps up with a certificate replaced every two months.
_CERT_FRESH = 7 * 86400
# Once it is a week old, how often a download that failed is tried again.
_CERT_LOOK = 600


def led_away() -> list[str] | None:
    """Return the addresses of the chat domain that aren't this PC, or None when it has none."""
    # Everybody has the certificate for this name, so it only protects the
    # sign-in while the name leads back to this PC.
    try:
        found = {str(at[4][0]) for at in socket.getaddrinfo(CHAT_DOMAIN, None)}
    except (OSError, UnicodeError):
        return None
    away = [at for at in found if not ipaddress.ip_address(at.partition("%")[0]).is_loopback]
    return sorted(away) if found else None


def name_fault(away: list[str] | None) -> str | None:
    """Say why chat can't sign in when `led_away` returned `away`, or None when it can."""
    if away is None:
        return (
            f"Appear Offline couldn't look up {CHAT_DOMAIN}. Check your internet connection. If "
            "that works, a router with DNS rebinding protection may be hiding the name. Allow it "
            "in the router's settings, or use another DNS server."
        )
    if away:
        return (
            f"Appear Offline needs {CHAT_DOMAIN} to lead to this PC, and on your network it "
            "doesn't. A router with DNS rebinding protection can cause that. Allow the name in "
            "its settings, or use another DNS server, and try again."
        )
    return None


def _cert_fault(cert: x509.Certificate) -> str | None:
    from cryptography import x509

    try:
        names = cert.extensions.get_extension_for_class(
            x509.SubjectAlternativeName
        ).value.get_values_for_type(x509.DNSName)
    except x509.ExtensionNotFound:
        names = []
    if CHAT_DOMAIN not in names:
        return f"it is for {names or 'no name'}, not {CHAT_DOMAIN}"
    began, ends = cert.not_valid_before_utc, cert.not_valid_after_utc
    if not began <= datetime.now(UTC) <= ends:
        return f"it runs from {began:%Y-%m-%d} to {ends:%Y-%m-%d}"
    return None


def _pem_from(pfx: bytes) -> bytes | None:
    try:
        from cryptography.hazmat.primitives.serialization import (
            Encoding,
            NoEncryption,
            PrivateFormat,
            pkcs12,
        )

        key, cert, chain = pkcs12.load_key_and_certificates(pfx, None)
        if key is None or cert is None:
            note("cert: the download has no key or no certificate")
            return None
        fault = _cert_fault(cert)
        if fault:
            note(f"cert: turned down, as {fault}")
            return None
        pem = b"".join(c.public_bytes(Encoding.PEM) for c in [cert, *(chain or [])])
        return pem + key.private_bytes(Encoding.PEM, PrivateFormat.PKCS8, NoEncryption())
    except Exception as e:
        # cryptography can be missing, or can refuse the pfx with several
        # kinds of exception, and every one of them means no certificate.
        note(f"cert: the pfx didn't convert ({e!r})")
        return None


def _fetch_cert() -> bool:
    try:
        got = fetch(CERT_URL)
        got.raise_for_status()
    except OSError as e:
        note(f"cert: the download failed ({e})")
        return False
    pem = _pem_from(got.content)
    if pem is None:
        return False
    # The backend and the helper can both be downloading it.
    fresh = _CERT.with_name(f".chat-{uuid.uuid4().hex}.tmp")
    try:
        _CERT.parent.mkdir(parents=True, exist_ok=True)
        fresh.write_bytes(pem)
        # Loaded before it replaces the saved one, so a PEM the ssl module
        # refuses never becomes the one the proxy starts with. This is also
        # what says the key is the certificate's own.
        ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER).load_cert_chain(fresh)
        patiently(lambda: fresh.replace(_CERT))
    except ssl.SSLError as e:
        note(f"cert: the converted PEM won't load ({e})")
    except OSError as e:
        note(f"cert: the converted PEM wasn't saved to {_CERT} ({e!r})")
    else:
        note("cert: downloaded and saved")
        return True
    with contextlib.suppress(OSError):
        fresh.unlink()
    return False


def saved_cert_fits() -> bool:
    """Return whether the saved certificate can be served today."""
    try:
        from cryptography import x509

        cert = x509.load_pem_x509_certificate(_CERT.read_bytes())
        # The key comes last in the file, so it is what a lost write takes.
        ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER).load_cert_chain(_CERT)
    except (OSError, ValueError, ImportError):
        return False
    return _cert_fault(cert) is None


def _cert_is_recent() -> bool:
    return 0 <= time.time() - file_time(_CERT) < _CERT_FRESH


def ensure_cert() -> Path:
    """Return the chat proxy's certificate file, downloaded only when none in date is saved."""
    # The helper fetches a newer one while it runs, so a launch never waits
    # on the download for a certificate that still works.
    if saved_cert_fits() or _fetch_cert():
        return _CERT
    msg = (
        "Appear Offline couldn't get its certificate. The download from "
        f"{CERT_URL} failed and the saved copy is missing or out of date. "
        "Check your connection and try again."
    )
    raise RuntimeError(msg)


class ServedCert:
    """The certificate chat is served with, which is renewed while the proxy runs."""

    def __init__(self) -> None:
        """Start with none."""
        self.tls: ssl.SSLContext | None = None
        self.made = 0.0
        self.asked = -math.inf

    def serve(self, cert: Path) -> ssl.SSLContext:
        """Load `cert`, and return the context that hands each connection the newest one."""
        self.made = file_time(_CERT)
        tls = self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(cert)

        def newest(sock: Any, _name: str | None, _tls: ssl.SSLContext) -> None:
            sock.context = self.tls

        tls.sni_callback = newest
        return tls

    def renew(self) -> None:
        """Download a certificate when the saved one is getting old, and serve it."""
        now = time.monotonic()
        works = _cert_is_recent() and saved_cert_fits()
        if not works and now - self.asked >= _CERT_LOOK:
            self.asked = now
            _fetch_cert()
        self.load()

    def load(self) -> None:
        """Serve the saved certificate, when it is a newer one than chat is using."""
        made = file_time(_CERT)
        if made == self.made or not saved_cert_fits():
            return
        # A context keeps one certificate for each type of key, so a new one
        # loaded into the old context could stand unused beside a lapsed one.
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        try:
            tls.load_cert_chain(_CERT)
        except OSError as e:
            note(f"cert: the new one didn't load, and is tried again ({e!r})")
            return
        self.tls, self.made = tls, made


def _made(
    name: str, *, began: int = -1, ends: int = 30, rsa_key: bool = False
) -> tuple[bytes, bytes]:
    from datetime import timedelta

    from cryptography import x509
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec, rsa
    from cryptography.hazmat.primitives.serialization import Encoding, NoEncryption, pkcs12
    from cryptography.x509.oid import NameOID

    key: ec.EllipticCurvePrivateKey | rsa.RSAPrivateKey = (
        rsa.generate_private_key(65537, 2048)
        if rsa_key
        else ec.generate_private_key(ec.SECP256R1())
    )
    who = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, name)])
    now = datetime.now(UTC)
    cert = (
        x509.CertificateBuilder()
        .subject_name(who)
        .issuer_name(who)
        .public_key(key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now + timedelta(days=began))
        .not_valid_after(now + timedelta(days=ends))
        .add_extension(x509.SubjectAlternativeName([x509.DNSName(name)]), critical=False)
        .sign(key, hashes.SHA256())
    )
    pfx = pkcs12.serialize_key_and_certificates(None, key, cert, None, NoEncryption())
    return pfx, cert.public_bytes(Encoding.PEM)


def _check_name() -> None:
    from unittest import mock

    from common.check import check

    def named(*found: str) -> Any:
        rows = [(2, 1, 6, "", (at, 0)) for at in found]
        return mock.patch("socket.getaddrinfo", return_value=rows)

    with named("127.0.0.1", "::1"):
        check(led_away() == [] and name_fault([]) is None)
    with named("127.0.0.1", "10.0.0.5"):
        check(led_away() == ["10.0.0.5"] and name_fault(["10.0.0.5"]))
    with mock.patch("socket.getaddrinfo", side_effect=socket.gaierror(11001, "no such host")):
        check(led_away() is None, "a name the router drops passed")
    check("internet connection" in (name_fault(None) or ""), "a dead line blamed on the router")


def _check_download() -> None:
    from unittest import mock

    import requests
    from common.check import check

    check(_pem_from(_made(CHAT_DOMAIN)[0]) is not None, "the chat domain's own was refused")
    check(_pem_from(_made("elsewhere.example")[0]) is None, "another name's was taken")
    check(_pem_from(_made(CHAT_DOMAIN, began=-100, ends=-10)[0]) is None, "a lapsed one")
    check(_pem_from(_made(CHAT_DOMAIN, began=5)[0]) is None, "one not yet in date")
    check(_pem_from(b"not a pfx") is None)
    for gone in (OSError("no roots"), requests.ConnectionError("down")):
        with mock.patch(f"{__name__}.fetch", side_effect=gone):
            check(not _fetch_cert(), f"{gone!r} counted as a download")


def _check_saved(saved: Path) -> None:
    from unittest import mock

    from common.check import check, present

    good = present(_pem_from(_made(CHAT_DOMAIN)[0]))
    with mock.patch(f"{__name__}._fetch_cert", return_value=False) as fetched:
        saved.write_bytes(good)
        os.utime(saved, (0, 0))
        check(ensure_cert() == saved)
        check(not fetched.called, "a launch waited to replace one that works")
        saved.write_bytes(good[:-80] + bytes(80))
        check(not saved_cert_fits(), "a certificate without its key was used")
        saved.write_bytes(_made(CHAT_DOMAIN, began=-100, ends=-10)[1])
        try:
            lapsed: Path | None = ensure_cert()
        except RuntimeError:
            lapsed = None
        check(lapsed is None, "a saved certificate that ran out was used")
        fetched.reset_mock()
        served = ServedCert()
        served.renew()
        served.renew()
        check(fetched.call_count == 1, "one that ran out in its first week was kept")


def _check_served(saved: Path) -> None:
    from unittest import mock

    from common.check import check, present
    from offline_programs import Client
    from offline_relay import Relay

    saved.write_bytes(present(_pem_from(_made(CHAT_DOMAIN)[0])))
    os.utime(saved, (0, 0))
    served, relay = ServedCert(), Relay(Client())
    with mock.patch(f"{__name__}._fetch_cert", return_value=False) as fetched:
        relay.open(served.serve(saved))
        first = served.tls
        for _ in range(3):
            served.renew()
        check(fetched.call_count == 1, "a download that failed was tried on every look")
        check(served.tls is first, "a failed renewal was loaded")
        served.asked -= _CERT_LOOK
        served.renew()
        check(fetched.call_count == 2, "a download that failed wasn't tried again")
        # The backend saved one for a press, and the proxy is up already.
        # Its key is of another type, which OpenSSL keeps beside the old.
        saved.write_bytes(present(_pem_from(_made(CHAT_DOMAIN, rsa_key=True)[0])))
        with (
            mock.patch(f"{__name__}.saved_cert_fits", return_value=True),
            mock.patch.object(ssl.SSLContext, "load_cert_chain", side_effect=OSError),
        ):
            served.load()
        check(served.tls is first, "one that didn't load was put to use")
        served.load()
        newer = served.tls
        served.load()
        check(newer is not first and served.tls is newer, "a newer one wasn't loaded once")
        served.renew()
        check(fetched.call_count == 2, "one from this week was fetched again")
    asks = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    asks.load_verify_locations(cafile=saved)
    with (
        socket.create_connection(("127.0.0.1", relay.port or 0), 5) as line,
        asks.wrap_socket(line, server_hostname=CHAT_DOMAIN) as chat,
    ):
        check(chat.getpeercert(), "chat still had the old certificate")
        # The relay logs from a thread of its own before it hangs up, and a
        # print while Python ends crashes it.
        check(chat.recv(1) == b"", "a client with no chat host was kept")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch("offline_log._LOG", Path(tmp) / "engine.log"),
        mock.patch(f"{__name__}._CERT", Path(tmp) / "chat.pem"),
    ):
        _check_name()
        _check_download()
        _check_saved(Path(tmp) / "chat.pem")
        _check_served(Path(tmp) / "chat.pem")
    print("offline_cert self-check OK")


if __name__ == "__main__":
    _self_check()
