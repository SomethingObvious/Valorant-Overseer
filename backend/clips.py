# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Gets a clip's video from a link or this PC, and cuts the clip out of it."""

from __future__ import annotations

import contextlib
import hashlib
import logging
import os
import re
import subprocess
import threading
import time
from functools import partial
from pathlib import Path
from typing import Any

import clip_tools
from common.check import check, refused

import lineups
from lineups import LineupError

# Seconds kept on each side of a download, and the longest a clip can be.
_PAD = 5.0
LONGEST = 90.0
# The best stream up to 1080p, counted on its short side so a short comes at
# its full 1080x1920. Past that the window's frames are no sharper, and 4K
# only makes the download and the decode slower.
_BEST = "bv*[height<=1920][width<=1920]+ba/b[height<=1920][width<=1920]/b"
_CACHE_DAYS = 1
DOWNLOAD_SECS = 600.0
# yt-dlp matches these against its extractors' whole names, whatever their case.
_CLIP_EXTRACTORS = (
    r"youtube.*,twitch:.*,medaltv,streamable,twitter.*,-twitter:shortener,(vm\.)?tiktok.*"
)
# One lock for each file being downloaded, and the lock for the list of them.
_DOWNLOADING: dict[Path, threading.Lock] = {}
_DOWNLOADS = threading.Lock()
_LENGTHS: dict[str, float] = {}


def _seconds(text: Any) -> float:
    """Return a time as seconds, from 75, "75.5", "1:15" or "1:01:15"."""
    raw = str(text if text is not None else "").strip()
    if not re.fullmatch(r"\d+(?::\d{1,2}){0,2}(?:\.\d+)?", raw):
        msg = f"{raw or 'An empty time'} isn't a time. Write it like 1:15 or 75."
        raise LineupError(msg)
    total = 0.0
    for part in raw.split(":"):
        total = total * 60 + float(part)
    return total


def prune_cache(now: float | None = None) -> int:
    """Delete cached downloads more than a day old, and say how many went."""
    cutoff = (now or time.time()) - _CACHE_DAYS * 86400
    gone = 0
    # Everything, as a download that failed leaves its .part and .webm files.
    for path in (lineups.ROOT / ".cache").glob("*"):
        try:
            if path.stat().st_mtime < cutoff:
                path.unlink()
                gone += 1
        except OSError:
            continue
    return gone


def _key(source: str) -> str:
    return hashlib.sha256(source.encode("utf-8")).hexdigest()[:12]


def _cached(source: str, start: float, end: float) -> tuple[Path, float] | None:
    key = _key(source)
    for path in (lineups.ROOT / ".cache").glob(f"{key}-hd-*.mp4"):
        found = re.fullmatch(rf"{key}-hd-(\d+)-(\d+)", path.stem)
        if found:
            begins, ends = int(found.group(1)) / 10, int(found.group(2)) / 10
            if begins <= start and end <= ends:
                return path, begins
    return None


def _fetch(
    source: str, start: float, end: float, limit: float = DOWNLOAD_SECS
) -> tuple[Path, float]:
    # The video to cut from, and the time in it where its first frame sits.
    source = source.strip()
    if cuttable(source):
        return Path(source), 0.0
    whole = watched(source)
    if whole.exists():
        return whole, 0.0
    hit = _cached(source, start, end)
    if hit:
        return hit
    # To a tenth, which is how the file's name has them for the next cut.
    begins, ends = round(max(0.0, start - _PAD), 1), round(end + _PAD, 1)
    out = lineups.ROOT / ".cache" / f"{_key(source)}-hd-{round(begins * 10)}-{round(ends * 10)}.mp4"
    sections = ["--download-sections", f"*{begins:.2f}-{ends:.2f}", "--force-keyframes-at-cuts"]
    _download(source, out, min(limit, DOWNLOAD_SECS), sections)
    return out, begins


def _download(source: str, out: Path, timeout: float, extra: list[str]) -> None:
    # The editor can be closed and opened again mid-download, and two yt-dlps
    # on one file trip over each other's .part.
    with _DOWNLOADS:
        lock = _DOWNLOADING.setdefault(out, threading.Lock())
    with lock:
        if not out.exists():
            _download_now(source, out, timeout, extra)


def _download_now(source: str, out: Path, timeout: float, extra: list[str]) -> None:
    out.parent.mkdir(parents=True, exist_ok=True)
    command = _ytdlp(
        source,
        "--no-progress",
        # One that is still on would be recorded until the time limit.
        "--match-filters",
        "!is_live",
        "--ffmpeg-location",
        str(Path(clip_tools.tool("ffmpeg")).parent),
        "-f",
        _BEST,
        "--merge-output-format",
        "mp4",
        *extra,
        "-o",
        str(out),
    )
    done = clip_tools.run(command, timeout)
    if done.returncode == 0 and not out.exists():
        msg = "There's no finished video at that link. A live stream can be used once it has ended."
        raise LineupError(msg)
    if done.returncode != 0:
        # Sites change faster than yt-dlp does, so an old copy is the usual cause.
        msg = (
            f"yt-dlp couldn't download that video: {clip_tools.last_line(done.stderr)}. "
            "If this keeps happening, yt-dlp is probably out of date, and Update Clip Tools "
            "in the window's settings updates it."
        )
        raise LineupError(msg)


def _ytdlp(source: str, *options: str) -> list[str]:
    link, known = lineups.video_link(source)
    # The player's own yt-dlp settings are for their own downloads. Their -x
    # would leave only the sound.
    command = [clip_tools.tool("ytdlp"), "--ignore-config", "--quiet", "--no-warnings"]
    # --no-playlist only covers a video inside a playlist. A link to a channel
    # still walks all of it.
    command += ["--no-playlist", "--playlist-items", "1"]
    if known:
        # Only the clip sites' own extractors. The generic one follows a page to
        # any address it names, and a post on X can link to a page that another
        # one picks up. Only a link the player typed for another site needs them.
        command += ["--use-extractors", _CLIP_EXTRACTORS]
    return [*command, *options, "--", link]


def _local(source: str) -> bool:
    if lineups.host_of(source):
        return False
    if not Path(source).is_file():
        msg = "Paste a link to the video, or the path of a video file on this PC."
        raise LineupError(msg)
    return True


def cuttable(source: str) -> bool:
    """Whether a video is on this PC, once the tools for its clip are known to be here."""
    clip_tools.tool("ffmpeg")
    if _local(source):
        return True
    clip_tools.tool("ytdlp")
    return False


def _clock(at: float) -> str:
    minutes, rest = divmod(round(at), 60)
    return f"{minutes}:{rest:02}"


def length(source: Any) -> float:
    """How long a video is in seconds."""
    source = str(source or "").strip()
    if source in _LENGTHS:
        return _LENGTHS[source]
    # A recording can be saved again under the same name, so only a link's
    # length is kept.
    local = _local(source)
    if local:
        probe = clip_tools.which("ffprobe") or str(
            Path(clip_tools.tool("ffmpeg")).with_name("ffprobe.exe")
        )
        command = [probe, "-v", "error", "-show_entries", "format=duration"]
        done = clip_tools.run([*command, "-of", "default=nw=1:nk=1", str(Path(source))], 30)
    else:
        command = _ytdlp(source, "--skip-download", "--print", "duration")
        done = clip_tools.run(command, 60)
    try:
        found = float((done.stdout or "").strip().splitlines()[0])
    except (IndexError, ValueError) as e:
        said = clip_tools.last_line(done.stderr, "no length given")
        msg = f"Couldn't tell how long that video is: {said}"
        raise LineupError(msg) from e
    if not local:
        _LENGTHS[source] = found
    return found


def trim(clip: dict[str, Any]) -> tuple[float, float, int]:
    """Return where a clip starts and ends in its video, and its volume, or refuse them."""
    given = str(clip.get("from") or "").strip()
    start = _seconds(given) if given else 0.0
    given = str(clip.get("to") or "").strip()
    end = _seconds(given) if given else length(clip.get("source"))
    # Rounded, since 128.3 less 38.3 comes to a hair over 90.
    runs = round(end - start, 3)
    if not given and runs > LONGEST:
        msg = (
            f"That video runs {_clock(end)}. Drag the trim bar or write the times "
            f"to keep {round(LONGEST)} seconds of it or less."
        )
        raise LineupError(msg)
    if end <= start:
        msg = "The clip has to end after it starts."
        raise LineupError(msg)
    if runs > LONGEST:
        msg = f"Keep a clip under {round(LONGEST)} seconds. It's a throw, not the video."
        raise LineupError(msg)
    raw = clip.get("volume")
    try:
        volume = 100 if raw is None else round(float(raw))
    except (TypeError, ValueError, OverflowError) as e:
        msg = "The volume is a percentage, like 60."
        raise LineupError(msg) from e
    return start, end, max(0, min(200, volume))


def cut(
    clip: dict[str, Any], out: Path, *, small: bool = False, limit: float = DOWNLOAD_SECS
) -> None:
    """Cuts `clip` from its source into `out`, at its volume, and at 720p when `small`."""
    start, end, volume = trim(clip)
    source, begins = _fetch(str(clip.get("source") or ""), start, end, limit)
    sound = (
        ["-af", f"volume={volume / 100:.2f}", "-c:a", "aac", "-b:a", "128k"] if volume else ["-an"]
    )
    # On a slow PC the short side stops at 720, which takes about a quarter
    # less of a graphics chip the game shares to play.
    fit = "scale=w='if(gte(iw,ih),-2,min(iw,720))':h='if(gte(iw,ih),min(ih,720),-2)',"
    command = [
        clip_tools.tool("ffmpeg"),
        "-y",
        "-v",
        "error",
        # Times past the end otherwise make a file with no frames, reported as
        # a success.
        "-abort_on",
        "empty_output",
        "-ss",
        f"{start - begins:.3f}",
        "-i",
        str(source),
        "-t",
        f"{end - start:.3f}",
        # The source's own size and close to its quality, since the point of
        # the clip is seeing exactly where the crosshair sits.
        "-c:v",
        "libx264",
        # veryfast cuts a 7 second 1080p clip in about 2 seconds, half what fast
        # took, and at this quality its file comes out smaller too.
        "-preset",
        "veryfast",
        "-crf",
        "17",
        # 8-bit 4:2:0, since a 10-bit or 4:4:4 source cut as it is plays in
        # neither Windows' engine nor a GPU's decoder.
        "-pix_fmt",
        "yuv420p",
        # The encoder takes only even sides, and a recorded region can have odd
        # ones.
        "-vf",
        f"{fit if small else ''}crop=trunc(iw/2)*2:trunc(ih/2)*2",
        # The window shows 30 frames a second, so a 60 fps clip only doubles
        # what it decodes. Slowed to a quarter, it shows 7.5 a second.
        "-fpsmax",
        "30",
        *sound,
        "-movflags",
        "+faststart",
        str(out),
    ]
    done = clip_tools.run(command, 300)
    if done.returncode != 0 or not out.exists():
        said = done.stderr or ""
        msg = (
            "The video has nothing at those times. Check where the clip starts and ends."
            if "Output file is empty" in said
            else f"ffmpeg couldn't cut the clip: {clip_tools.last_line(said)}"
        )
        raise LineupError(msg)


def watch(source: Any) -> dict[str, str]:
    """Return a file the window can play."""
    source = str(source or "").strip()
    if _local(source):
        return {"source": source, "file": str(Path(source).resolve())}
    # The whole video at up to 1080p, so an hour-long one is a few GB. A
    # window around the trim would do if long sources turn up.
    out = watched(source)
    if not out.exists():
        _download(source, out, 900, [])
    with contextlib.suppress(OSError):
        # A touch would make an empty one of a copy that a cut has just deleted.
        os.utime(out)
    return {"source": source, "file": str(out)}


def watched(source: str) -> Path:
    """Return where the copy of a link that the window plays is kept."""
    return lineups.ROOT / ".cache" / f"{_key(source)}-watch-hd.mp4"


def _check_times() -> None:
    from unittest import mock

    check((_seconds("75"), _seconds("1:15"), _seconds("1:01:15.5")) == (75, 75, 3675.5))
    for bad in ("", "-3", "1:75x", "abc"):
        refused(partial(_seconds, bad), LineupError, bad)
    with mock.patch(f"{__name__}.length", return_value=12.5):
        check(trim({"source": "short.mp4", "from": "", "to": None}) == (0.0, 12.5, 100))
        check(trim({"source": "short.mp4", "from": "0:02.5"})[:2] == (2.5, 12.5))
    with mock.patch(f"{__name__}.length", return_value=151.0):
        said = refused(lambda: trim({"source": "long.mp4"}), LineupError)
    check("2:31" in said, f"a whole video past the limit said {said!r}")
    check(trim({"source": "s", "from": "0:38.3", "to": "2:08.3"})[:2] == (38.3, 128.3))


def _check_links() -> None:
    from unittest import mock

    with (
        mock.patch("lineups._CLIP_HOSTS", frozenset({"localhost"})),
        mock.patch("clip_tools.tool", side_effect=lambda name: name),
    ):
        shared, typed = _ytdlp("https://localhost/x"), _ytdlp("https://127.0.0.1/v.mp4")
        for near in ("http://127.0.0.1\\.localhost/x", "https://localhost:8080/x"):
            refused(partial(_ytdlp, near), LineupError, near)
        with mock.patch("lineups._KNOWN_AS", {"localhost": "127.0.0.1"}):
            check(_ytdlp("https://localhost/x?a=1")[-1] == "https://127.0.0.1/x?a=1")
    with (
        mock.patch("lineups._CLIP_HOSTS", frozenset({"0.0.1"})),
        mock.patch("clip_tools.tool", side_effect=lambda name: name),
    ):
        for near in ("https://127.0.0.1/x", "https://127.0.0.1/x?to=/v.mp4"):
            refused(partial(_ytdlp, near), LineupError, near)
        check(_ytdlp("https://127.0.0.1/v.mp4")[-1].endswith("v.mp4"), "a site's own file")
    climbing = "HTTPS://localhost/" + "../" * 12 + "Windows/win.ini"
    check(not _local(climbing), "a link that climbs was taken for a file")
    check(shared[1] == typed[1] == "--ignore-config", "the player's own settings come last")
    check(_CLIP_EXTRACTORS in shared and "--use-extractors" not in typed, (shared, typed))
    names = _CLIP_EXTRACTORS.split(",")
    used = [n for n in names if not n.startswith("-")]
    for name in ("youtube", "YoutubeYtBe", "twitch:clips", "MedalTV", "Streamable", "vm.tiktok"):
        check(any(re.fullmatch(n, name, re.IGNORECASE) for n in used), name)
    for name in ("generic", "Mediasite", "web.archive:youtube"):
        check(not any(re.fullmatch(n, name, re.IGNORECASE) for n in used), name)
    check("-twitter:shortener" in names)
    check(all(c[c.index("--playlist-items") + 1] == "1" for c in (shared, typed)))


def _check_cache() -> None:
    cache = lineups.ROOT / ".cache"
    cache.mkdir(parents=True, exist_ok=True)
    fresh, stale = cache / "fresh.mp4", cache / "stale.mp4"
    fresh.write_bytes(b"x")
    stale.write_bytes(b"x")
    os.utime(stale, (time.time() - 3 * 86400, time.time() - 3 * 86400))
    broken = cache / "stale.f399.mp4.part"
    broken.write_bytes(b"x")
    os.utime(broken, (time.time() - 3 * 86400, time.time() - 3 * 86400))
    check(prune_cache() == 2 and fresh.exists() and not stale.exists())
    fresh.unlink()


def _check_lengths(tmp: Path) -> None:
    from unittest import mock

    ran: list[list[str]] = []

    def fake_run(command: list[str], _timeout: int) -> subprocess.CompletedProcess[str]:
        ran.append(command)
        return subprocess.CompletedProcess(command, 0, "30.0\n", "")

    recording = tmp / "clip.mp4"
    recording.write_bytes(b"x")
    link = "https://localhost/v"
    with mock.patch("clip_tools.run", side_effect=fake_run):
        for source in (str(recording), str(recording), link, link):
            check(length(source) == 30.0)
    check(len(ran) == 3, "a recording's length was kept, or a link's wasn't")


def _check_downloads() -> None:
    from unittest import mock

    fetched: list[list[str]] = []

    def fake_fetch(command: list[str], _timeout: int) -> subprocess.CompletedProcess[str]:
        fetched.append(command)
        Path(command[command.index("-o") + 1]).write_bytes(b"x")
        return subprocess.CompletedProcess(command, 0, "", "")

    with mock.patch("clip_tools.run", side_effect=fake_fetch):
        link = "https://localhost/v?id=2"
        copy, cached = watch(link)["file"], watch(link)["file"]
        check(copy == cached == str(lineups.ROOT / ".cache" / f"{_key(link)}-watch-hd.mp4"))
        check(len(fetched) == 1, fetched)
        check(fetched[0][-2:] == ["--", link], fetched)
        mine = lineups.ROOT / "mine.mp4"
        mine.write_bytes(b"x")
        check(watch(str(mine)) == {"source": str(mine), "file": str(mine.resolve())})
        check(len(fetched) == 1, "a file on this PC was downloaded")
        check(_fetch(link, 3, 9) == (Path(copy), 0.0))
        check(len(fetched) == 1, "saving downloaded the clip again")
        Path(copy).unlink()
        with mock.patch.object(Path, "exists", return_value=True):
            watch(link)
        check(not Path(copy).is_file(), "a copy deleted meanwhile came back empty")
        hundredth = "https://localhost/v?id=3"
        asked_for = _fetch(hundredth, 61.05, 68)
        check(asked_for == _fetch(hundredth, 61.05, 68), "one download had two starts")
        for bad in ("file:///C:/Windows/win.ini", "-o evil", "javascript:alert(1)"):
            refused(partial(_fetch, bad, 1, 2), LineupError, bad)


def _self_check() -> None:
    import tempfile
    from unittest import mock

    _check_times()
    _check_links()
    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch("lineups.ROOT", Path(tmp)),
        mock.patch("clip_tools.shutil.which", side_effect=lambda exe: f"C:/tools/{exe}"),
    ):
        _check_cache()
        _check_lengths(Path(tmp))
        _check_downloads()
    print("clips self-check OK (times, links, cache, lengths, download window, watch)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
