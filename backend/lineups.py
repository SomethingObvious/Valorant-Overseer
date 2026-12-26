# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What a saved lineup is: its file, its limits, and the sites its clip can be from."""

from __future__ import annotations

import logging
import os
import re
from functools import partial
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import overseerlog
from common import jsonstore
from common.check import check, refused

LOG = overseerlog.get_logger("lineups")

ROOT = Path(__file__).resolve().parent.parent / "lineups"
SLUG = re.compile(r"^[a-z0-9][a-z0-9-]{0,80}$")
# How many characters each text can have.
TEXT_LIMITS = {"title": 120, "notes": 4000, "description": 4000}
# A pasted clip is only cut from sites people post lineups on, since anything
# else has yt-dlp and ffmpeg fetching whatever a stranger's code points at.
# These are whole hosts, because consent.youtube.com and others like it
# forward to any address they're given.
_CLIP_HOSTS = frozenset(
    {
        "youtube.com",
        "www.youtube.com",
        "m.youtube.com",
        "music.youtube.com",
        "youtu.be",
        "www.youtu.be",
        "twitch.tv",
        "www.twitch.tv",
        "m.twitch.tv",
        "go.twitch.tv",
        "clips.twitch.tv",
        "player.twitch.tv",
        "medal.tv",
        "www.medal.tv",
        "streamable.com",
        "www.streamable.com",
        "x.com",
        "www.x.com",
        "mobile.x.com",
        "twitter.com",
        "www.twitter.com",
        "m.twitter.com",
        "mobile.twitter.com",
        "tiktok.com",
        "www.tiktok.com",
        "m.tiktok.com",
        "vm.tiktok.com",
        "vt.tiktok.com",
    }
)
_VIDEO_TYPES = (".mp4", ".webm", ".mov", ".mkv", ".m4v")
_LONGEST_LINK = 2000
# urlparse and yt-dlp disagree about the host in a link with a backslash or a
# line break, a null character can't be on a command line, and half a
# surrogate pair can't be saved.
_NOT_IN_A_LINK = re.compile(r"[\s\\\x00-\x1f\x7f\ud800-\udfff]")
# Hosts of those sites that yt-dlp has no pattern for, and the one it has. It
# would otherwise need the generic extractor to be sent on.
_KNOWN_AS = {
    "www.streamable.com": "streamable.com",
    "www.youtu.be": "youtu.be",
    "tiktok.com": "www.tiktok.com",
    "m.tiktok.com": "www.tiktok.com",
}


class LineupError(Exception):
    """A lineup that can't be saved or played, said the way a player needs it."""


def slug(text: str) -> str:
    """Lowercase letters, digits and single hyphens, for a file name."""
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")[:80]


def folder_of(map_name: Any) -> Path:
    """Return the folder a map's lineups are in."""
    name = slug(str(map_name or ""))
    if not SLUG.match(name):
        msg = "A lineup needs a map."
        raise LineupError(msg)
    return ROOT / name


def at_home(path: Path, map_name: Any) -> bool:
    """Whether a file is in the folder of the map it names."""
    # A copy of a map's folder made in Explorer has the same map in its files.
    return path.parent.name.lower() == slug(str(map_name or ""))


def saved(path: Path) -> dict[str, Any] | None:
    """Return the lineup in `path`, or None when it can't be used, with the reason logged."""
    try:
        return read(path)
    except OSError as e:
        LOG.warning("left out %s, which another program has open: %r", path, e)
        return None


def read(path: Path) -> dict[str, Any] | None:
    """Return the lineup in `path`, or None when there isn't one, and raise when it is in use."""
    if path.name == "drawing.json":
        return None
    lineup = jsonstore.read_json(str(path), None)
    if (
        isinstance(lineup, dict)
        and lineup.get("id") == path.stem
        and all(isinstance(lineup.get(key), str) for key in ("map", "agent", "title"))
        and at_home(path, lineup["map"])
    ):
        return lineup
    LOG.warning("left out %s, which isn't a lineup saved here", path)
    return None


def clip_of(lineup: dict[str, Any]) -> dict[str, Any] | None:
    """Return what a lineup's clip is cut from, if it has one."""
    clip = lineup.get("clip")
    return clip if isinstance(clip, dict) and clip else None


def one_line(raw: Any) -> str:
    """Return a title without its line breaks and double spaces."""
    # A line break in it would be drawn down the whole list.
    return " ".join(str(raw or "").split())


def points(raw: Any) -> list[list[float]]:
    """Return points on the map, each rounded, or refuse them."""
    try:
        out = [[round(float(x), 4), round(float(y), 4)] for x, y in raw or []]
    except (TypeError, ValueError, OverflowError) as e:
        msg = "Those corners aren't points on the map."
        raise LineupError(msg) from e
    if any(not (0 <= v <= 1) for p in out for v in p):
        msg = "A corner is off the map."
        raise LineupError(msg)
    return out


def point(raw: Any, what: str) -> list[float] | None:
    """Return one point on the map, where `what` says what is there."""
    if raw is None:
        return None
    found = points([raw])
    if not found:
        msg = f"Where {what} isn't a point on the map."
        raise LineupError(msg)
    return found[0]


def host_of(source: str) -> str | None:
    """Return the host a link names, with any name, password, or port, or None for a path."""
    try:
        parsed = urlparse(source)
    except ValueError:
        return None
    return parsed.netloc.lower() if parsed.scheme in ("http", "https") else None


def clip_site(source: str) -> bool:
    """Whether a link is to one of the sites a pasted clip can come from."""
    source = source.strip()
    if len(source) > _LONGEST_LINK or _NOT_IN_A_LINK.search(source):
        return False
    return host_of(source) in _CLIP_HOSTS


def _near_clip_site(source: str) -> bool:
    try:
        parsed = urlparse(source)
        host = (parsed.hostname or "").strip(".")
    except ValueError:
        return True
    # A site's own media server sends the file and nothing else. Only the path
    # counts, since a link that forwards can have any ending after its ?.
    if parsed.netloc.lower() == host and parsed.path.lower().endswith(_VIDEO_TYPES):
        return False
    return any(f".{host}".endswith(f".{site}") for site in _CLIP_HOSTS)


def video_link(source: str) -> tuple[str, bool]:
    """Return a link as yt-dlp knows it, and whether it is a clip site's, or refuse a lookalike."""
    source = source.strip()
    if clip_site(source):
        host = host_of(source) or ""
        return urlparse(source)._replace(netloc=_KNOWN_AS.get(host, host)).geturl(), True
    if _NOT_IN_A_LINK.search(source) or _near_clip_site(source):
        # One pasted before the hosts were matched whole can still be stored.
        msg = "That link isn't to a video. Copy it again from the video's own page."
        raise LineupError(msg)
    return source, False


def _check_locked(path: Path) -> None:
    """Lock a lineup's bytes the way a sync tool can, with deletes and renames still allowed."""
    import _winapi
    import msvcrt
    from unittest import mock

    path.write_text("{}", encoding="utf-8")
    access, share = _winapi.GENERIC_READ | _winapi.GENERIC_WRITE, 0x1 | 0x2 | 0x4
    handle = _winapi.CreateFile(str(path), access, share, 0, _winapi.OPEN_EXISTING, 0, 0)
    with os.fdopen(msvcrt.open_osfhandle(handle, 0), "r+b") as held:
        lock = partial(msvcrt.locking, held.fileno())
        lock(msvcrt.LK_NBLCK, 2)
        with mock.patch("common.jsonstore.time.sleep"):
            refused(lambda: read(path), PermissionError, "a locked lineup was read as damaged")
            let_go = mock.patch(
                "common.jsonstore._locked", side_effect=lambda _: lock(msvcrt.LK_UNLCK, 2)
            )
            with let_go:
                check(read(path) is None)
        check(list(path.parent.iterdir()) == [path], "a locked lineup was set aside")


def _check_unopened(path: Path) -> None:
    """Read files that Windows won't open, that nest too deep, and that can't be set aside."""
    from unittest import mock

    # As for one that OneDrive hasn't downloaded.
    with mock.patch.object(Path, "open", side_effect=OSError(22, "Invalid argument")):
        refused(lambda: read(path), OSError, "a file that wouldn't open was read as empty")
    check(path.exists(), "a file that wouldn't open was set aside")
    path.write_text("[" * 100_000, encoding="utf-8")
    with mock.patch.object(Path, "rename", side_effect=OSError(22, "Invalid argument")):
        refused(lambda: read(path), OSError, "a damaged file that stayed can be saved over")
    check(read(path) is None and not path.exists(), "a file that nests too deep stayed")


def _check_interrupted(folder: Path) -> None:
    """Save beside the temporary files of saves that never finished."""
    old, new, other = (folder / name for name in (".kept-a.tmp", ".kept-b.tmp", "kept.tmp"))
    for file in (old, new, other):
        file.write_bytes(b"x")
    os.utime(old, (1000, 1000))
    os.utime(other, (1000, 1000))
    check(jsonstore.write_atomic(str(folder / "kept.json"), 1, prefix=".kept-"))
    check(not old.exists(), "what an interrupted save left stayed")
    check(new.exists() and other.exists(), "a file that another save may be writing was deleted")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    with tempfile.TemporaryDirectory() as tmp:
        _check_locked(Path(tmp) / "locked.json")
        _check_unopened(Path(tmp) / "locked.json")
        _check_interrupted(Path(tmp))

    # Two of the ways a link names the only site allowed, then the ways one
    # looks like it does and goes somewhere else.
    with mock.patch(f"{__name__}._CLIP_HOSTS", frozenset({"localhost"})):
        for link in ("https://localhost/watch?v=x&t=5", "HTTPS://LocalHost/x"):
            check(clip_site(link), link)
        for link in (
            "https://127.0.0.1/m?continue=http://localhost/",
            "http://127.0.0.1\\.localhost/x",
            "http://127.0.0.1\\@localhost/x",
            "https://localhost@127.0.0.1/x",
            "https://localhost:8080/x",
            "https://localhost\t/x",
            "https://localhost/x\x00",
            "https://localhost/\ud800",
            "https://localhost/" + "x" * _LONGEST_LINK,
            "ftp://localhost/x",
            "//localhost/x",
        ):
            check(not clip_site(link), link)
    check(set(_KNOWN_AS) | set(_KNOWN_AS.values()) <= _CLIP_HOSTS)
    with mock.patch(f"{__name__}._CLIP_HOSTS", frozenset({"0.0.1"})):
        check(not clip_site("https://127.0.0.1/x"), "a site's name at the end isn't the site")
    print("lineups self-check OK (links to a clip site, lookalikes, files that won't open)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
