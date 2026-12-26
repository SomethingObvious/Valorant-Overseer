# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Saves, changes, and deletes lineups, each with its clip and pictures."""

from __future__ import annotations

import contextlib
import json
import logging
import math
import os
import secrets
import shutil
import subprocess
import time
from functools import partial
from pathlib import Path
from typing import TYPE_CHECKING, Any, NamedTuple

import atlas
import clip_queue
import clip_tools
import clips
import drawings
import lineup_files
import overseerlog
from common import jsonstore
from common.check import check, present, refused

import lineups
from lineups import LineupError

if TYPE_CHECKING:
    from collections.abc import Iterator

LOG = overseerlog.get_logger("lineups")

_MOST_PICTURES = 8
_PICTURE_TYPES = (".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif")
_PICTURE_WIDTH = 1600
_PICTURE_HEIGHT = 8000
_HELD = "This lineup's file won't open. Close any program that has it open, and try again."


class UnwrittenError(LineupError):
    """A lineup that the drive or another program kept from being saved."""


def overview() -> dict[str, Any]:
    """Everything the Lineups screen draws from."""
    return {
        "maps": atlas.maps(),
        "agents": atlas.agents(),
        "lineups": listing(),
        "drawings": drawings.listing(),
        "tools": clip_tools.tools(),
    }


def listing() -> list[dict[str, Any]]:
    """Every saved lineup, with its clip's path when the clip is there."""
    out = []
    for path in sorted(lineups.ROOT.glob("*/*.json")):
        lineup = lineups.saved(path)
        if lineup is None:
            continue
        clip_queue.resume_held(path)
        try:
            out.append(_shown(lineup, path))
        except Exception as e:
            LOG.warning("left out %s, which couldn't be read: %r", path, e)
    return out


def _pictures_of(lineup: dict[str, Any]) -> list[str]:
    names = lineup.get("images")
    return [n for n in names if isinstance(n, str)] if isinstance(names, list) else []


def _times_cut(start: Any, end: Any) -> dict[str, float] | None:
    if isinstance(start, (int, float)) and isinstance(end, (int, float)):
        return {"cutFrom": start, "cutTo": end}
    return None


def _shown(lineup: dict[str, Any], path: Path) -> dict[str, Any]:
    shown = dict(lineup)
    cut_at = shown.pop("cut", None)
    clip = lineups.clip_of(shown)
    shown.pop("clip", None)
    if clip:
        shown["clip"] = clip
    video, failed = path.with_suffix(".mp4"), path.with_suffix(".failed")
    landed = video.exists() and not failed.exists()
    cut = clip_queue.CUTS.get(path)
    if cut and not cut.done() and not landed:
        # A clip with neither file is one the window waits for, and a player
        # on the old one would keep the new one from taking its place. One that
        # is in place already has nothing coming that replaces it.
        clip = None
    if clip and video.exists():
        clip = shown["clip"] = {**clip, "file": str(video)}
    if clip and failed.exists():
        with contextlib.suppress(OSError):
            why = failed.read_text(encoding="utf-8", errors="replace").strip()
            clip = shown["clip"] = {**clip, "failed": why[:400] or "no reason given"}
        # The video there is the one from before, at the times it had.
        if "file" in clip and isinstance(cut_at, dict):
            clip.update(_times_cut(cut_at.get("cutFrom"), cut_at.get("cutTo")) or {})
    shown["images"] = [str(path.parent / name) for name in _pictures_of(lineup)]
    shown["saved"] = path.stat().st_mtime
    return shown


def _fits(lineup: dict[str, Any], old: dict[str, Any]) -> None:
    # What is saved already stays as it is, since older versions had no limit.
    for key, most in lineups.TEXT_LIMITS.items():
        length_of = len(lineup[key] or "")
        was = lineups.one_line(old.get(key)) if key == "title" else old.get(key)
        if length_of > most and lineup[key] != was:
            msg = f"The {key} can be {most:,} characters at most, and this is {length_of:,}."
            raise LineupError(msg)


def _convert(picture: Path, out: Path) -> None:
    ffmpeg = clip_tools.which("ffmpeg")
    if ffmpeg:
        command = [
            ffmpeg,
            "-y",
            "-v",
            "error",
            "-i",
            # A %d in the name would stand for a number, except after a last dot.
            # Windows drops that dot, so ffmpeg opens the same file.
            f"{picture}.",
            "-frames:v",
            "1",
            "-vf",
            (
                f"scale='min({_PICTURE_WIDTH},iw)':'min({_PICTURE_HEIGHT},ih)'"
                ":force_original_aspect_ratio=decrease"
            ),
            "-update",
            "1",
            str(out),
        ]
        done = clip_tools.run(command, 60)
        if done.returncode != 0 or not out.exists():
            msg = f"ffmpeg couldn't read the picture {picture.name}."
            raise LineupError(msg)
    elif picture.suffix.lower() == ".png":
        shutil.copyfile(picture, out)
    else:
        msg = "ffmpeg isn't installed, so only PNG pictures can be added."
        raise LineupError(msg)


def _pictures(
    raw: Any, folder: Path, lineup_id: str, kept: list[str], made: list[Path]
) -> list[str]:
    # Return the lineup's pictures by file name, with each file this adds put in `made`.
    names: list[str] = []
    for entry in raw[:_MOST_PICTURES] if isinstance(raw, list) else []:
        path = Path(str(entry or "").strip())
        # One that is missing is kept, since a sync tool can still bring it.
        if path.name in kept and (path.parent == folder or not path.is_file()):
            names.append(path.name)
            continue
        if not path.is_file() or path.suffix.lower() not in _PICTURE_TYPES:
            msg = f"Couldn't find a picture at {path}. Use a PNG or JPEG file on this PC."
            raise LineupError(msg)
        out = folder / f"{lineup_id}-pic-{secrets.token_hex(3)}.png"
        made.append(out)
        folder.mkdir(parents=True, exist_ok=True)
        _convert(path, out)
        jsonstore.patiently(partial(clip_queue.flush, out))
        names.append(out.name)
    return names


def save(raw: Any, clip: Any = None, *, small: bool = False) -> dict[str, Any]:
    """Save a lineup, and cut the clip that comes with it after, at 720p when `small`."""
    if not isinstance(raw, dict):
        msg = "That lineup is empty."
        raise LineupError(msg)
    folder = lineups.folder_of(raw.get("map"))
    title = lineups.one_line(raw.get("title"))
    agent = str(raw.get("agent") or "").strip()
    if not title or not agent:
        msg = "A lineup needs a title and an agent."
        raise LineupError(msg)
    lineup_id = str(raw.get("id") or "")
    if not lineups.SLUG.match(lineup_id):
        lineup_id = f"{lineups.slug(agent)[:20]}-{lineups.slug(title)[:40]}-{secrets.token_hex(8)}"
    side = raw.get("side") if raw.get("side") in ("attack", "defense") else None
    lineup: dict[str, Any] = {
        "id": lineup_id,
        "map": str(raw["map"]),
        "agent": agent,
        "ability": str(raw.get("ability") or "") or None,
        "side": side,
        "site": raw.get("site") if raw.get("site") in ("A", "B", "C") else None,
        "title": title,
        "notes": str(raw.get("notes") or "").strip() or None,
        "description": str(raw.get("description") or "").strip() or None,
        "stand": lineups.point(raw.get("stand"), "you stand"),
        "land": lineups.point(raw.get("land"), "it lands"),
        "points": lineups.points(raw.get("points"))[:8],
    }
    path = folder / f"{lineup_id}.json"
    # A null clip is one the window didn't touch, and only a clip without a
    # source asks for it to go.
    wanted = None
    if isinstance(clip, dict) and str(clip.get("source") or "").strip():
        start, end, volume = clips.trim(clip)
        wanted = {"source": str(clip["source"]).strip(), "from": start, "to": end, "volume": volume}
    dropped = isinstance(clip, dict) and wanted is None
    with lineup_files.MOVING:
        return _write(path, lineup, raw.get("images"), wanted, dropped=dropped, small=small)


def _as_stored(wanted: dict[str, Any], old: dict[str, Any] | None) -> dict[str, Any]:
    # The window shows times to a tenth and sends those back.
    if old is None or wanted["source"] != old.get("source"):
        return wanted
    out = dict(wanted)
    for key in ("from", "to"):
        had = old.get(key)
        # Half a tenth goes up, as it does in the window.
        if isinstance(had, (int, float)) and math.floor(had * 10 + 0.5) / 10 == out[key]:
            out[key] = had
    return out if round(out["to"] - out["from"], 3) <= clips.LONGEST else wanted


def _before(path: Path, *, touched: bool) -> dict[str, Any]:
    """Return the lineup that a save replaces, or refuse to when its clip would be lost."""
    files = (path, path.with_suffix(".mp4"), lineup_files.aside_of(path))
    known = any(file.exists() for file in files)
    try:
        kept = jsonstore.read_json(str(path), None)
    except OSError as e:
        raise LineupError(_HELD) from e
    if known and kept is None and not touched:
        # The form leaves out a clip that wasn't touched, and with nothing to
        # take it from, the lineup would lose it.
        aside = any(path.parent.glob(f"{path.name}.unreadable-*"))
        msg = (
            f"This lineup's file was damaged{', and is kept as .unreadable' if aside else ''}. "
            "Check the lineup's clip, then save it again."
        )
        raise LineupError(msg)
    return kept if isinstance(kept, dict) else {}


def _cut_from(old: dict[str, Any], *, landed: bool) -> Any:
    # A video with no failure beside it was cut from the clip saved with it. Any
    # other is from before that, and so is what is kept about it.
    clip = lineups.clip_of(old)
    if not landed or not clip:
        return old.get("cut")
    times = _times_cut(clip.get("from"), clip.get("to"))
    return times and {**times, **{k: clip.get(k) for k in ("source", "volume")}}


def _set_back(path: Path, wanted: dict[str, Any], before: Any) -> dict[str, Any] | None:
    # The clip the old video was cut from, when that is the one wanted again.
    # The video is still here, and can be gone from the web.
    if not isinstance(before, dict):
        return None
    had = {k: before.get(k) for k in ("source", "volume")}
    had |= {"from": before.get("cutFrom"), "to": before.get("cutTo")}
    here = path.with_suffix(".mp4").exists() or lineup_files.aside_of(path).exists()
    return had if here and _as_stored(wanted, had) == had else None


def _refuse_own(video: Path, source: str) -> None:
    if clips.cuttable(source) and video.exists() and video.samefile(source):
        msg = (
            "That video is this lineup's own clip, which the new one replaces. "
            "Copy it somewhere else first, and use the copy."
        )
        raise LineupError(msg)


class _Change(NamedTuple):
    """What a save does to a lineup's clip."""

    # What goes in the lineup's file.
    fields: dict[str, Any]
    # The clip to cut, if there is one.
    later: dict[str, Any] | None
    # The clip whose video is put back in place of cutting it again.
    back: dict[str, Any] | None


def _change(
    path: Path, old: dict[str, Any], wanted: dict[str, Any] | None, *, dropped: bool, small: bool
) -> _Change:
    video, failed = path.with_suffix(".mp4"), path.with_suffix(".failed")
    old_clip = lineups.clip_of(old)
    landed = video.exists() and not failed.exists()
    before = _cut_from(old, landed=landed)
    back = _set_back(path, wanted, before) if wanted and not landed else None
    fields: dict[str, Any] = {}
    later = None
    if back:
        fields["clip"] = back
    elif wanted:
        wanted = _as_stored(wanted, old_clip)
        if wanted != old_clip:
            _refuse_own(video, str(wanted["source"]))
        if wanted != old_clip or failed.exists() or not video.exists():
            later = wanted
        fields["clip"] = wanted
    elif old.get("clip") and not dropped:
        fields["clip"] = old["clip"]
        later = old_clip if failed.exists() else None
    if before and "clip" in fields and not back and (later or not landed):
        fields["cut"] = before
    if small if later else old.get("small"):
        fields["small"] = True
    return _Change(fields, later, back)


def _write(
    path: Path,
    lineup: dict[str, Any],
    images: Any,
    wanted: dict[str, Any] | None,
    *,
    dropped: bool,
    small: bool,
) -> dict[str, Any]:
    folder = path.parent
    old = _before(path, touched=bool(wanted) or dropped)
    _fits(lineup, old)
    fields, later, back = _change(path, old, wanted, dropped=dropped, small=small)
    lineup |= fields
    if old and not lineups.clip_of(old):
        # A clip that was taken off, and couldn't be deleted then.
        lineup_files.gone(lineup_files.aside_of(path), owner=path)
    old_pictures = _pictures_of(old)
    made: list[Path] = []
    try:
        # Before the clip moves, since a launch cuts one it finds aside again.
        lineup["images"] = _pictures(images, folder, lineup["id"], old_pictures, made)
        with lineup_files.replacing(path, moving=bool(later) or dropped):
            _store(path, lineup)
    except Exception:
        lineup_files.gone(*made, owner=path)
        raise
    unused = set(old_pictures) - set(lineup["images"])
    dropped_pictures = [
        folder / name
        for name in unused
        if Path(name).name == name and Path(name).suffix.lower() in _PICTURE_TYPES
    ]
    lineup_files.gone(*dropped_pictures, owner=path)
    if back:
        lineup_files.put_back(path)
        later = None if path.with_suffix(".mp4").exists() else back
    if later or dropped or back:
        lineup_files.gone(path.with_suffix(".failed"))
    if dropped:
        lineup_files.gone(lineup_files.aside_of(path), owner=path)
    if later:
        clip_queue.cut_later(path, later, small=small)
    return _shown(lineup, path)


def _store(path: Path, lineup: dict[str, Any]) -> None:
    if not jsonstore.write_atomic(str(path), lineup, prefix=".lineup-"):
        msg = f"Couldn't write {path}."
        raise UnwrittenError(msg)


def delete(map_name: Any, lineup_id: Any) -> dict[str, Any]:
    """Remove a lineup, its clip and its pictures."""
    folder = lineups.folder_of(map_name)
    name = str(lineup_id or "")
    if not lineups.SLUG.match(name):
        msg = "That lineup doesn't exist."
        raise LineupError(msg)
    path = folder / f"{name}.json"
    video = path.with_suffix(".mp4")
    with lineup_files.MOVING:
        pictures = list(folder.glob(f"{name}-pic-*.png"))
        with lineup_files.replacing(path, moving=True):
            try:
                jsonstore.patiently(partial(path.unlink, missing_ok=True))
            except PermissionError as e:
                raise LineupError(_HELD) from e
        lineup_files.delete_left()
        left = (
            lineup_files.aside_of(path),
            lineup_files.part_of(video),
            path.with_suffix(".failed"),
        )
        lineup_files.gone(*left, *pictures, owner=path)
    return {"deleted": name}


def confirm(map_name: Any, lineup_id: Any) -> dict[str, Any]:
    """Mark a lineup as checked since its map last changed."""
    path = lineups.folder_of(map_name) / f"{lineup_id}.json"
    try:
        lineup = (
            jsonstore.read_json(str(path), None)
            if lineups.SLUG.match(str(lineup_id or ""))
            else None
        )
        if isinstance(lineup, dict):
            os.utime(path)
    except OSError as e:
        raise LineupError(_HELD) from e
    if not isinstance(lineup, dict):
        msg = "That lineup doesn't exist."
        raise LineupError(msg)
    return _shown(lineup, path)


def add_clip(path: Path, clip: dict[str, Any], budget: list[float], *, small: bool) -> Any:
    """Add a pasted clip to a saved lineup that has none, and return it as the window has it."""
    with lineup_files.MOVING:
        stored = jsonstore.read_json(str(path), None)
        if not isinstance(stored, dict) or lineups.clip_of(stored):
            return None
        # Its time says when somebody last checked that it still lands.
        checked = path.stat().st_mtime
        stored["clip"] = clip
        stored.pop("cut", None)
        stored.pop("small", None)
        if small:
            stored["small"] = True
        lineup_files.gone(lineup_files.aside_of(path), owner=path)
        with lineup_files.replacing(path, moving=True):
            _store(path, stored)
        try:
            jsonstore.patiently(lambda: os.utime(path, (checked, checked)))
        except OSError as e:
            LOG.warning("%s counts as checked today: %r", path, e)
        clip_queue.cut_later(path, clip, small=small, budget=budget)
        return _shown(stored, path)


def _settled(shown: dict[str, Any]) -> dict[str, Any]:
    """Wait for the clips that are queued, and return the lineup as the window then has it."""
    clip_queue.CUTTER.submit(lambda: None).result()
    return next(item for item in listing() if item["id"] == shown["id"])


@contextlib.contextmanager
def fake_tools() -> Iterator[tuple[list[list[str]], list[str]]]:
    """Stand in for yt-dlp and ffmpeg: what they ran, and what either says when it fails."""
    from unittest import mock

    ran: list[list[str]] = []
    dead: list[str] = []

    def fake_run(command: list[str], _timeout: int) -> subprocess.CompletedProcess[str]:
        ran.append(command)
        if dead:
            return subprocess.CompletedProcess(command, 1, "", dead[0])
        name = command[command.index("-o") + 1] if "-o" in command else command[-1]
        Path(name).write_bytes(str(len(ran)).encode())
        return subprocess.CompletedProcess(command, 0, "", "")

    with (
        mock.patch("clip_tools.run", side_effect=fake_run),
        mock.patch("clip_tools.shutil.which", side_effect=lambda exe: f"C:/tools/{exe}"),
    ):
        yield ran, dead


@contextlib.contextmanager
def _fake_cuts() -> Iterator[tuple[Any, list[str]]]:
    """Stand in for cut(), whose clips hold their start: the mock, and why it fails."""
    from unittest import mock

    fault: list[str] = []

    def fake_cut(clip: dict[str, Any], out: Path, **_: Any) -> None:
        if fault:
            raise LineupError(fault[0])
        out.write_bytes(str(clip["from"]).encode())

    with (
        mock.patch("clips.cut", side_effect=fake_cut) as cuts,
        mock.patch("clip_tools.which", side_effect=lambda exe: f"C:/tools/{exe}"),
    ):
        yield cuts, fault


_DART = {"map": "Split", "agent": "Sova", "title": "Dart"}
_LINK = {"source": "https://localhost/v", "from": "1", "to": "3"}


def _files(shown: dict[str, Any]) -> tuple[Path, Path, Path, Path]:
    """Return where a lineup, its clip, its failure, and its old clip go."""
    path = lineups.folder_of(shown["map"]) / f"{shown['id']}.json"
    video, failed = path.with_suffix(".mp4"), path.with_suffix(".failed")
    return path, video, failed, lineup_files.aside_of(path)


def _check_saves(_tmp: Path) -> None:
    with fake_tools() as (runs, _):
        saved = save(
            {
                "map": "Ascent",
                "agent": "Brimstone",
                "title": "A Main Molly",
                "stand": [0.4, 0.6],
                "land": [0.5, 0.3],
            },
            {
                "source": "https://localhost/v?id=1",
                "from": "1:10",
                "to": "1:17",
                "volume": 60,
            },
        )
        saved = _settled(saved)
        download, trim = runs
        check(download[-2:] == ["--", "https://localhost/v?id=1"], download)
        check("*65.00-82.00" in download, download)
        check(trim[trim.index("-ss") + 1] == "5.000" and "volume=0.60" in trim, trim)
        check(Path(saved["clip"]["file"]).exists(), saved)

        runs.clear()
        again = save(
            {**saved, "title": "A Main Molly"}, {**saved["clip"], "from": "1:10", "to": "1:17"}
        )
        check(again["id"] == saved["id"] and runs == [], runs)
        _settled(save(saved, {**saved["clip"], "from": "1:11", "to": "1:17"}))
        check([Path(r[0]).stem for r in runs] == ["ffmpeg"], runs)
        circle = {"kind": "circle", "colour": "#ff4655", "a": [0.5, 0.5], "b": [0.6, 0.5]}
        drawings.save("Ascent", [circle])
        delete("Ascent", saved["id"])
        check(listing() == [], "a drawing is not a lineup")


def _check_pictures(tmp: Path) -> None:
    source = Path(tmp) / "shot.png"
    source.write_bytes(b"x")
    with fake_tools() as (runs, _):
        shown = save({"map": "Ascent", "agent": "Brimstone", "title": "A Main Molly"})
        pictured = save({**shown, "images": [str(source)], "description": "y" * 4000})
        (first,) = pictured["images"]
        edited = Path(tmp) / Path(first).name
        edited.write_bytes(b"with an arrow")
        pictured = save({**pictured, "images": [str(edited)]})
    (picture,) = pictured["images"]
    check(picture != first, "an edited copy under the same name was thrown away")
    check(Path(picture).parent == lineups.ROOT / "ascent" and Path(picture).exists(), pictured)
    (ran,) = [run for run in runs if str(edited) in run[run.index("-i") + 1]]
    check(ran[ran.index("-i") + 1] == f"{edited}.", "a %d in a picture's name stands for a number")
    check(ran[-3:-1] == ["-update", "1"], "a %d in the folder's name stands for a number")
    check(save({**pictured})["images"] == [picture])
    check(save({**pictured, "images": []})["images"] == [] and not Path(picture).exists())
    missing = {**pictured, "images": [str(tmp / "missing.png")]}
    refused(lambda: save(missing), LineupError, "a picture that isn't there was kept")


def _check_clip_changes(_tmp: Path) -> None:
    from unittest import mock

    with fake_tools():
        clipped = save(
            {"map": "Ascent", "agent": "Brimstone", "title": "Takes Off", "stand": [0.7, 0.7]},
            {"source": "https://localhost/v?id=9", "from": "1", "to": "2"},
        )
        check("file" not in clipped["clip"], clipped)
        clipped = _settled(clipped)
    video = Path(clipped["clip"]["file"])
    check(save(clipped)["clip"]["file"] == str(video) and video.exists())
    gone = save(clipped, {"source": ""})
    check("clip" not in gone and not video.exists(), gone)

    def failing(command: list[str], _timeout: int) -> subprocess.CompletedProcess[str]:
        if Path(command[0]).stem == "ffmpeg":
            return subprocess.CompletedProcess(command, 1, "", "Invalid data found")
        Path(command[command.index("-o") + 1]).write_bytes(b"x")
        return subprocess.CompletedProcess(command, 0, "", "")

    tried = {"map": "Ascent", "agent": "Brimstone", "title": "Tried", "stand": [0.8, 0.8]}
    retry = {"source": "https://localhost/v?id=7", "from": "1", "to": "2"}
    with fake_tools():
        with mock.patch("clip_tools.run", side_effect=failing):
            broke = _settled(save(tried, retry))
        check("Invalid data found" in broke["clip"].get("failed", ""), broke)
        mended = _settled(save(broke, retry))
        save(mended, {**retry, "from": "1.5"})
        moved = _settled(save(mended, {**retry, "from": "1.2"}))
    check("failed" not in mended["clip"] and Path(mended["clip"]["file"]).exists(), mended)
    for bad in ("../ascent/x", "nobody"):
        refused(partial(confirm, "Ascent", bad), LineupError, bad)
    check(moved["clip"]["from"] == 1.2 and Path(moved["clip"]["file"]).exists(), moved)
    for lineup in listing():
        delete(lineup["map"], lineup["id"])
    check(not list(lineups.ROOT.glob("*/*.failed")), "a deleted lineup left its failure behind")


def _check_refused_saves(tmp: Path) -> None:
    from unittest import mock

    shot = tmp / "shot.png"
    shot.write_bytes(b"x")
    with fake_tools() as (_, dead):
        made = _settled(save({**_DART, "images": [str(shot)]}, _LINK))
        video, picture = Path(made["clip"]["file"]), Path(made["images"][0])
        first = video.read_bytes()

        louder = {**_LINK, "volume": 150}
        with mock.patch("common.jsonstore.write_atomic", return_value=False):
            said = refused(lambda: save({**made, "images": []}, louder), LineupError)
        check("write" in said, said)
        check(video.read_bytes() == first and picture.exists(), "a refused save lost something")
        missing = {**made, "images": [str(picture), str(shot), str(tmp / "missing.png")]}
        said = refused(lambda: save(missing, louder), LineupError)
        check("find a picture" in said and video.read_bytes() == first, said)
        check(list(picture.parent.glob("*.png")) == [picture], "a refused save left a picture")

        for cached in (lineups.ROOT / ".cache").iterdir():
            cached.unlink()
        dead.append("Video unavailable")
        gone = _settled(save(made, louder))
        check(gone["clip"]["file"] == str(video) and video.read_bytes() == first, gone)
        check("Video unavailable" in gone["clip"]["failed"], gone)
        with mock.patch("clip_tools.which", return_value=None):
            noted = _settled(save({**gone, "notes": "Jump"}, louder))
            check(noted["notes"] == "Jump", "an edit to the notes needed yt-dlp")
        dead.clear()
        mended = _settled(save(noted))
        check("failed" not in mended["clip"] and video.read_bytes() != first, mended)
        check(
            not list(lineups.ROOT.glob("*/*.old.mp4"))
            and not list(lineups.ROOT.glob("*/*.part.mp4"))
        )


def _check_waiting(_tmp: Path) -> None:
    from unittest import mock

    with fake_tools() as (ran, _):
        made = _settled(save(_DART, _LINK))
        with mock.patch("clip_queue.CUTTER") as closed:
            waiting = save({**_DART, "title": "Later"}, _LINK, small=True)
        check(closed.submit.called and "file" not in waiting["clip"], waiting)
        clip_queue.resume_cuts()
        check("file" in _settled(waiting)["clip"], "a clip still waiting was forgotten")
        check("min(iw,720)" in " ".join(ran[-1]), "it was cut at another size")

        copy = Path(clips.watch(_LINK["source"])["file"])
        os.utime(copy, (time.time() - 60, time.time() - 60))
        _settled(save(made, {**_LINK, "to": "4"}))
        check(not copy.exists(), "the copy a clip was cut from is done with")
        with mock.patch("clip_queue.CUTTER") as held:
            save(made, {**_LINK, "to": "5"})
        clips.watch(_LINK["source"])
        held.submit.call_args.args[0]()
        check(copy.exists(), "a copy that a form shows was deleted")


def _check_odd_faults(_tmp: Path) -> None:
    from unittest import mock

    def nothing(command: list[str], _timeout: float) -> subprocess.CompletedProcess[str]:
        check("!is_live" in command, command)
        return subprocess.CompletedProcess(command, 0, "", "")

    with fake_tools():
        with mock.patch("clip_tools.run", side_effect=nothing):
            live = _settled(save({**_DART, "title": "Live"}, _LINK))
        check("live stream" in live["clip"]["failed"], live)
        with mock.patch("clips.cut", side_effect=ValueError("embedded null character")):
            stopped = _settled(save(_DART, _LINK))
        check("null character" in stopped["clip"]["failed"], stopped)


def _check_files(_tmp: Path) -> None:
    """Try what a hand, a sync tool, or another program can do to the files."""
    from unittest import mock

    throw = {"map": "Icebox", "agent": "Sova", "title": "Dart", "stand": [0.123456, 1]}
    good = save(throw)
    folder = lineups.ROOT / "icebox"
    for name, wrong in (
        ("images", {"images": [None]}),
        ("linked", {"clip": "https://localhost/v"}),
        ("untitled", {"title": None}),
        ("numbered", {"clip": 7, "images": 7}),
    ):
        text = json.dumps({**throw, "id": name, **wrong})
        (folder / f"{name}.json").write_text(text, encoding="utf-8")
    (folder / "linked.failed").write_text("no", encoding="utf-8")
    shown = {item["id"]: item for item in listing()}
    check(set(shown) == {good["id"], "images", "linked", "numbered"}, shown)
    check(not shown["linked"].get("clip") and shown["images"]["images"] == [], shown)

    held = str(folder / "linked.json")

    def locked(path: str, _default: Any) -> Any:
        if path == held:
            raise PermissionError(path)
        return mock.DEFAULT

    waiting = {**throw, "id": "waiting", "clip": {"source": "https://localhost/v"}}
    (folder / "waiting.json").write_text(json.dumps(waiting), encoding="utf-8")
    with (
        mock.patch("common.jsonstore.read_json", wraps=jsonstore.read_json, side_effect=locked),
        mock.patch("clip_queue.cut_later") as queued,
    ):
        check(len(listing()) == 4, "one file in use hid every lineup")
        clip_queue.resume_cuts()
    check([c.args[0].stem for c in queued.call_args_list] == ["waiting"], queued.call_args_list)
    copied = folder.with_name("icebox - Copy")
    shutil.copytree(folder, copied)
    check(len(listing()) == 5, "a copied folder was read")
    shutil.rmtree(copied)

    lasting = jsonstore.patiently
    kept_open = folder / "waiting.json"

    def stuck(action: Any) -> None:
        if getattr(getattr(action, "func", None), "__self__", None) == kept_open:
            raise PermissionError(str(kept_open))
        lasting(action)

    (folder / "waiting.mp4").write_bytes(b"x")
    with mock.patch("common.jsonstore.patiently", side_effect=stuck):
        said = refused(lambda: delete("Icebox", "waiting"), LineupError)
        check("file won't open" in said, said)
    check((folder / "waiting.mp4").exists(), "the clip went and the lineup stayed")


def _check_damaged(_tmp: Path) -> None:
    with _fake_cuts():
        made = _settled(save(_DART, _LINK))
        path, video, _, _ = _files(made)

        # Notes changed while the file has a comma missing.
        whole = path.read_text(encoding="utf-8")
        path.write_text("null", encoding="utf-8")
        said = refused(lambda: save({**made, "notes": "Jump"}), LineupError)
        check("damaged. Check" in said, said)
        path.write_text(whole.replace(",", "", 1), encoding="utf-8")
        for _ in range(2):
            check(".unreadable" in refused(lambda: save({**made, "notes": "Jump"}), LineupError))
        check(video.read_bytes() == b"1.0", "an unreadable lineup cost its clip")
        again = _settled(save({**made, "notes": "Jump"}, _LINK))
        check(again["notes"] == "Jump" and again["clip"]["from"] == 1.0, again)


def _check_set_back(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts() as (cuts, fault):
        made = _settled(save(_DART, _LINK))
        _, video, _, aside = _files(made)

        # The link goes dead, and the clip is set back to how it was. Then the
        # same before the new cut has had its turn.
        fault.append("no connection")
        changed = _settled(save(made, {**_LINK, "volume": 60}))
        check("failed" in changed["clip"], changed)
        cuts.reset_mock()
        with mock.patch("clip_queue.CUTTER") as waits:
            save(made, _LINK)
            check(not waits.submit.called, "the video that was there was cut again")
            undone = _settled(made)
            check("failed" not in undone["clip"] and undone["clip"]["volume"] == 100, undone)
            save(made, {**_LINK, "volume": 60})
            check(aside.exists() and not video.exists())
            waits.submit.return_value.done.return_value = False
            undone = save(made, _LINK)
            check("file" in undone["clip"], "a clip that was set back was hidden")
        check(video.read_bytes() == b"1.0" and not aside.exists(), "the old clip stayed aside")


def _check_interrupted(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts():
        made = _settled(save(_DART, _LINK))
        _, video, _, aside = _files(made)

        # The window closes while a new picture is still being converted.
        with (
            mock.patch(f"{__name__}._pictures", side_effect=KeyboardInterrupt),
            contextlib.suppress(KeyboardInterrupt),
        ):
            save(made, {**_LINK, "from": "2"})
        check(video.exists() and not aside.exists(), "the clip moved before the pictures")
        with mock.patch("common.jsonstore.read_json", side_effect=OSError(22, "Invalid argument")):
            check("file won't open" in refused(lambda: save(made), LineupError))
            check("file won't open" in refused(lambda: confirm("Split", made["id"]), LineupError))


def _check_old_clip_returns(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts() as (_, fault):
        made = _settled(save(_DART, _LINK))
        _, video, _, aside = _files(made)

        # The new cut fails while something reads the old clip.
        fault.append("no connection")
        with mock.patch("lineup_files.put_back"):
            stuck = _settled(save(made, {**_LINK, "from": "2"}))
        check("failed" in stuck["clip"] and aside.exists() and not video.exists())
        with mock.patch("clip_queue.CUTTER") as held:
            clip_queue.resume_cuts()
        check(video.read_bytes() == b"1.0" and held.submit.called, "the old clip stayed hidden")
        fault.clear()
        clip_queue.resume_cuts()
        again = _settled(stuck)
        check(video.read_bytes() == b"2.0" and "failed" not in again["clip"], again)
        aside.write_bytes(b"old")
        clip_queue.resume_cuts()
        check(not aside.exists(), "a clip that was replaced stayed on disk")


def _check_cut_times(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts() as (_, fault):
        again = _settled(save(_DART, {**_LINK, "from": "2"}))
        _, video, _, _ = _files(again)

        # The old video keeps its own times through two failures, a change to
        # the notes, and a launch, until a cut lands.
        fault.append("no connection")
        _settled(save(again, {**_LINK, "from": "2.5", "to": "4"}))
        clip_queue.resume_cuts()
        twice = _settled(save(again, {**_LINK, "from": "0.5", "to": "5"}))
        with mock.patch("clip_queue.CUTTER"):
            waiting = save({**again, "notes": "Run"})
            check("cutFrom" not in waiting["clip"] and "file" not in waiting["clip"], waiting)
            save({**again, "notes": "Walk"})
        clip_queue.resume_cuts()
        for shown in (twice, _settled(again)):
            clip = shown["clip"]
            check((clip["from"], clip["cutFrom"], clip["cutTo"]) == (0.5, 2.0, 3.0), clip)
        check(video.read_bytes() == b"2.0")
        fault.clear()
        clip_queue.resume_cuts()
        landed = _settled(again)
        check("cutFrom" not in landed["clip"] and "cut" not in landed, landed)
        fault.append("no connection")
        clip = _settled(save(landed, {**_LINK, "from": "0.7"}))["clip"]
        check((clip["cutFrom"], clip["cutTo"]) == (0.5, 5.0), "times from two videos ago")


def _check_retry(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts():
        made = _settled(save(_DART, _LINK))
        _, _, failed, _ = _files(made)

        # A retry is saved while the reason for the last failure can't be deleted.
        failed.write_text("no", encoding="utf-8")
        with mock.patch("lineup_files.gone"):
            save(made)
        check("file" in _settled(made)["clip"] and not failed.exists(), "a retry was refused")


def _check_saved_meanwhile(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts() as (cuts, fault):
        again = _settled(save(_DART, {**_LINK, "from": "2"}))
        _, video, _, aside = _files(again)
        fake_cut = cuts.side_effect

        def saved_meanwhile(clip: dict[str, Any], out: Path, **_: Any) -> None:
            fake_cut(clip, out)
            save(again, {**_LINK, "from": "2.4"})

        # The cut from one save lands while the next is under way.
        with mock.patch("clip_queue.CUTTER") as held:
            save(again, {**_LINK, "from": "2.2"})
            landing = held.submit.call_args.args[0]
            cuts.side_effect = saved_meanwhile
            landing()
        check(aside.read_bytes() == b"2.0" and not video.exists(), "the only clip was deleted")
        cuts.side_effect = fake_cut
        fault.append("past the end")
        clip_queue.resume_cuts()
        check(_settled(again)["clip"]["file"] and video.read_bytes() == b"2.0")


def _check_cut_starts(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts() as (cuts, _):
        made = _settled(save(_DART, _LINK))
        path, video, failed, _ = _files(made)

        # The lineup can't be read as the cut starts.
        with (
            mock.patch("clip_queue.CUTTER") as held,
            mock.patch("clip_queue._wants", side_effect=PermissionError("held")),
        ):
            save(made, {**_LINK, "from": "2.6"})
            held.submit.call_args.args[0]()
        check(failed.exists(), "a clip stayed on being cut with no reason")

        failed.unlink()
        video.unlink()
        cuts.reset_mock()
        # No time left, and too little for a good clip.
        for budget in ([0.0], [clip_queue.LEAST_SECS - 1]):
            clip = present(lineups.clip_of(present(lineups.saved(path))))
            clip_queue.cut_later(path, clip, small=False, budget=budget)
            check("took too long" in _settled(made)["clip"]["failed"] and not cuts.called)
            failed.unlink()


def _check_rounded_times(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts():
        made = _settled(save(_DART, _LINK))
        path, _, _, _ = _files(made)

        # What the window sends back for a time with more decimals.
        stored = json.loads(path.read_text(encoding="utf-8"))
        stored["clip"].update({"from": 1.0, "to": 12.345})
        path.write_text(json.dumps(stored), encoding="utf-8")
        with (
            mock.patch("clip_tools.which", return_value=None),
            mock.patch("clip_queue.CUTTER"),
        ):
            sent = {**_LINK, "from": "0:01", "to": "0:12.3"}
            noted = save({**made, "notes": "typo"}, sent)
        check(noted["clip"]["to"] == 12.345, "a rounded time counted as another clip")
        with mock.patch("clip_queue.CUTTER"):
            moved = save(made, {**sent, "to": "0:12.34"})
        check(moved["clip"]["to"] == 12.34, "a time typed to the hundredth was dropped")

    old = {"source": "s", "from": 5.25, "to": 95.3, "volume": 100}
    for start in (5.3, 5.2, 5.4):
        check(_as_stored({**old, "from": start}, old)["from"] == start, "a clip over the limit")
        check(
            _as_stored({**old, "from": start, "to": 9.0}, {**old, "to": 9.0})["from"]
            == (5.25 if start == 5.3 else start)
        )


def _check_older_lineups(_tmp: Path) -> None:
    made = save(_DART)
    path = _files(made)[0]
    picture = path.with_name(f"{path.stem}-pic-abc.png")
    stored = json.loads(path.read_text(encoding="utf-8"))
    long_ago = {"notes": "n" * 5000, "title": "t" * 200, "images": [picture.name], "clip": None}
    path.write_text(json.dumps({**stored, **long_ago}), encoding="utf-8")
    listed = _settled(made)
    check(listed["images"] == [str(picture)], "a picture not there yet was left out")
    picture.write_bytes(b"x")
    check(save({**listed, "site": "A"})["notes"] == long_ago["notes"], "old notes were cut")
    check(picture.exists(), "a picture that came late was deleted")
    for key, most in lineups.TEXT_LIMITS.items():
        said = refused(partial(save, {**listed, key: "x" * (most + 1)}), LineupError, key)
        check(f"{most:,}" in said, said)
    title = "a" * 70 + "  " + "b" * 70
    _fits({"title": lineups.one_line(title), "notes": "", "description": ""}, {"title": title})


def _check_held_picture(tmp: Path) -> None:
    from unittest import mock

    made = save(_DART)
    path = _files(made)[0]
    recording = [tmp / f"{n}.png" for n in range(2)]
    for file in recording:
        file.write_bytes(b"x")
    unlink = Path.unlink

    def one_held(file: Path, *, missing_ok: bool = False) -> None:
        if "-pic-" in file.name and (not tried or file == tried[0]):
            tried.append(file)
            raise PermissionError(file)
        unlink(file, missing_ok=missing_ok)

    tried: list[Path] = []
    with (
        mock.patch("clip_tools.which", return_value=None),
        mock.patch("common.jsonstore.write_atomic", return_value=False),
        mock.patch.object(Path, "unlink", one_held),
        mock.patch("common.jsonstore.time.sleep"),
        contextlib.suppress(LineupError),
    ):
        save({**made, "images": [str(file) for file in recording]})
    left = set(path.parent.glob("*-pic-*.png"))
    check(left == {tried[0]}, "one held picture kept the others")


def _check_held_delete(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts():
        made = _settled(save(_DART, _LINK))
        path, video, _, aside = _files(made)
        with video.open("rb"), mock.patch("common.jsonstore.time.sleep"):
            check("clip open" in refused(lambda: delete("Split", made["id"]), LineupError))
        check(path.exists() and video.exists(), "half of a lineup was deleted")
        with path.open("rb"), mock.patch("common.jsonstore.time.sleep"):
            check("file won't open" in refused(lambda: delete("Split", made["id"]), LineupError))
        check(path.exists() and video.exists() and not aside.exists(), "its clip was lost")

        ours = {**_LINK, "source": str(video), "to": "2"}
        check("own clip" in refused(lambda: save(made, ours), LineupError) and video.exists())


def _leftovers() -> Any:
    return jsonstore.read_json(str(lineups.ROOT / "leftovers.json"), {})


def _check_left_behind(_tmp: Path) -> None:
    """Delete a lineup whose picture is open, and then bring files back the way a sync tool can."""
    from unittest import mock

    def left_open() -> tuple[Path, Path]:
        path = _files(save(_DART))[0]
        picture = path.with_name(f"{path.stem}-pic-abc.png")
        picture.write_bytes(b"x")
        failed = path.with_suffix(".failed")
        failed.write_bytes(b"x")
        with picture.open("rb"), failed.open("rb"), mock.patch("common.jsonstore.time.sleep"):
            delete("Split", path.stem)
            lineup_files.delete_left()
        check(picture.exists() and not path.exists())
        return path, picture

    _, picture = left_open()
    clip_queue.resume_cuts()
    check(
        not picture.exists() and not _leftovers(),
        "a deleted lineup's picture stayed on disk",
    )

    path, picture = left_open()
    path.with_name(f"{path.name}.unreadable-1").write_text("{", encoding="utf-8")
    lineup_files.delete_left()
    check(
        picture.exists() and path.with_suffix(".failed").exists(),
        "a lineup that came back lost its files",
    )

    _, picture = left_open()
    synced = picture.with_name("synced")
    synced.write_bytes(b"new")
    synced.replace(picture)
    lineup_files.delete_left()
    check(
        picture.exists() and picture.name not in str(_leftovers()),
        "a picture that came back was deleted",
    )


def _with_files() -> tuple[dict[str, Any], Path, Path]:
    """Save a lineup with a clip and a picture, and return it with where those are."""
    made = _settled(save(_DART, _LINK))
    path, video, _, _ = _files(made)
    picture = path.with_name(f"{path.stem}-pic-abc.png")
    picture.write_bytes(b"x")
    path.write_text(
        json.dumps({**json.loads(path.read_bytes()), "images": [picture.name]}), encoding="utf-8"
    )
    return _settled(made), video, picture


def _copied(shown: dict[str, Any], **changed: Any) -> Path:
    """Copy a lineup's file, the way a sync tool does for a conflict, or under another id."""
    path = _files(shown)[0]
    lineup = {**json.loads(path.read_bytes()), **changed}
    name = f"{path.stem} (conflicted copy)" if lineup["id"] == path.stem else lineup["id"]
    copy = path.with_name(f"{name}.json")
    copy.write_text(json.dumps(lineup), encoding="utf-8")
    return copy


def _videos(shown: dict[str, Any]) -> list[bytes]:
    path = _files(shown)[0]
    return sorted(file.read_bytes() for file in path.parent.glob(f"{path.stem}.*mp4"))


def _check_shared_delete(_tmp: Path) -> None:
    """Delete a lineup whose files are named by a copy of it."""
    with _fake_cuts():
        made, video, picture = _with_files()
        copy = _copied(made)
        delete("Split", made["id"])
        check(picture.exists(), "a picture that a conflict copy names was deleted")
        check(video.exists(), "a clip that a conflict copy names was deleted")
        copy.unlink()

        made, _, picture = _with_files()
        _copied(made, id="by-hand")
        delete("Split", made["id"])
        check(picture.exists(), "a picture that another lineup names was deleted")
        delete("Split", "by-hand")
        check(not picture.exists(), "a picture stayed after the last lineup that names it")

        made, video, _ = _with_files()
        _copied(made, id="cut-from-it", clip={**_LINK, "source": str(video).upper()})
        delete("Split", made["id"])
        check(video.exists(), "a clip that another lineup is cut from was deleted")
        delete("Split", "cut-from-it")
        check(not video.exists(), "a clip stayed after the last lineup that names it")


def _check_shared_pictures(tmp: Path) -> None:
    """Drop a picture, and put another in place of one, while a copy names it."""
    from unittest import mock

    other = tmp / "other.png"
    other.write_bytes(b"y")
    with _fake_cuts():
        for images in ([], [str(other)]):
            made, _, picture = _with_files()
            _copied(made)
            with mock.patch("clip_tools.which", return_value=None):
                save({**made, "images": images})
            check(picture.exists(), "a picture that was dropped is named by another")


def _check_shared_clips(_tmp: Path) -> None:
    """Replace a clip, take it off, and cut over it after a failure, while a copy names it."""
    from unittest import mock

    later = {**_LINK, "from": "2"}
    with _fake_cuts() as (_, fault):
        alone = save({**_DART, "title": "Alone"}, _LINK)
        own = _files(_settled(alone))[0]
        own.with_name(f"{own.name}.unreadable-1").write_text("{", encoding="utf-8")
        _settled(save(alone, later))
        check(_videos(alone) == [b"2.0"], "a lineup's own file kept its old clip")

        made, video, _ = _with_files()
        copy = _copied(made)
        _settled(save(made, later))
        check(_videos(made) == [b"1.0", b"2.0"], "a clip that a copy names was replaced")
        check(video.read_bytes() == b"2.0")
        lineup_files.delete_left()
        check(_videos(made) == [b"1.0", b"2.0"], "a clip that a copy still names was deleted")
        copy.unlink()
        (kept,) = video.parent.glob("*.kept-*")
        picked = _copied(made, id="picked", clip={**_LINK, "source": str(kept)})
        lineup_files.delete_left()
        check(kept.exists(), "a kept clip that another lineup is cut from was deleted")
        picked.unlink()
        lineup_files.delete_left()
        check(_videos(made) == [b"2.0"], "a kept clip stayed after the last lineup that names it")

        made = _settled(save({**_DART, "title": "Off"}, _LINK))
        copy = _copied(made)
        check("clip" not in save(made, {"source": ""}))
        check(_videos(made) == [b"1.0"], "a clip that was taken off is named by a copy")
        fault.append("no connection")
        broke = _settled(save(made, later))
        check("file" not in broke["clip"], "a clip that was kept for a copy was put back")
        fault.clear()
        copy.unlink()

        made = _settled(save({**_DART, "title": "Failed"}, _LINK))
        copy = _copied(made)
        fault.append("no connection")
        _settled(save(made, later))
        fault.clear()
        clip_queue.resume_cuts()
        _settled(made)
        check(_videos(made) == [b"1.0", b"2.0"], "a retry wrote over a clip that a copy names")
        copy.unlink()

        # What is still aside at a launch, and as a pasted clip is added.
        made = save({**_DART, "title": "Aside"})
        path, _, _, aside = _files(made)
        copy = _copied(made, clip=_LINK)
        aside.write_bytes(b"launch")
        clip_queue.resume_cuts()
        aside.write_bytes(b"paste")
        with mock.patch("clip_queue.CUTTER"):
            add_clip(path, {**later, "volume": 100}, [0.0], small=False)
        check(_videos(made) == [b"launch", b"paste"], "a clip aside is named by a copy")


def _check_unread_names(_tmp: Path) -> None:
    """Delete while another lineup's file is in use or damaged, and again once it reads."""
    from unittest import mock

    reading = Path.read_bytes

    def in_use(file: Path) -> bytes:
        if file.name == "held.json":
            raise PermissionError(file)
        return reading(file)

    with _fake_cuts():
        made, video, picture = _with_files()
        held = _copied(made, id="held", images=[], clip=None)
        with mock.patch.object(Path, "read_bytes", in_use):
            delete("Split", made["id"])
        check(picture.exists() and video.exists(), "a file in use didn't count as naming them")
        clip_queue.resume_cuts()
        check(not picture.exists() and not video.exists(), "they stayed once nothing named them")

        made, video, picture = _with_files()
        held.write_text("{", encoding="utf-8")
        save({**made, "images": []}, {"source": ""})
        check(picture.exists() and _videos(made) == [b"1.0"], "a damaged file didn't count")
        # Once it is set aside, its text can tell.
        listing()
        lineup_files.delete_left()
        check(not picture.exists() and _videos(made) == [], "a kept clip was never deleted")

        # A lineup that was set aside keeps what its text names.
        made, video, picture = _with_files()
        aside = picture.with_name("copy.json.unreadable-1")
        source = json.dumps(str(video))
        aside.write_text(f'{{"images": ["{picture.name}"], "source": {source}', encoding="utf-8")
        delete("Split", made["id"])
        check(picture.exists(), "a picture that a damaged lineup names was deleted")
        check(video.exists(), "a clip that a damaged lineup is cut from was deleted")
        aside.write_text("x" * 300_000, encoding="utf-8")
        began = time.monotonic()
        lineup_files.delete_left()
        check(time.monotonic() - began < 5, "a long damaged lineup took too long to look through")
        check(not picture.exists() and not video.exists(), "they stayed after that")


def _check_taken_off(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts() as (_, fault):
        made = _settled(save(_DART, _LINK))
        _, video, failed, aside = _files(made)

        # A clip that was taken off, whose file couldn't be deleted.
        bare = save(made, {"source": ""})
        aside.write_bytes(b"removed")
        fault.append("no connection")
        broke = _settled(save(bare, _LINK))
        check("failed" in broke["clip"] and "file" not in broke["clip"], broke)
        save(broke, {"source": ""})
        aside.write_bytes(b"removed")
        clip_queue.resume_cuts()
        check(not aside.exists(), "a clip that was taken off stayed on disk")

        # The reason for a failure can't be written.
        fault.clear()
        _settled(save(made, _LINK))
        fault.append("no connection")
        writing = Path.write_text

        def full(file: Path, *args: Any, **kwargs: Any) -> int:
            if file == failed:
                raise OSError(file)
            return writing(file, *args, **kwargs)

        with mock.patch.object(Path, "write_text", full):
            silent = _settled(save(made, {**_LINK, "from": "2"}))
        check("file" not in silent["clip"] and aside.exists(), "the old clip passed for the new")
        fault.clear()
        clip_queue.resume_cuts()
        check(_settled(made)["clip"]["from"] == 2.0 and video.read_bytes() == b"2.0")


def _check_hidden_clip(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts():
        made = _settled(save(_DART, {**_LINK, "from": "2"}))
        _, _, failed, _ = _files(made)

        # What the cutter says when a file is in use as the cut lands.
        with mock.patch("clip_queue.CUTTER") as closed:
            save(made, {**_LINK, "from": "1"})
            with mock.patch("clip_queue._wants", side_effect=[True, PermissionError("x"), True]):
                closed.submit.call_args.args[0]()
        clip_queue.CUTS.clear()
        check("Another program has the lineup" in _settled(made)["clip"]["failed"])

        # Until it is cut again, the old clip and why it failed are left out,
        # since a player on that clip would keep the new one from landing.
        check({"file", "failed"} <= set(_settled(made)["clip"]))
        with mock.patch("clip_queue.CUTTER") as busy:
            busy.submit.return_value.done.return_value = False
            clip_queue.resume_cuts()
            again = next(item for item in listing() if item["id"] == made["id"])
            check(not {"file", "failed"} & set(again["clip"]), again)
            # A clip that is in place shows, whatever still waits behind it.
            why = failed.read_text(encoding="utf-8")
            failed.unlink()
            again = next(item for item in listing() if item["id"] == made["id"])
            check("file" in again["clip"], "a finished clip was hidden")
            failed.write_text(why, encoding="utf-8")
        clip_queue.CUTS.clear()


def _check_resume_order(_tmp: Path) -> None:
    from unittest import mock

    with _fake_cuts():
        made = _settled(save(_DART, _LINK))
        path, _, failed, _ = _files(made)

        # The one never tried goes first, then the last to fail.
        others = [_settled(save({**_DART, "title": f"{n}"}, _LINK)) for n in range(2)]
        ages = [(failed, 100), (path.with_name(f"{others[0]['id']}.failed"), 200)]
        for file, at in ages:
            file.write_text("slow", encoding="utf-8")
            os.utime(file, (at, at))
        Path(others[1]["clip"]["file"]).unlink()
        with mock.patch("clip_queue.cut_later") as queued:
            clip_queue.resume_cuts()
            order = [call.args[0].stem for call in queued.call_args_list]
            check(order == [others[1]["id"], others[0]["id"], made["id"]], order)
            queued.reset_mock()
            with mock.patch("common.jsonstore.read_json", side_effect=PermissionError("held")):
                clip_queue.resume_cuts()
                check(listing() == [] and not queued.called)
            for _ in range(2):
                listing()
            check(queued.call_count == 3, "a clip whose lineup was in use at launch was forgotten")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    for checked in (
        _check_saves,
        _check_pictures,
        _check_clip_changes,
        _check_refused_saves,
        _check_waiting,
        _check_odd_faults,
        _check_files,
        _check_damaged,
        _check_set_back,
        _check_interrupted,
        _check_old_clip_returns,
        _check_cut_times,
        _check_retry,
        _check_saved_meanwhile,
        _check_cut_starts,
        _check_rounded_times,
        _check_older_lineups,
        _check_held_picture,
        _check_held_delete,
        _check_left_behind,
        _check_shared_delete,
        _check_shared_pictures,
        _check_shared_clips,
        _check_unread_names,
        _check_taken_off,
        _check_hidden_clip,
        _check_resume_order,
    ):
        with tempfile.TemporaryDirectory() as tmp, mock.patch("lineups.ROOT", Path(tmp)):
            checked(Path(tmp))
    print("lineup store self-check OK (saves, pictures, failed cuts, files in use, resumed cuts)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
