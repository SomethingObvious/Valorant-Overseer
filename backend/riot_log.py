# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What VALORANT's own log says: the region it plays in, for which account, and its version."""

from __future__ import annotations

import os
import re
from dataclasses import dataclass
from pathlib import Path
from typing import NamedTuple

from common import console_logger

_log = console_logger("riot_client")

# The region's servers as the log names them. Every call to them carries the
# account's tokens, so only a plain label under a.pvp.net is ever taken from
# the log, and a line that reads any other way names no server.
_PD_HOST = re.compile(
    r"([a-z0-9-]+)\.a\.pvp\.net/account-xp/v1/(?:players/([0-9a-f-]{36}))?", re.IGNORECASE
)
_GLZ_HOST = re.compile(r"\bglz-([a-z0-9-]+)\.([a-z0-9-]+)\.a\.pvp\.net/", re.IGNORECASE)


class GameNotStartedError(Exception):
    """VALORANT hasn't got far enough into starting to say which region it plays in."""


class Region(NamedTuple):
    """The servers one run of VALORANT plays on, and the account it was started for."""

    began: bytes
    shard: str
    glz: tuple[str, str]
    account: str | None


@dataclass
class _Last:
    # The region last read, and how that log began. Every board makes a
    # LocalAuth, and finding the region again puts hundreds of lines through
    # two patterns, which measured as most of an idle board's work. The log
    # opens with the time VALORANT started, so a new launch is read anew.
    region: Region | None = None


_LAST = _Last()


def log_path() -> Path:
    """Return where VALORANT writes its log."""
    return Path(os.getenv("LOCALAPPDATA", "")) / r"VALORANT\Saved\Logs\ShooterGame.log"


def last_run() -> bytes:
    """Return how the log that the region was last read from began."""
    return _LAST.region.began if _LAST.region else b""


def read_region() -> Region:
    """Return the region the running VALORANT plays in."""
    pd = glz = account = None
    try:
        with log_path().open("rb") as head:
            began = head.read(64)
        if began and _LAST.region and began == _LAST.region.began:
            return _LAST.region
        with log_path().open(encoding="utf8", errors="replace") as f:
            for line in f:
                if found := _PD_HOST.search(line):
                    pd, account = found[1], found[2] or account
                elif found := _GLZ_HOST.search(line):
                    glz = (found[1], found[2])
                if pd and glz:
                    shard, glz = ("na", ("na-1", "na")) if pd == "pbe" else (pd, glz)
                    _LAST.region = Region(began, shard, glz, account)
                    return _LAST.region
    except (FileNotFoundError, PermissionError) as e:
        # VALORANT renames the last run's log as it starts.
        msg = "VALORANT hasn't written ShooterGame.log yet"
        raise GameNotStartedError(msg) from e
    msg = "could not parse region from ShooterGame.log"
    raise GameNotStartedError(msg)


def version_from_log() -> str | None:
    """Return the client version the log names, or None."""
    marker = "CI server version:"
    try:
        with log_path().open(encoding="utf8", errors="replace") as log:
            line = next((line for line in log if marker in line), "")
    except (OSError, ValueError) as e:
        _log(f"no version from ShooterGame.log ({e!r})")
        return None
    # The log leaves out a word that the version Riot goes by has.
    version = line.partition(marker)[2].strip()
    return re.sub(r"^(release-[^-]+-)(?!shipping-)", r"\1shipping-", version) or None


def _check_region(log: Path) -> None:
    from unittest import mock

    from common.check import check, refused

    log.write_text(
        "LogHttp: server glz-elsewhere.example/x.y/z\n"
        "LogHttp: GET https://pd.eu.a.pvp.net/account-xp/v1/players/me\n",
        encoding="utf8",
    )
    refused(read_region, GameNotStartedError, "half a region was taken for a whole one")
    for lost in (PermissionError("held"), FileNotFoundError("renamed")):
        moving = mock.Mock(**{"open.side_effect": lost})
        with mock.patch(f"{__name__}.log_path", return_value=moving):
            try:
                read_region()
            except (GameNotStartedError, OSError) as e:
                waits = isinstance(e, GameNotStartedError)
        check(waits, f"{lost!r} as VALORANT starts read as a failure")
    with log.open("ab") as more:
        more.write(b"LogInit: \xff\xfe\n")
        more.write(b"LogHttp: GET https://glz-eu-1.eu.a.pvp.net/session/v1/sessions/me\n")
    read = read_region()
    check((read.shard, read.glz) == ("eu", ("eu-1", "eu")), read)
    with mock.patch(f"{__name__}._PD_HOST") as searched:
        check(read_region().shard == "eu" and not searched.search.called, "read again")
    log.write_text(
        "Log file open, the next launch\n"
        "LogHttp: GET https://pd.ap.a.pvp.net/account-xp/v1/players/me\n"
        "LogHttp: GET https://glz-ap-1.ap.a.pvp.net/session/v1/sessions/me\n",
        encoding="utf8",
    )
    check(read_region().glz == ("ap-1", "ap"), "a stale region")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    from common.check import check

    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "ShooterGame.log"
        with mock.patch(f"{__name__}.log_path", return_value=log):
            _check_region(log)
            for version in ("release-11.10-9-1234567", "release-11.10-shipping-9-1234567"):
                log.write_text(f"Log: CI server version: {version}\n", encoding="utf-8")
                check(version_from_log() == "release-11.10-shipping-9-1234567", version)
    print("riot_log self-check OK")


if __name__ == "__main__":
    _self_check()
