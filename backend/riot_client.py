# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Talking to the VALORANT client on this PC and to Riot's servers through it.

Reads the lockfile, the tokens and the region, and throttles every call.
"""

from __future__ import annotations

import base64
import heapq
import json
import os
import re
import ssl
import threading
import time
from collections import deque
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

import requests
import urllib3
from common import console_logger, data_path, env_number, read_json, write_atomic
from requests.adapters import HTTPAdapter
from urllib3.util.retry import Retry
from vconstants import GAMEMODES, map_name_from_path

# The Riot client serves its local API on 127.0.0.1 with a self-signed
# certificate, so the loopback calls pass verify=False. The *.a.pvp.net calls
# carry the entitlements and access tokens and must verify.
urllib3.disable_warnings(urllib3.exceptions.InsecureRequestWarning)


@dataclass
class _State:
    """What the client has said once, kept for every later ask."""

    # The client's version, read once from its presence or its log.
    client_version: str | None = None
    # Whether the party payload's keys have been logged once.
    party_logged: bool = False
    # When the party started queueing, while it queues.
    queue_started: float | None = None


_STATE = _State()

_SESSIONS = threading.local()
# Windows drops a DNS answer for Riot's hosts now and then even on a steady
# line, so a resolve or connect that fails is tried twice more, about a second
# apart. A slow answer is not retried, because that would double an 8 second
# wait. A 429 has to come back as a response, since urllib3 otherwise raises
# on its Retry-After, and the hold and the lockout below never see it.
_RETRY = Retry(
    total=2,
    connect=2,
    read=0,
    status=0,
    other=0,
    backoff_factor=0.5,
    respect_retry_after_header=False,
)
# The client's token, by the lockfile it came through: the headers, whose
# they are and when they were fetched. Every tick makes a new LocalAuth, and
# a token lasts about an hour.
_TOKENS: dict[tuple[str, str], tuple[dict[str, Any], str, float]] = {}
_TOKEN_SECS = 300.0


def _session() -> requests.Session:
    """Return this thread's session, which keeps its connections open.

    A session per call builds a TLS context and reads the Windows certificate
    store every time, which measured as nine tenths of the backend's idle work.
    """
    session: requests.Session | None = getattr(_SESSIONS, "session", None)
    if session is None:
        session = requests.Session()
        session.mount("https://", HTTPAdapter(max_retries=_RETRY))
        # The client's own API refusing means the game is closed, which
        # should show straight away.
        session.mount("https://127.0.0.1", HTTPAdapter())
        _SESSIONS.session = session
    return session


_log = console_logger("riot_client")

# What the calls to the client on this PC pass as their proxies. Windows'
# proxy setting covers 127.0.0.1 unless somebody excepts it, and a proxy on
# another machine then looks for the client there and finds nothing.
_DIRECT = {"no_proxy": "127.0.0.1"}
_SERVER_AUTH = "1.3.6.1.5.5.7.3.1"


def trust_windows_roots() -> None:
    """Have every web request trust the roots Windows trusts, beside the bundled ones.

    Antivirus that scans HTTPS, and a school or office network that does,
    signs every site with a root that only Windows has been given, and
    requests reads nothing but its own bundle. A bundle already named in the
    environment is somebody's own choice and stays.
    """
    if os.environ.get("REQUESTS_CA_BUNDLE") or os.environ.get("CURL_CA_BUNDLE"):
        return
    path = Path(data_path("roots.pem"))
    tmp = path.with_suffix(".tmp")
    try:
        roots = Path(requests.certs.where()).read_text(encoding="utf-8")
        for der, kind, trust in ssl.enum_certificates("ROOT"):
            for_sites = trust is True or (not isinstance(trust, bool) and _SERVER_AUTH in trust)
            if kind == "x509_asn" and for_sites:
                roots += ssl.DER_cert_to_PEM_cert(der)
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp.write_text(roots, encoding="utf-8")
        # Loaded before it is used, as a file that can't be read as roots
        # would fail every request where the bundled ones fail none.
        ssl.create_default_context(cafile=str(tmp))
        tmp.replace(path)
    except (OSError, ValueError) as e:
        _log(f"Windows' roots couldn't be added ({e!r}), so only the bundled ones are trusted")
        return
    os.environ["REQUESTS_CA_BUNDLE"] = str(path)


_RIOT_RATE_LOCK = threading.Lock()
_RIOT_MAX_RPS = env_number("RIOT_MAX_RPS", 10.0, low=0.0)
_RIOT_BURST = _RIOT_MAX_RPS if _RIOT_MAX_RPS > 0 else 1.0
_RIOT_BUCKET = {"tokens": _RIOT_BURST, "at": 0.0}

_MMR_BURST = 24.0
_MMR_RPS = 0.4
_MMR_BUCKET = {"tokens": _MMR_BURST, "at": 0.0}

# A 429's Retry-After holds back every endpoint in its family until then.
_HOLD_UNTIL = {"mmr": 0.0, "other": 0.0, "glz": 0.0}


def _family(endpoint: str) -> str:
    # The glz server runs the match itself, so a 429 on match history must
    # not hold agent select or the in-game board.
    if endpoint.startswith("glz:"):
        return "glz"
    return "mmr" if endpoint.startswith("/mmr/") else "other"


def held_secs(endpoint: str) -> float:
    """Return how long Riot asked calls like `endpoint` to wait, in seconds."""
    with _RIOT_RATE_LOCK:
        return max(0.0, _HOLD_UNTIL[_family(endpoint)] - time.time())


def _set_hold(endpoint: str, seconds: float) -> None:
    fam = _family(endpoint)
    with _RIOT_RATE_LOCK:
        _HOLD_UNTIL[fam] = max(_HOLD_UNTIL[fam], time.time() + seconds)


def _take_token(bucket: dict[str, Any], burst: float, rps: float) -> None:
    while True:
        with _RIOT_RATE_LOCK:
            now = time.time()
            if bucket["at"] == 0.0:
                bucket["at"] = now
            bucket["tokens"] = min(burst, bucket["tokens"] + (now - bucket["at"]) * rps)
            bucket["at"] = now
            if bucket["tokens"] >= 1.0:
                bucket["tokens"] -= 1.0
                return
            wait = (1.0 - bucket["tokens"]) / rps
        time.sleep(wait)


# Riot lets about 60 match and history lookups through in any minute, then
# locks them all out for a minute (measured as 60 to 66 at any speed, then
# Retry-After 60). Staying under that never costs the lockout, so the limit is
# learned. A lockout lowers it a little under what got through and saves it.
# Below where it starts, each minute held at it without one raises it by one.
# Above that it takes ten, because probing near the real limit costs a lockout
# and a lockout costs a whole minute.
_BUDGET_FILE = data_path("riot_budget.json")
_BUDGET_MAX = 60
_BUDGET_MIN = 10
_BUDGET_START = 55
_BUDGET_CLEAN = 10
_BUDGET: dict[str, Any] = {"limit": _BUDGET_START, "window": 60.0}
_BUDGET_SEEN: dict[str, Any] = {
    "loaded": False,
    "clean": 0,
    "counted_at": 0.0,
    "waiting": 0,
    "urgent": 0,
    "reserve": 5,
    "locked_at": 0.0,
}
_SENT: deque[float] = deque()


def _budget_load() -> None:
    if _BUDGET_SEEN["loaded"]:
        return
    _BUDGET_SEEN["loaded"] = True
    kept = read_json(_BUDGET_FILE, {})
    try:
        limit = int(kept.get("limit", _BUDGET["limit"]))
        window = float(kept.get("window", _BUDGET["window"]))
    except (AttributeError, TypeError, ValueError):
        return
    _BUDGET["limit"] = min(_BUDGET_MAX, max(_BUDGET_MIN, limit))
    _BUDGET["window"] = min(300.0, max(60.0, window))


# What one player's first five games cost: their history and five matches.
_FIRST_READ = 6


def keep_for_first_reads(players: int) -> None:
    """Hold room in Riot's minute back from deeper reads, for `players` yet to turn up."""
    with _RIOT_RATE_LOCK:
        _BUDGET_SEEN["reserve"] = max(0, players)


def _budget_room(now: float, *, background: bool, urgent: bool = False) -> float:
    # Seconds until a lookup can go out, under the lock. A deeper read leaves
    # room for five players' first reads while more can still arrive, and
    # stands aside for one that is waiting, so a new player's first five never
    # queue behind it.
    _budget_load()
    window = float(_BUDGET["window"])
    while _SENT and now - _SENT[0] >= window:
        _SENT.popleft()
    limit = int(_BUDGET["limit"])
    if background and _BUDGET_SEEN["waiting"]:
        return 1.0
    # Something you opened goes ahead of the fills still reading the lobby.
    if not urgent and _BUDGET_SEEN["urgent"]:
        return 1.0
    held = min(_FIRST_READ * _BUDGET_SEEN["reserve"], limit // 2) if background else 0
    cap = limit - held
    over = len(_SENT) - cap
    if over < 0:
        return 0.0
    if len(_SENT) >= limit and now - _BUDGET_SEEN["counted_at"] >= window:
        # A minute held at the limit with no lockout says it may be low.
        _BUDGET_SEEN["counted_at"] = now
        _BUDGET_SEEN["clean"] += 1
        need = 1 if limit < _BUDGET_START else _BUDGET_CLEAN
        if _BUDGET_SEEN["clean"] >= need and limit < _BUDGET_MAX:
            _BUDGET.update(limit=limit + 1)
            _BUDGET_SEEN["clean"] = 0
            write_atomic(_BUDGET_FILE, _BUDGET, prefix="riot_budget")
    return max(0.05, _SENT[over] + window - now)


def _budget_take(*, background: bool, urgent: bool = False) -> float:
    # Takes a lookup's place in the minute and returns 0, or says how long
    # until there is one.
    with _RIOT_RATE_LOCK:
        now = time.time()
        wait = _budget_room(now, background=background, urgent=urgent)
        if wait <= 0:
            _SENT.append(now)
        return wait


def budget_wait() -> float:
    """Return how many seconds until a deeper read could go out, 0 if one can now."""
    with _RIOT_RATE_LOCK:
        room = _budget_room(time.time(), background=True)
    return max(room, held_secs("/match-details/"))


def budget_eta(lookups: int) -> float:
    """Return about how many seconds `lookups` deeper reads take at the pace Riot allows."""
    with _RIOT_RATE_LOCK:
        _budget_load()
        now = time.time()
        window = float(_BUDGET["window"])
        while _SENT and now - _SENT[0] >= window:
            _SENT.popleft()
        limit = int(_BUDGET["limit"])
        cap = max(1, limit - min(_FIRST_READ * _BUDGET_SEEN["reserve"], limit // 2))
        sent = list(_SENT)
    # Played out a lookup at a time: each takes the first free place in the
    # minute, and gives it back a minute later.
    over = max(0, len(sent) - cap)
    slots = [now] * max(0, cap - len(sent)) + [at + window for at in sent[over:]]
    heapq.heapify(slots)
    last = now
    for _ in range(lookups):
        last = heapq.heappop(slots)
        heapq.heappush(slots, last + window)
    # A second for the answers themselves, which take about a third of one.
    return last - now + 1.0 + held_secs("/match-details/")


def _budget_lockout(retry_after: float) -> None:
    # Riot counted more than this side did, so the limit drops to a little
    # under what got through, by 2 at least and 8 at most, and is kept for
    # next time. The game itself spends the same allowance, so what this side
    # counted can be well short of Riot's limit, and a deep cut on that takes
    # hours to climb back. The lookups in flight all come back 429 together,
    # and that is one lockout.
    with _RIOT_RATE_LOCK:
        _budget_load()
        now = time.time()
        if now - _BUDGET_SEEN["locked_at"] < _BUDGET["window"]:
            return
        _BUDGET_SEEN["locked_at"] = now
        limit = int(_BUDGET["limit"])
        got = len(_SENT)
        new = max(_BUDGET_MIN, min(limit, max(got, limit - 6)) - 2)
        window = min(300.0, max(float(_BUDGET["window"]), retry_after))
        _BUDGET.update(limit=new, window=window)
        _BUDGET_SEEN["clean"] = 0
        write_atomic(_BUDGET_FILE, _BUDGET, prefix="riot_budget")
    _log(f"locked out after {got} lookups in a minute, keeping to {new} from now on")


def _riot_throttle(endpoint: str, *, budget: bool = False, urgent: bool = False) -> None:
    if _RIOT_MAX_RPS <= 0:
        return
    while True:
        wait = held_secs(endpoint)
        if wait <= 0:
            break
        time.sleep(wait)
    if budget:
        while (wait := _budget_take(background=False, urgent=urgent)) > 0:
            with _RIOT_RATE_LOCK:
                _BUDGET_SEEN["waiting"] += 1
                _BUDGET_SEEN["urgent"] += urgent
            try:
                time.sleep(wait)
            finally:
                with _RIOT_RATE_LOCK:
                    _BUDGET_SEEN["waiting"] -= 1
                    _BUDGET_SEEN["urgent"] -= urgent
        # Riot can ask for a pause while this waited on the budget, and a
        # call sent into it only makes the pause longer.
        while (wait := held_secs(endpoint)) > 0:
            time.sleep(wait)
    if _family(endpoint) == "mmr":
        _take_token(_MMR_BUCKET, _MMR_BURST, _MMR_RPS)
    _take_token(_RIOT_BUCKET, _RIOT_BURST, _RIOT_MAX_RPS)


def _retry_after(resp: requests.Response) -> float:
    """Return the seconds a 429 asks for, 0 when it doesn't say."""
    try:
        return max(0.0, float(resp.headers.get("Retry-After") or 0))
    except (TypeError, ValueError):
        return 0.0


class ClientNotReadyError(Exception):
    """The Riot client is running but has no entitlements to hand out yet."""


class GameNotStartedError(Exception):
    """VALORANT hasn't got far enough into starting to say which region it plays in."""


def _lockfile_path() -> Path:
    return Path(os.getenv("LOCALAPPDATA", "")) / r"Riot Games\Riot Client\Config\lockfile"


def _shooter_log_path() -> Path:
    return Path(os.getenv("LOCALAPPDATA", "")) / r"VALORANT\Saved\Logs\ShooterGame.log"


# The region's servers as the log names them. Every call to them carries the
# account's tokens, so only a plain label under a.pvp.net is ever taken from
# the log, and a line that reads any other way names no server.
_PD_HOST = re.compile(r"([a-z0-9-]+)\.a\.pvp\.net/account-xp/v1/", re.IGNORECASE)
_GLZ_HOST = re.compile(r"\bglz-([a-z0-9-]+)\.([a-z0-9-]+)\.a\.pvp\.net/", re.IGNORECASE)


class LocalAuth:
    """The VALORANT client on this PC, and Riot's servers reached with its tokens."""

    def __init__(self) -> None:
        """Read the lockfile, and the region from the client's log."""
        self.lockfile = self._get_lockfile()
        shard, glz = self._get_region()
        self.pd_url = f"https://pd.{shard}.a.pvp.net"
        self.glz_url = f"https://glz-{glz[0]}.{glz[1]}.a.pvp.net"
        self.shard = shard
        self.kept_headers: dict[str, Any] | None = None
        self.puuid = ""
        self.req_count = 0

    @staticmethod
    def available() -> bool:
        """Return whether the Riot client is running, by whether its lockfile is there."""
        return _lockfile_path().is_file()

    def _get_lockfile(self) -> dict[str, Any]:
        with _lockfile_path().open(encoding="utf-8") as f:
            keys = ["name", "PID", "port", "password", "protocol"]
            return dict(zip(keys, f.read().split(":"), strict=True))

    def _get_region(self) -> list[Any]:
        pd_url = glz_url = None
        if not _shooter_log_path().is_file():
            msg = "VALORANT hasn't written ShooterGame.log yet"
            raise GameNotStartedError(msg)
        with _shooter_log_path().open(encoding="utf8", errors="replace") as f:
            for line in f:
                if found := _PD_HOST.search(line):
                    pd_url = found[1]
                elif found := _GLZ_HOST.search(line):
                    glz_url = [found[1], found[2]]
                if pd_url and glz_url:
                    if pd_url == "pbe":
                        return ["na", ["na-1", "na"]]
                    return [pd_url, glz_url]
        # The log starts over each launch, and names the region's servers a
        # little way into starting up.
        msg = "could not parse region from ShooterGame.log"
        raise GameNotStartedError(msg)

    def _local_headers(self) -> dict[str, str]:
        token = base64.b64encode(("riot:" + self.lockfile["password"]).encode()).decode()
        return {"Authorization": f"Basic {token}"}

    def client_version(self) -> str:
        """Return the client's version, from its presence, valorant-api or its log.

        Kept once found. release-09.00 when nothing says, without keeping that.
        """
        if _STATE.client_version:
            return _STATE.client_version
        try:
            data = self.local_get("/chat/v4/presences")
            for pr in (data or {}).get("presences", []) or []:
                if pr.get("product") != "valorant" or not pr.get("private"):
                    continue
                try:
                    priv = json.loads(base64.b64decode(str(pr["private"])).decode("utf-8"))
                except ValueError:
                    continue
                v = (priv.get("partyPresenceData") or {}).get("partyClientVersion") or priv.get(
                    "partyClientVersion"
                )
                if v:
                    _STATE.client_version = v
                    _log(f"client version (local presence): {v}")
                    return v
        except (requests.RequestException, ValueError, AttributeError, TypeError) as e:
            _log(f"local presence version lookup failed ({e!r}), trying valorant-api")
        try:
            data = requests.get("https://valorant-api.com/v1/version", timeout=6).json()
            rcv = (data.get("data") or {}).get("riotClientVersion")
            if rcv:
                _STATE.client_version = rcv
                _log(f"client version (valorant-api): {rcv}")
                return rcv
        except (requests.RequestException, ValueError, AttributeError) as e:
            _log(f"valorant-api version lookup failed ({e!r}), using the log")
        try:
            with _shooter_log_path().open(encoding="utf8", errors="replace") as f:
                for line in f:
                    if "CI server version:" in line:
                        v = line.split("CI server version:", 1)[1].strip()
                        if v:
                            _STATE.client_version = v
                            return v
        except (OSError, ValueError) as e:
            _log(f"ShooterGame.log version lookup failed ({e!r}), using release-09.00")
        return "release-09.00"

    def headers(self, *, refresh: bool = False) -> dict[str, Any]:
        """Return the headers Riot's servers want, with this account's tokens.

        Kept for the lockfile's session, and fetched again with `refresh`.
        """
        if self.kept_headers and not refresh:
            return self.kept_headers
        key = (str(self.lockfile.get("port")), str(self.lockfile.get("password")))
        kept = _TOKENS.get(key)
        if kept and not refresh and time.time() - kept[2] < _TOKEN_SECS:
            self.kept_headers, self.puuid = kept[0], kept[1]
            return self.kept_headers
        resp = _session().get(
            f"https://127.0.0.1:{self.lockfile['port']}/entitlements/v1/token",
            headers=self._local_headers(),
            verify=False,
            timeout=5,
            proxies=_DIRECT,
        )
        try:
            ent = resp.json()
        except ValueError:
            ent = None
        if not isinstance(ent, dict) or not all(
            k in ent for k in ("subject", "accessToken", "token")
        ):
            msg = f"entitlements not ready (HTTP {resp.status_code})"
            raise ClientNotReadyError(msg)
        self.puuid = ent["subject"]
        self.kept_headers = {
            "Authorization": f"Bearer {ent['accessToken']}",
            "X-Riot-Entitlements-JWT": ent["token"],
            "X-Riot-ClientPlatform": (
                "ew0KCSJwbGF0Zm9ybVR5cGUiOiAiUEMiLA0KCSJwbGF0Zm9ybU9TIjog"
                "IldpbmRvd3MiLA0KCSJwbGF0Zm9ybU9TVmVyc2lvbiI6ICIxMC4wLjE5"
                "MDQyLjEuMjU2LjY0Yml0IiwNCgkicGxhdGZvcm1DaGlwc2V0IjogIlVua25vd24iDQp9"
            ),
            "X-Riot-ClientVersion": self.client_version(),
            "User-Agent": "ShooterGame/13 Windows/10.0.19043.1.256.64bit",
        }
        _TOKENS[key] = (self.kept_headers, self.puuid, time.time())
        return self.kept_headers

    @staticmethod
    def _json(resp: requests.Response) -> dict[str, Any]:
        try:
            return resp.json()
        except ValueError:
            if resp.status_code == 429:
                return {"errorCode": "RATE_LIMITED", "status": 429}
            return {}

    def glz_get(self, endpoint: str) -> dict[str, Any]:
        """Return a GET from the glz server, the one that runs matches and parties.

        It never waits out a pause Riot asked for. The board asks again on its
        next build, so until then the answer is throttled without being sent.
        """
        name = f"glz:{endpoint}"
        if held_secs(name) > 0:
            return {"errorCode": "RATE_LIMITED", "status": 429}
        _riot_throttle(name)
        self.req_count += 1
        resp = _session().get(self.glz_url + endpoint, headers=self.headers(), timeout=8)
        if resp.status_code == 429:
            _set_hold(name, _retry_after(resp) or 3.0)
            return {"errorCode": "RATE_LIMITED", "status": 429}
        return self._json(resp)

    def pd_get(
        self,
        endpoint: str,
        *,
        retries: int = 0,
        background: bool = False,
        urgent: bool = False,
    ) -> dict[str, Any]:
        """Return a GET from the pd server, retrying a 429 `retries` times with backoff.

        A `background` one never waits: with no room in the minute it comes
        back throttled without being sent, so a deeper read cannot hold a
        thread a first read needs. An `urgent` one is something you opened,
        and the lobby's fills wait while it does.
        """
        backoff = 3.0
        budgeted = _family(endpoint) == "other"
        for attempt in range(retries + 1):
            if background:
                if held_secs(endpoint) > 0 or (budgeted and _budget_take(background=True) > 0):
                    return {"errorCode": "RATE_LIMITED", "status": 429}
                _riot_throttle(endpoint)
            else:
                _riot_throttle(endpoint, budget=budgeted, urgent=urgent)
            self.req_count += 1
            resp = _session().get(self.pd_url + endpoint, headers=self.headers(), timeout=8)
            if resp.status_code == 429:
                ra = _retry_after(resp)
                _set_hold(endpoint, ra or backoff)
                if budgeted:
                    _budget_lockout(ra or backoff)
                if attempt < retries:
                    backoff += 3.0
                    continue
                return {"errorCode": "RATE_LIMITED", "status": 429}
            return self._json(resp)
        return {"errorCode": "RATE_LIMITED", "status": 429}

    def pd_put(self, endpoint: str, payload: Any, *, refresh: bool = False) -> dict[str, Any]:
        """Return a PUT to the pd server."""
        _riot_throttle(endpoint)
        self.req_count += 1
        return self._json(
            _session().put(
                self.pd_url + endpoint,
                headers=self.headers(refresh=refresh),
                json=payload,
                timeout=8,
            )
        )

    def local_get(self, endpoint: str) -> dict[str, Any]:
        """Return a GET from the client's own API on 127.0.0.1."""
        return (
            _session()
            .get(
                f"https://127.0.0.1:{self.lockfile['port']}{endpoint}",
                headers=self._local_headers(),
                verify=False,
                timeout=5,
                proxies=_DIRECT,
            )
            .json()
        )


def _offline_presence_private() -> dict[str, Any] | None:
    try:
        import offline_launch

        return offline_launch.captured_presence_private()
    except Exception as e:
        _log(f"offline presence lookup failed: {e!r}")
        return None


def chat_presences(auth: LocalAuth) -> list[dict[str, Any]]:
    """Return everyone's chat presences, with yours as offline mode last saw it."""
    data = auth.local_get("/chat/v4/presences")
    presences = [dict(p) for p in ((data or {}).get("presences", []) or []) if isinstance(p, dict)]
    private = _offline_presence_private()
    if not private:
        return presences

    encoded = base64.b64encode(json.dumps(private, separators=(",", ":")).encode("utf-8")).decode(
        "ascii"
    )
    mine = next(
        (
            i
            for i, p in enumerate(presences)
            if p.get("puuid") == auth.puuid and p.get("product") in (None, "valorant")
        ),
        None,
    )
    if mine is None:
        presences.insert(0, {"puuid": auth.puuid, "product": "valorant", "private": encoded})
    else:
        presence = presences.pop(mine)
        presence["product"] = "valorant"
        presence["private"] = encoded
        presences.insert(0, presence)
    return presences


def _iso_to_epoch(s: str | None) -> float | None:
    try:
        # 3.11+ fromisoformat parses the trailing Z itself.
        dt = datetime.fromisoformat(s or "")
        return dt.timestamp() if dt.year >= 2000 else None
    except (ValueError, TypeError, OverflowError, OSError):
        return None


def _self_presence_private(auth: LocalAuth) -> dict[str, Any] | None:
    try:
        presences = chat_presences(auth)
    except (requests.RequestException, ValueError, AttributeError, TypeError) as e:
        _log(f"presence read failed: {e!r}")
        return None
    for pr in presences:
        if pr.get("puuid") != auth.puuid or not pr.get("private"):
            continue
        if pr.get("product") not in (None, "valorant"):
            continue
        try:
            priv = json.loads(base64.b64decode(str(pr["private"])).decode("utf-8"))
            return priv if isinstance(priv, dict) else None
        except ValueError:
            return None
    return None


def party_snapshot(auth: LocalAuth) -> dict[str, Any]:
    """Return your party and its queue: who is in it, its state, and the queue time."""
    priv = _self_presence_private(auth)
    if not priv:
        return {"available": False}
    pdata = priv.get("partyPresenceData") or {}
    pid = pdata.get("partyId") or priv.get("partyId")
    if not pid:
        return {"available": False}

    def _label(q: str) -> str:
        return GAMEMODES.get(q, q.replace("_", " ").title())

    state = pdata.get("partyState") or "DEFAULT"
    qid = (
        priv.get("queueId") or (priv.get("matchPresenceData") or {}).get("queueId") or ""
    ).lower()
    snap = {
        "available": True,
        "partyId": pid,
        "queueId": qid or None,
        "queueName": _label(qid) if qid else None,
        "eligible": [],
        "state": state,
        "inQueue": "MATCHMAKING" in state,
        "queuedAt": None,
        "partySize": pdata.get("partySize") or priv.get("partySize") or 1,
        "isOwner": bool(pdata.get("isPartyOwner", True)),
        "allReady": True,
    }

    party = auth.glz_get(f"/parties/v1/parties/{pid}")
    if isinstance(party, dict) and party.get("Members"):
        if not _STATE.party_logged:
            _STATE.party_logged = True
            _log(f"party payload keys: {sorted(party.keys())}")
        members = party.get("Members") or []
        mine: dict[str, Any] = next((m for m in members if m.get("Subject") == auth.puuid), {})
        gqid = ((party.get("MatchmakingData") or {}).get("QueueID") or "").lower()
        if gqid:
            snap["queueId"], snap["queueName"] = gqid, _label(gqid)
        if party.get("State"):
            snap["state"] = party["State"]
            snap["inQueue"] = "MATCHMAKING" in party["State"]
        snap["eligible"] = [
            {"id": q, "name": _label(q)} for q in (party.get("EligibleQueues") or [])
        ]
        snap["queuedAt"] = _iso_to_epoch(party.get("QueueEntryTime"))
        snap["partySize"] = len(members)
        if "IsOwner" in mine:
            snap["isOwner"] = bool(mine.get("IsOwner"))
        snap["allReady"] = all(bool(m.get("IsReady", True)) for m in members)
        # A custom game has its map picked in the lobby. Matchmaking picks one
        # only once a match is found, so a queue lobby has none.
        custom = (party.get("CustomGameData") or {}).get("Settings") or {}
        if "CUSTOM_GAME" in str(snap["state"]) and custom.get("Map"):
            snap["map"] = map_name_from_path(custom["Map"])
    elif isinstance(party, dict) and party.get("status") == 429:
        snap["throttled"] = True

    if snap["inQueue"]:
        now = time.time()
        glz_at = snap["queuedAt"]
        if glz_at and glz_at <= now:
            _STATE.queue_started = glz_at
        elif _STATE.queue_started is None:
            _STATE.queue_started = now
        snap["queuedAt"] = _STATE.queue_started

        snap["queueElapsed"] = max(0, round(now - _STATE.queue_started, 1))
    else:
        _STATE.queue_started = None
        snap["queuedAt"] = None
    return snap


class RiotClient:
    """What the environment says: the Riot API key and where data comes from."""

    def __init__(self) -> None:
        """Read RIOT_API_KEY and DATA_SOURCE from the environment."""
        self.api_key = os.getenv("RIOT_API_KEY", "").strip()
        self.source_pref = os.getenv("DATA_SOURCE", "auto").strip().lower()


def _self_check() -> None:
    import tempfile
    from unittest import mock

    from common.check import check

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch(f"{__name__}._BUDGET_FILE", f"{tmp}/b.json"),
    ):
        _BUDGET.update(limit=20, window=60.0)
        _BUDGET_SEEN.update(loaded=True, clean=0, counted_at=0.0, waiting=0, locked_at=0.0)
        now = time.time()
        # Ten in the last minute: a deeper read is held to half of the limit
        # while players are still to come, and a first read still goes.
        _SENT.clear()
        _SENT.extend([now - 50] * 5 + [now - 1] * 5)
        check(_budget_take(background=True) > 0)
        check(_budget_take(background=False) == 0)
        # It frees up as the oldest leave the minute, not all at once.
        check(9 < budget_wait() < 11, budget_wait())
        # With everybody here, a deeper read can use the whole minute.
        keep_for_first_reads(0)
        check(budget_wait() == 0)
        keep_for_first_reads(5)
        # A first read waiting puts every deeper one aside.
        _SENT.clear()
        _BUDGET_SEEN["waiting"] = 1
        check(_budget_take(background=True) > 0)
        _BUDGET_SEEN["waiting"] = 0
        # Something you opened waiting puts the fills aside, but not itself.
        _BUDGET_SEEN["urgent"] = 1
        check(_budget_take(background=False) > 0)
        check(_budget_take(background=False, urgent=True) == 0)
        _BUDGET_SEEN["urgent"] = 0
        _SENT.clear()
        # A lockout after 18 of 20 lowers the limit to 16 and keeps it, and
        # one after only 5 lowers it by 8, not to 3.
        _SENT.extend([now] * 18)
        _budget_lockout(60.0)
        _budget_lockout(60.0)
        check(_BUDGET["limit"] == 16, _BUDGET)
        check(read_json(f"{tmp}/b.json", {}).get("limit") == 16)
        _BUDGET_SEEN["loaded"] = False
        _BUDGET.update(limit=50)
        _budget_load()
        check(_BUDGET["limit"] == 16, "a saved limit wasn't read back")
        _SENT.clear()
        _SENT.extend([now] * 5)
        _BUDGET_SEEN["locked_at"] = 0.0
        _BUDGET.update(limit=30)
        _budget_lockout(60.0)
        check(_BUDGET["limit"] == 22, _BUDGET)
        # Under where it started, a minute held at it without a lockout
        # raises it by one. Above, it takes ten.
        _SENT.clear()
        _SENT.extend([now] * 22)
        _BUDGET_SEEN.update(clean=0, counted_at=0.0)
        check(_budget_take(background=False) > 0)
        check(_BUDGET["limit"] == 23, _BUDGET)
        _BUDGET.update(limit=_BUDGET_START)
        _SENT.clear()
        _SENT.extend([now] * _BUDGET_START)
        _BUDGET_SEEN.update(clean=0, counted_at=0.0)
        check(_budget_take(background=False) > 0)
        check(_BUDGET["limit"] == _BUDGET_START, _BUDGET)
        _BUDGET.update(limit=14)
        # The finish is read off the minute: what fits now is done in a
        # second, and the rest waits for places to free up, a minute apart.
        _SENT.clear()
        keep_for_first_reads(0)
        check(budget_eta(10) < 2, budget_eta(10))
        _SENT.extend([now - 30] * 14)
        check(29 < budget_eta(5) < 32, budget_eta(5))
        check(89 < budget_eta(20) < 92, budget_eta(20))
        keep_for_first_reads(5)
        _SENT.clear()
    # The region is read from the log's own lines, and a line that would point
    # the account's tokens at another host names no server at all.
    with tempfile.TemporaryDirectory() as tmp:
        log, lockfile = Path(tmp) / "ShooterGame.log", Path(tmp) / "lockfile"
        lockfile.write_text("Riot Client:1:2:pw:https", encoding="utf-8")
        with (
            mock.patch(f"{__name__}._shooter_log_path", return_value=log),
            mock.patch(f"{__name__}._lockfile_path", return_value=lockfile),
        ):
            log.write_text(
                "LogHttp: server glz-elsewhere.example/x.y/z\n"
                "LogHttp: GET https://pd.eu.a.pvp.net/account-xp/v1/players/me\n",
                encoding="utf8",
            )
            try:
                taken: str | None = LocalAuth().glz_url
            except GameNotStartedError:
                taken = None
            check(taken is None, taken)
            # A line caught half written costs that line and not the region.
            with log.open("ab") as more:
                more.write(b"LogInit: \xff\xfe\n")
                more.write(b"LogHttp: GET https://glz-eu-1.eu.a.pvp.net/session/v1/sessions/me\n")
            auth = LocalAuth()
    check(auth.pd_url == "https://pd.eu.a.pvp.net", auth.pd_url)
    check(auth.glz_url == "https://glz-eu-1.eu.a.pvp.net", auth.glz_url)
    # The client on this PC is asked directly, whatever proxy Windows has set.
    with mock.patch(f"{__name__}._session") as session:
        auth.local_get("/x")
        check(session.return_value.get.call_args.kwargs.get("proxies") == _DIRECT)
    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch.dict(os.environ, {"REQUESTS_CA_BUNDLE": "theirs.pem"}),
        mock.patch(f"{__name__}.data_path", return_value=str(Path(tmp) / "roots.pem")),
    ):
        os.environ.pop("CURL_CA_BUNDLE", None)
        trust_windows_roots()
        check(os.environ["REQUESTS_CA_BUNDLE"] == "theirs.pem", "a chosen bundle was replaced")
        del os.environ["REQUESTS_CA_BUNDLE"]
        trust_windows_roots()
        made = Path(os.environ.get("REQUESTS_CA_BUNDLE", ""))
        bundled = Path(requests.certs.where()).read_text(encoding="utf-8")
        trusted = made.read_text(encoding="utf-8") if made.name == "roots.pem" else ""
        check(trusted.startswith(bundled) and len(trusted) > len(bundled), made)
    # A 429 from the match server holds its calls back for as long as it asks,
    # answered throttled without being sent, and holds nothing else.
    auth.kept_headers = {"Authorization": "Bearer t"}
    busy = mock.Mock(status_code=429, headers={"Retry-After": "30"})
    with mock.patch(f"{__name__}._session") as session:
        session.return_value.get.return_value = busy
        check(auth.glz_get("/parties/v1/parties/p").get("status") == 429)
        check(auth.glz_get("/parties/v1/parties/p").get("status") == 429)
        check(session.return_value.get.call_count == 1, session.return_value.get.call_count)
    check(29 < held_secs("glz:/x") <= 30 and held_secs("/match-details/") == 0, _HOLD_UNTIL)
    _HOLD_UNTIL["glz"] = 0.0
    # A failed resolve is tried again on Riot's hosts, never on the client's own.
    riot = _session().get_adapter("https://pd.na.a.pvp.net/")
    local = _session().get_adapter("https://127.0.0.1:1234/")
    check(isinstance(riot, HTTPAdapter) and riot.max_retries.connect == 2, riot)
    check(isinstance(local, HTTPAdapter) and not local.max_retries.total, local)
    # A 429 must reach pd_get rather than end as urllib3's RetryError.
    check(not riot.max_retries.is_retry("GET", 429, has_retry_after=True), riot.max_retries)
    print(
        "riot_client self-check OK (a minute's budget, first reads ahead, learned limit, "
        "lookups retried)"
    )


if __name__ == "__main__":
    _self_check()
