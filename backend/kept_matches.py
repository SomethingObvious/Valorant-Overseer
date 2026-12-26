# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Finished matches kept on disk, so that a restart asks Riot only for the ones since."""

from __future__ import annotations

import contextlib
import gzip
import json
import os
import re
import sqlite3
import sys
import threading
import time
import zlib
from pathlib import Path
from typing import Any

import encounter_log
from common import console_logger
from common.check import check
from common.jsonstore import data_path, patiently
from lookups import RETRY_SECS
from read_depth import KEEP, TOLD

# The match details behind your party's reads, kept on disk for as many days
# as the window says, or not at all for 0. A detail never changes once the
# game is over, so after a restart only the games played since are asked of
# Riot. A read still only counts the newest games in its history.
_DIR = Path(data_path("matches"))
_MONTH_DAYS = 30
_MONTH_SUFFIX = ".month.json.gz"
# Retention limits apply together: age, file count and compressed bytes. A
# match is about 30 KB, so the count is the one that binds.
_MAX_MATCHES = 400
_MAX_BYTES = 64 * 1024 * 1024
_LOCK = threading.RLock()
# Everybody who has been in your party. Their matches are kept on disk.
YOURS: set[str] = set()
_REGULARS_LOCK = threading.Lock()
_REGULARS_FAILED = {"at": -RETRY_SECS}
_MATCH_ID = re.compile(r"[0-9a-fA-F-]{36}")

_log = console_logger("reveal")


# Drop unused fields and duplicate top-level kills, and share repeated strings.
# The Tendencies section needs playerLocations and victimLocation on each round's kills for
# spacing, spawn distance and gun range, so they stay on disk. In memory they
# go once the match is measured (see match_details.remember), as they double its size.
_UNREAD = {
    "match": ("kills", "bots", "coaches"),
    "round": (
        "playerEconomies",
        "playerScores",
        "plantPlayerLocations",
        "defusePlayerLocations",
        "plantLocation",
        "defuseLocation",
    ),
    "stats": ("ability",),
    "player": (
        "roundDamage",
        "scores",
        "newPlayerExperienceDetails",
        "behaviorFactors",
        "bonsaiBloomline",
        "platformInfo",
        "xpModifications",
    ),
}


def _interned(value: Any) -> Any:
    if isinstance(value, dict):
        return {sys.intern(k): _interned(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_interned(v) for v in value]
    return sys.intern(value) if isinstance(value, str) else value


def slim(md: dict[str, Any]) -> dict[str, Any]:
    """Return a match without the parts nothing here reads."""

    def without(part: Any, kind: str) -> Any:
        if not isinstance(part, dict):
            return part
        return {k: v for k, v in part.items() if k not in _UNREAD[kind]}

    lean = without(md, "match")
    if isinstance(lean.get("players"), list):
        lean["players"] = [without(p, "player") for p in lean["players"]]
    rounds = []
    for full_round in lean.get("roundResults") or []:
        rr = without(full_round, "round")
        if isinstance(rr, dict):
            rows = rr.get("playerStats") or []
            rr["playerStats"] = [without(ps, "stats") for ps in rows if isinstance(ps, dict)]
        rounds.append(rr)
    if "roundResults" in lean:
        lean["roundResults"] = rounds
    return _interned(lean)


def _path(mid: str, *, month: bool = False) -> Path | None:
    # Riot's ids only, so a strange one never names a file outside the folder.
    if not _MATCH_ID.fullmatch(mid):
        return None
    return _DIR / (mid + (_MONTH_SUFFIX if month else ".json.gz"))


def _days(path: Path) -> int:
    if not TOLD.is_set():
        # Until the window says how long to keep them, none is too old.
        return 36500
    month = KEEP["days"] and path.name.endswith(_MONTH_SUFFIX)
    return _MONTH_DAYS if month else KEEP["days"]


def kept_file(mid: str) -> Path | None:
    """Return where a match is kept, or None if it isn't or is too old."""
    for month in (True, False):
        path = _path(mid, month=month)
        if path is None:
            return None
        with contextlib.suppress(OSError):
            if path.stat().st_mtime >= time.time() - _days(path) * 86400:
                return path
    return None


def kept_detail(mid: str) -> dict[str, Any] | None:
    """Return a kept match, or None if there isn't one that can be read."""
    path = kept_file(mid)
    if path is None:
        return None
    try:
        with gzip.open(path, "rt", encoding="utf-8") as fh:
            md = json.load(fh)
    except (gzip.BadGzipFile, zlib.error, EOFError, ValueError) as e:
        # Out of the way, so the match is asked of Riot and kept again.
        _log(f"kept match {mid[:8]} is damaged: {type(e).__name__}: {e}")
        with contextlib.suppress(OSError):
            path.unlink()
        return None
    except OSError:
        return None
    return slim(md) if isinstance(md, dict) and "players" in md else None


def _regulars(owner: str | None) -> set[str]:
    # A database that is locked costs seconds a call, so after a failure
    # nobody is a regular for a while.
    with _REGULARS_LOCK:
        if time.monotonic() - _REGULARS_FAILED["at"] < RETRY_SECS:
            return set()
        try:
            return encounter_log.regulars(owner)
        except (OSError, sqlite3.Error) as e:
            _log(f"couldn't read who you keep meeting: {type(e).__name__}: {e}")
            _REGULARS_FAILED["at"] = time.monotonic()
            return set()


def keep_known(mid: str, md: dict[str, Any], owner: str | None) -> None:
    """Keep a match of yours or your party's, or for a month one with somebody you keep meeting."""
    longer = _path(mid, month=True)
    if not KEEP["days"] or longer is None or longer.exists():
        return
    who = {p.get("subject") for p in md["players"] or [] if isinstance(p, dict)}
    month = not who.isdisjoint(_regulars(owner))
    if month or owner in who or not who.isdisjoint(YOURS):
        keep_detail(mid, md, month=month)


def keep_detail(mid: str, md: dict[str, Any], *, month: bool = False) -> None:
    """Keep a match for as many days as the window says, or for a `month`."""
    path = _path(mid, month=month)
    longer = _path(mid, month=True)
    if not KEEP["days"] or path is None or longer is None or path.exists() or longer.exists():
        return
    started = ((md.get("matchInfo") or {}).get("gameStartMillis") or 0) / 1000
    if started < time.time() - _days(path) * 86400:
        return
    tmp = path.with_name(f".{mid}.{threading.get_ident()}.tmp")
    try:
        payload = gzip.compress(json.dumps(md, separators=(",", ":")).encode("utf-8"))
        with _LOCK:
            if not KEEP["days"] or path.exists() or not prune(incoming=len(payload)):
                return
            _DIR.mkdir(parents=True, exist_ok=True)
            tmp.write_bytes(payload)
            os.utime(tmp, (started, started))
            patiently(lambda: tmp.replace(path))
            if month:
                path.with_name(f"{mid}.json.gz").unlink(missing_ok=True)
    except OSError as e:
        _log(f"couldn't keep match {mid[:8]}: {e}")
        with contextlib.suppress(OSError):
            tmp.unlink()


def prune(*, incoming: int = 0) -> bool:
    """Drop the matches past the limits, and return whether `incoming` more bytes fit."""
    with _LOCK:
        if incoming > _MAX_BYTES:
            return False
        now = time.time()
        kept = _on_disk()
        if kept is None:
            return False
        total = sum(size for _, _, size in kept)
        count = len(kept)

        def fits() -> bool:
            return count + bool(incoming) <= _MAX_MATCHES and total + incoming <= _MAX_BYTES

        for modified, path, size in sorted(kept):
            if modified >= now - _days(path) * 86400 and fits():
                continue
            try:
                path.unlink()
            except OSError as e:
                _log(f"couldn't prune match cache: {e}")
                continue
            total -= size
            count -= 1
        return fits()


def _on_disk() -> list[tuple[float, Path, int]] | None:
    # Each file with its age and size, or None if they can't be looked at.
    kept = []
    # A process interrupted during a write may leave a temporary file.
    # Under the writer lock none of these belongs to an active write.
    for path in (*_DIR.glob("*.json.gz"), *_DIR.glob(".*.tmp")):
        try:
            stat = path.stat()
        except FileNotFoundError:
            continue
        except OSError as e:
            _log(f"couldn't inspect match cache: {e}")
            return None
        kept.append((0.0 if path.suffix == ".tmp" else stat.st_mtime, path, stat.st_size))
    return kept


def _check_slim() -> None:
    kill = {
        "victim": "b",
        "roundTime": 9,
        "finishingDamage": {"damageItem": "v"},
        "victimLocation": {"x": 0, "y": 0},
        "playerLocations": [{"subject": "a", "location": {"x": 300, "y": 400}}],
    }
    slimmed = slim(
        {
            "players": [{"subject": "a", "stats": {"kills": 1}, "roundDamage": [{}]}],
            "kills": [kill],
            "roundResults": [
                {
                    "winningTeam": "Red",
                    "playerEconomies": [{}],
                    "playerStats": [{"subject": "a", "kills": [kill]}],
                }
            ],
        }
    )
    want = {
        "players": [{"subject": "a", "stats": {"kills": 1}}],
        "roundResults": [
            {"winningTeam": "Red", "playerStats": [{"subject": "a", "kills": [kill]}]}
        ],
    }
    check(slimmed == want, slimmed)


def _check_ages(folder: Path) -> None:
    from unittest import mock

    mid = "12345678-1234-1234-1234-123456789abc"
    KEEP["days"] = 14
    TOLD.set()
    keep_detail(mid, {"players": [], "matchInfo": {"gameStartMillis": time.time() * 1000}})
    check(kept_detail(mid) == {"players": [], "matchInfo": mock.ANY}, "kept and read back")
    check(kept_detail("../outside") is None, "only Riot's ids name files")
    old = time.time() - 15 * 86400
    os.utime(folder / f"{mid}.json.gz", (old, old))
    check(kept_detail(mid) is None, "expired cache must not be read before pruning")
    prune()
    check(kept_detail(mid) is None, "kept past 14 days")
    long, short = folder / f"{mid}{_MONTH_SUFFIX}", folder / f"{mid}.json.gz"
    game: dict[str, Any] = {"players": [], "matchInfo": {"gameStartMillis": old * 1000}}
    keep_detail(mid, game)
    check(not short.exists(), "a party game kept at 15 days old")
    keep_detail(mid, game, month=True)
    check(kept_detail(mid) == game and prune() and long.exists(), "not kept a month")
    os.utime(long, (time.time(), time.time()))
    keep_detail(mid, game)
    check(not short.exists(), "kept twice")
    short.write_bytes(long.read_bytes())
    long.unlink()
    keep_detail(mid, game, month=True)
    check(long.exists() and not short.exists(), "the party's copy wasn't replaced")
    os.utime(long, (old - 16 * 86400, old - 16 * 86400))
    check(kept_detail(mid) is None and prune() and not long.exists(), "past a month")
    KEEP["days"] = 0
    keep_detail(mid, game, month=True)
    check(not long.exists(), "kept with keeping turned off")
    KEEP["days"] = 14


def _check_damage(folder: Path) -> None:
    # A damaged file goes, one that is only locked stays, and nothing is too
    # old until the window has said how long to keep it.
    from unittest import mock

    mid = "12345678-1234-1234-1234-123456789abc"
    path = folder / f"{mid}.json.gz"
    whole = gzip.compress(json.dumps({"players": [], "pad": list(range(300))}).encode())
    path.write_bytes(whole[:40] + b"\xff\xff\xff\xff" + whole[44:])
    check(kept_detail(mid) is None and not path.exists(), "a damaged match was left there")
    path.write_bytes(whole)
    with mock.patch.object(gzip, "open", side_effect=PermissionError("in use")):
        check(kept_detail(mid) is None and path.exists(), "a match in use was deleted")
    old_at = time.time() - 20 * 86400
    os.utime(path, (old_at, old_at))
    TOLD.clear()
    check(prune() and kept_detail(mid) is not None, "pruned before the settings came")
    TOLD.set()
    prune()
    check(not path.exists(), "kept past the setting")


def _check_limits(folder: Path) -> None:
    from concurrent.futures import ThreadPoolExecutor
    from unittest import mock

    def match(index: int) -> tuple[str, dict[str, Any]]:
        return f"{index:08x}-1234-1234-1234-123456789abc", {
            "players": [],
            "matchInfo": {"gameStartMillis": (time.time() - 100 + index) * 1000},
        }

    def files() -> list[Path]:
        return list(folder.glob("*.json.gz"))

    games = [match(i) for i in range(8)]
    for mid, md in games[:3]:
        keep_detail(mid, md)
    check(kept_detail(games[0][0]) is None, "oldest match evicted at the count limit")
    check(kept_detail(games[2][0]) == games[2][1], "newest match retained")
    with mock.patch(f"{__name__}._MAX_BYTES", max(p.stat().st_size for p in files())):
        check(prune(), "cache can be pruned to the byte limit")
        check(len(files()) == 1, "byte limit evicts a match")
    with mock.patch(f"{__name__}._MAX_BYTES", 1):
        keep_detail(*games[3])
        check(kept_detail(games[3][0]) is None, "oversized match not persisted")
    with (
        mock.patch(f"{__name__}._MAX_MATCHES", 1),
        mock.patch.object(Path, "unlink", side_effect=PermissionError("locked")),
    ):
        keep_detail(*games[3])
    check(kept_detail(games[3][0]) is None, "failed eviction prevents a new write")
    abandoned = folder / f".{games[0][0]}.123.tmp"
    abandoned.write_bytes(b"interrupted write")
    with ThreadPoolExecutor(max_workers=6) as pool:
        list(pool.map(lambda game: keep_detail(*game), games))
    check(len(files()) == 2, "concurrent writes respect the cap")
    check(not list(folder.glob("*.tmp")), "no temporary files remain")
    KEEP["days"] = 0
    prune()
    check(not list(folder.iterdir()), "disabling retention clears the cache")
    keep_detail(*games[0])
    check(not list(folder.iterdir()), "disabled retention never writes")
    KEEP["days"] = 14


def _check_known(folder: Path) -> None:
    from unittest import mock

    # Who was in a match decides, whoever's row or career it was read for.
    mid = "12345678-1234-1234-1234-123456789abc"
    began = {"gameStartMillis": time.time() * 1000}
    met = mock.patch.object(encounter_log, "regulars", return_value={"often"})
    with met, mock.patch(f"{__name__}.YOURS", {"mate"}):
        for who, name in (
            (("a", "b"), None),
            (("a", "me"), f"{mid}.json.gz"),
            (("a", "mate"), f"{mid}.json.gz"),
            (("me", "often"), mid + _MONTH_SUFFIX),
        ):
            for path in folder.iterdir():
                path.unlink()
            keep_known(mid, {"matchInfo": began, "players": [{"subject": p} for p in who]}, "me")
            check([p.name for p in folder.iterdir()] == ([name] if name else []), who)
    # A database that is locked is asked once, and your own games are still kept.
    with mock.patch.object(encounter_log, "regulars", side_effect=sqlite3.OperationalError) as log:
        check(_regulars("me") == set() and _regulars("me") == set() and log.call_count == 1)
    _REGULARS_FAILED["at"] = -RETRY_SECS


def _self_check() -> None:
    import tempfile
    from unittest import mock

    _check_slim()
    for part, most in (
        (_check_ages, 400),
        (_check_damage, 400),
        (_check_known, 400),
        (_check_limits, 2),
    ):
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch(f"{__name__}._DIR", Path(tmp)),
            mock.patch(f"{__name__}._MAX_MATCHES", most),
        ):
            part(Path(tmp))
    print("kept_matches self-check OK (slimmed, aged, damaged, and capped)")


if __name__ == "__main__":
    _self_check()
