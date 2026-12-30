# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Full lineup archives: export all lineups to a zip, find new zips, and import them."""

from __future__ import annotations

import contextlib
import json
import logging
import math
import os
import secrets
import shutil
import tempfile
import time
import winreg
import zipfile
import zlib
from dataclasses import dataclass, field
from functools import partial
from pathlib import Path, PurePosixPath
from typing import Any

import atlas
import clip_queue
import clips
import drawings
import lineup_codes
import lineup_files
import lineup_store
import overseerlog
from common import jsonstore
from common.check import check, present, refused

import lineups
from lineups import LineupError

LOG = overseerlog.get_logger("lineups")

_MANIFEST = "overseer-lineups.json"
_FORMAT = "overseer-lineups-v1"
_ORIGIN_FILE = overseerlog.OVERSEER_DIR / "lineup-origin.json"

_MAX_ZIP_BYTES = 2 * 1024 * 1024 * 1024
_MAX_EXTRACT_BYTES = _MAX_ZIP_BYTES
_DISK_HEADROOM_BYTES = 32 * 1024 * 1024
_CHUNK_BYTES = 64 * 1024
_MAX_JSON_BYTES = 512 * 1024
_MAX_IMAGE_BYTES = 25 * 1024 * 1024
_MAX_VIDEO_BYTES = 250 * 1024 * 1024
_MAX_LINEUPS = 2000
_MAX_UNREADABLE = 200
_MAX_PICTURES = 8
_MAX_CANDIDATES = 5
_MAX_SCAN_PER_FOLDER = 120
_PICTURE_TYPES = (".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif")
_UNREADABLE = (LineupError, TypeError, ValueError, OverflowError, RecursionError, KeyError)
_ZIP_ERRORS = (zipfile.BadZipFile, zlib.error, EOFError, RuntimeError, OSError)


def _counted(n: int, singular: str, plural: str | None = None) -> str:
    word = singular if n == 1 else (plural or f"{singular}s")
    return f"{n} {word}"


def _read_origin_store() -> dict[str, Any]:
    try:
        stored = jsonstore.read_json(str(_ORIGIN_FILE), {})
    except OSError:
        return {}
    return stored if isinstance(stored, dict) else {}


def _origin_id() -> str:
    stored = _read_origin_store()
    origin = stored.get("origin")
    if not isinstance(origin, str) or len(origin) < 16:
        origin = secrets.token_hex(16)
        stored["origin"] = origin
        with contextlib.suppress(OSError):
            _ORIGIN_FILE.parent.mkdir(parents=True, exist_ok=True)
            jsonstore.write_atomic(str(_ORIGIN_FILE), stored, prefix=".origin-")
    return origin


def _norm_member(name: str) -> PurePosixPath | None:
    if not name or name.endswith("/") or "\x00" in name:
        return None
    fixed = name.replace("\\", "/")
    if fixed.startswith("/") or (len(fixed) >= 2 and fixed[1] == ":"):
        return None
    parts = [part for part in fixed.split("/") if part not in ("", ".")]
    if not parts or any(part == ".." for part in parts):
        return None
    return PurePosixPath(*parts)


def _archive_members(zf: zipfile.ZipFile) -> dict[tuple[str, ...], zipfile.ZipInfo]:
    """Return safe normalized archive members, stripping one optional wrapper directory."""
    raw: dict[tuple[str, ...], zipfile.ZipInfo] = {}
    for info in zf.infolist():
        norm = _norm_member(info.filename)
        if norm is not None:
            raw[norm.parts] = info
    if not raw:
        return {}
    if (_MANIFEST,) in raw or any(len(parts) == 2 and parts[1].endswith(".json") for parts in raw):
        return raw
    # A folder zipped from Explorer puts one wrapper directory in front.
    roots = {parts[0] for parts in raw}
    if len(roots) == 1:
        unwrapped = {parts[1:]: info for parts, info in raw.items() if len(parts) >= 2}
        if (_MANIFEST,) in unwrapped or any(
            len(parts) == 2 and parts[1].endswith(".json") for parts in unwrapped
        ):
            return unwrapped
    return raw


def _read_member_bytes(zf: zipfile.ZipFile, info: zipfile.ZipInfo, limit: int) -> bytes | None:
    if info.file_size > limit:
        return None
    try:
        with zf.open(info, "r") as fh:
            data = fh.read(limit + 1)
    except _ZIP_ERRORS:
        return None
    return data if len(data) <= limit else None


def _read_member_json(zf: zipfile.ZipFile, info: zipfile.ZipInfo) -> Any:
    raw = _read_member_bytes(zf, info, _MAX_JSON_BYTES)
    if raw is None:
        return None
    try:
        return json.loads(raw.decode("utf-8-sig"))
    except (UnicodeDecodeError, ValueError, RecursionError):
        return None


def _looks_like_mp4(data: bytes) -> bool:
    return len(data) >= 12 and data[4:8] == b"ftyp"


def _looks_like_image(name: str, data: bytes) -> bool:
    ext = Path(name).suffix.lower()
    if ext not in _PICTURE_TYPES or len(data) < 8:
        return False
    return data.startswith(
        (b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff", b"GIF87a", b"GIF89a", b"BM")
    ) or (data.startswith(b"RIFF") and data[8:12] == b"WEBP")


def _sanitized_lineup(lineup: dict[str, Any], folder: Path) -> tuple[dict[str, Any], list[str]]:
    clean = dict(lineup)
    clean.pop("saved", None)
    clean.pop("cut", None)
    clip = lineups.clip_of(clean)
    if clip:
        clean["clip"] = {
            k: clip[k] for k in ("source", "from", "to", "volume") if clip.get(k) is not None
        }
    else:
        clean.pop("clip", None)
    pics = []
    raw_images = clean.get("images")
    if isinstance(raw_images, list):
        for entry in raw_images:
            name = Path(str(entry or "")).name
            if name and (folder / name).is_file():
                pics.append(name)
    if pics:
        clean["images"] = pics
    else:
        clean.pop("images", None)
    return clean, pics


def export_zip(destination: Any) -> dict[str, Any]:
    """Export all saved lineups, clips, pictures, and map drawings to a zip at `destination`."""
    raw_dest = str(destination or "").strip()
    if not raw_dest:
        msg = "Choose where to save the lineup zip file."
        raise LineupError(msg)
    dest = Path(raw_dest)
    if dest.suffix.lower() != ".zip":
        dest = dest.with_name(f"{dest.name}.zip")

    entries: list[tuple[str, dict[str, Any], Path, list[str]]] = []
    for path in sorted(lineups.ROOT.glob("*/*.json")):
        if path.name == "drawing.json":
            continue
        try:
            lineup = lineups.read(path)
        except OSError as e:
            msg = (
                f"Another program has {path.name} in lineups\\{path.parent.name} open. "
                "Close it and try again."
            )
            raise LineupError(msg) from e
        if lineup is None:
            continue
        clean, pics = _sanitized_lineup(lineup, path.parent)
        entries.append((path.parent.name, clean, path, pics))

    kept_drawings = drawings.listing()
    drawn: list[tuple[str, dict[str, Any]]] = []
    for map_name, shapes in sorted(kept_drawings.items()):
        if isinstance(shapes, list) and shapes:
            slug = lineups.slug(map_name)
            if lineups.SLUG.match(slug):
                drawn.append((slug, {"map": map_name, "shapes": shapes}))

    if not entries and not drawn:
        msg = "There are no lineups or drawings to export yet."
        raise LineupError(msg)

    origin = _origin_id()
    dest.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=".lineup-export-", suffix=".zip", dir=str(dest.parent))
    os.close(fd)
    tmp = Path(tmp_name)
    clip_count = 0
    picture_count = 0
    try:
        with zipfile.ZipFile(tmp, "w") as zf:
            for slug, clean, path, pics in entries:
                zf.writestr(
                    f"{slug}/{clean['id']}.json",
                    json.dumps(clean, indent=2, ensure_ascii=False),
                    compress_type=zipfile.ZIP_DEFLATED,
                )
                video = path.with_suffix(".mp4")
                if video.is_file():
                    zf.write(video, f"{slug}/{clean['id']}.mp4", compress_type=zipfile.ZIP_STORED)
                    clip_count += 1
                for pic_name in pics:
                    pic_path = path.parent / pic_name
                    if pic_path.is_file():
                        zf.write(pic_path, f"{slug}/{pic_name}", compress_type=zipfile.ZIP_STORED)
                        picture_count += 1
            for slug, payload in drawn:
                zf.writestr(
                    f"{slug}/drawing.json",
                    json.dumps(payload, indent=2, ensure_ascii=False),
                    compress_type=zipfile.ZIP_DEFLATED,
                )
            manifest = {
                "format": _FORMAT,
                "exportedAt": int(time.time()),
                "origin": origin,
                "counts": {
                    "lineups": len(entries),
                    "clips": clip_count,
                    "pictures": picture_count,
                    "drawings": len(drawn),
                },
            }
            zf.writestr(
                _MANIFEST,
                json.dumps(manifest, indent=2),
                compress_type=zipfile.ZIP_DEFLATED,
            )
        jsonstore.patiently(partial(tmp.replace, dest))
    except Exception as e:
        with contextlib.suppress(OSError):
            tmp.unlink(missing_ok=True)
        msg = f"Couldn't save the lineup zip to {dest}: {e}"
        raise LineupError(msg) from e

    parts = []
    if entries:
        parts.append(_counted(len(entries), "lineup"))
    if clip_count:
        parts.append(_counted(clip_count, "clip"))
    if picture_count:
        parts.append(_counted(picture_count, "picture"))
    if drawn:
        parts.append(_counted(len(drawn), "map drawing"))
    return {
        "path": str(dest),
        "folder": str(dest.parent),
        "counts": {
            "lineups": len(entries),
            "clips": clip_count,
            "pictures": picture_count,
            "drawings": len(drawn),
        },
        "said": f"Exported {', '.join(parts)} to {dest.name}.",
    }


def _windows_downloads() -> Path | None:
    try:
        with winreg.OpenKey(
            winreg.HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
        ) as key:
            raw, _ = winreg.QueryValueEx(key, "{374DE290-123F-4565-9164-39C4925E467B}")
    except OSError:
        return None
    if not isinstance(raw, str) or not raw.strip():
        return None
    return Path(os.path.expandvars(raw))


def _search_folders() -> list[tuple[str, Path]]:
    home = Path.home()
    onedrive = [
        Path(val)
        for env in ("OneDrive", "OneDriveConsumer", "OneDriveCommercial")
        if (val := os.getenv(env))
    ]
    raw: list[tuple[str, Path]] = []
    if dl := _windows_downloads():
        raw.append(("Downloads", dl))
    raw.extend(
        [
            ("Downloads", home / "Downloads"),
            ("Desktop", home / "Desktop"),
            *[(f"Desktop ({od.name})", od / "Desktop") for od in onedrive],
            ("Documents", home / "Documents"),
            *[(f"Documents ({od.name})", od / "Documents") for od in onedrive],
            ("Exports", lineups.ROOT / "exports"),
        ]
    )
    seen: set[str] = set()
    out: list[tuple[str, Path]] = []
    for label, folder in raw:
        if not folder.is_dir():
            continue
        key = str(folder.resolve()).lower()
        if key not in seen:
            seen.add(key)
            out.append((label, folder))
    return out


@dataclass
class _Library:
    have: dict[str, list[dict[str, Any]]]
    has_media: dict[str, set[str]]
    drawings: dict[str, list[dict[str, Any]]]
    known_maps: dict[str, str]
    kits: dict[str, Any]


def _library_index() -> _Library:
    have: dict[str, list[dict[str, Any]]] = {}
    has_media: dict[str, set[str]] = {}
    for path in sorted(lineups.ROOT.glob("*/*.json")):
        if path.name == "drawing.json":
            continue
        mine = lineups.saved(path)
        if mine is None:
            continue
        have.setdefault(lineup_codes.same_key(mine), []).append(mine)
        flags: set[str] = set()
        if path.with_suffix(".mp4").is_file():
            flags.add("clip")
        raw_imgs = mine.get("images")
        if isinstance(raw_imgs, list) and any((path.parent / str(n)).is_file() for n in raw_imgs):
            flags.add("images")
        has_media[str(mine["id"])] = flags
    existing_drawings = {k: v for k, v in drawings.listing().items() if isinstance(v, list)}
    known_maps = {m["name"].lower(): m["name"] for m in atlas.maps()}
    return _Library(
        have=have,
        has_media=has_media,
        drawings=existing_drawings,
        known_maps=known_maps,
        kits=lineup_codes.kits(),
    )


def _archive_entries(
    zf: zipfile.ZipFile,
    members: dict[tuple[str, ...], zipfile.ZipInfo],
    known_maps: dict[str, str],
    kits: dict[str, Any],
) -> tuple[
    list[tuple[str, str, dict[str, Any], dict[str, Any] | None, dict[str, Any], list[str]]],
    list[tuple[str, list[dict[str, Any]]]],
    int,
]:
    """Parse validated lineup entries and map drawings from `zf`."""
    parsed_lineups: list[
        tuple[str, str, dict[str, Any], dict[str, Any] | None, dict[str, Any], list[str]]
    ] = []
    parsed_drawings: list[tuple[str, list[dict[str, Any]]]] = []
    known_slugs = {lineups.slug(name) for name in known_maps.values()}
    unreadable = 0
    for parts, info in sorted(members.items()):
        if len(parts) != 2 or not parts[1].endswith(".json"):
            continue
        slug, filename = parts
        if slug.lower() not in known_slugs:
            continue
        if unreadable >= _MAX_UNREADABLE:
            break
        body = _read_member_json(zf, info)
        if filename == "drawing.json":
            if not isinstance(body, dict) or not isinstance(body.get("shapes"), list):
                unreadable += 1
                continue
            map_name = known_maps.get(str(body.get("map") or "").lower())
            if not map_name or lineups.slug(map_name) != slug.lower():
                unreadable += 1
                continue
            valid_shapes: list[dict[str, Any]] = []
            for shape in body["shapes"]:
                try:
                    valid_shapes.append(drawings.validate_shape(shape))
                except _UNREADABLE:
                    unreadable += 1
            if valid_shapes:
                parsed_drawings.append((map_name, valid_shapes))
            continue
        if len(parsed_lineups) >= _MAX_LINEUPS:
            break
        if not isinstance(body, dict):
            unreadable += 1
            continue
        try:
            raw, link_clip = lineup_codes.arrival(body, known_maps, kits)
        except _UNREADABLE:
            unreadable += 1
            continue
        if lineups.slug(raw["map"]) != slug.lower():
            unreadable += 1
            continue
        stem = filename[:-5]
        raw_images = body.get("images")
        pics = (
            [
                Path(str(p)).name
                for p in raw_images[:_MAX_PICTURES]
                if isinstance(p, str)
                and Path(p).name == p
                and (slug, p) in members
                and Path(p).suffix.lower() in _PICTURE_TYPES
            ]
            if isinstance(raw_images, list)
            else []
        )
        parsed_lineups.append((slug, stem, raw, link_clip, body, pics))
    return parsed_lineups, parsed_drawings, unreadable


def _inspect_candidate(
    zip_path: Path, where: str, lib: _Library, own_origin: str
) -> dict[str, Any] | None:
    try:
        size = zip_path.stat().st_size
    except OSError:
        return None
    if size <= 0 or size > _MAX_ZIP_BYTES:
        return None
    try:
        with zipfile.ZipFile(zip_path, "r") as zf:
            members = _archive_members(zf)
            if not members:
                return None
            manifest_info = members.get((_MANIFEST,))
            if manifest_info is not None:
                manifest = _read_member_json(zf, manifest_info)
                if isinstance(manifest, dict) and manifest.get("origin") == own_origin:
                    return None
            has_json = any(len(p) == 2 and p[1].endswith(".json") for p in members)
            if not has_json:
                return None
            entries, drawn, _ = _archive_entries(zf, members, lib.known_maps, lib.kits)
            if not entries and not drawn:
                return None
            taken: set[tuple[str, str, str]] = {
                lineup_codes.throw_key(raw) for _, _, raw, _, _, _ in entries
            }
            new_lineups = 0
            new_media = 0
            touched_maps: set[str] = set()
            for slug, stem, raw, link_clip, _, pics in entries:
                alike = lib.have.get(lineup_codes.same_key(raw), [])
                matched = lineup_codes.match_lineup(raw, alike, taken)
                if matched is None:
                    new_lineups += 1
                    touched_maps.add(raw["map"])
                else:
                    flags = lib.has_media.get(str(matched["id"]), set())
                    has_clip = (slug, f"{stem}.mp4") in members or link_clip is not None
                    if (has_clip and "clip" not in flags) or (pics and "images" not in flags):
                        new_media += 1
                        touched_maps.add(raw["map"])
            new_drawings = 0
            for map_name, shapes in drawn:
                existing = lib.drawings.get(map_name, [])
                added = sum(1 for shape in shapes if shape not in existing)
                if added:
                    new_drawings += added
                    touched_maps.add(map_name)
            if new_lineups == 0 and new_media == 0 and new_drawings == 0:
                return None
            return {
                "path": str(zip_path),
                "name": zip_path.name,
                "where": where,
                "newLineups": new_lineups,
                "newMedia": new_media,
                "newDrawings": new_drawings,
                "maps": sorted(touched_maps),
            }
    except _ZIP_ERRORS:
        return None


def find_imports(folders: list[tuple[str, Path]] | None = None) -> dict[str, Any]:
    """Scan common folders for lineup zip files with new lineups, skipping your own exports."""
    lib = _library_index()
    if not lib.known_maps or not lib.kits:
        return {"candidates": []}
    own_origin = _origin_id()
    found_zips: list[tuple[float, str, Path]] = []
    seen_files: set[str] = set()
    for label, folder in folders if folders is not None else _search_folders():
        try:
            zips = [p for p in folder.iterdir() if p.is_file() and p.suffix.lower() == ".zip"]
        except OSError:
            continue
        dated: list[tuple[float, Path]] = []
        for zip_path in zips:
            with contextlib.suppress(OSError):
                dated.append((zip_path.stat().st_mtime, zip_path))
        dated.sort(key=lambda item: item[0], reverse=True)
        for mtime, zip_path in dated[:_MAX_SCAN_PER_FOLDER]:
            key = str(zip_path.resolve()).lower()
            if key not in seen_files:
                seen_files.add(key)
                found_zips.append((mtime, label, zip_path))
    found_zips.sort(key=lambda item: item[0], reverse=True)

    candidates: list[dict[str, Any]] = []
    for _, where, zip_path in found_zips:
        candidate = _inspect_candidate(zip_path, where, lib, own_origin)
        if candidate is not None:
            candidates.append(candidate)
            if len(candidates) >= _MAX_CANDIDATES:
                break
    return {"candidates": candidates}


def _finite_float(val: Any) -> float | None:
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        return None
    num = float(val)
    return num if math.isfinite(num) else None


def _validated_clip_meta(raw_clip: Any) -> dict[str, Any]:
    meta: dict[str, Any] = {"source": "imported", "volume": 100.0}
    if not isinstance(raw_clip, dict):
        return meta
    src = str(raw_clip.get("source") or "").strip()
    if lineups.clip_site(src):
        meta["source"] = src
    vol = _finite_float(raw_clip.get("volume"))
    if vol is not None:
        meta["volume"] = round(max(0.0, min(200.0, vol)), 1)
    start = _finite_float(raw_clip.get("from"))
    end = _finite_float(raw_clip.get("to"))
    if (
        start is not None
        and end is not None
        and 0.0 <= start < end
        and round(end - start, 3) <= clips.LONGEST
    ):
        meta["from"] = start
        meta["to"] = end
    return meta


def _has_disk_room(folder: Path, needed: int) -> bool:
    try:
        return shutil.disk_usage(folder).free > needed + _DISK_HEADROOM_BYTES
    except OSError:
        return False


def _attach_bundled_clip(
    path: Path,
    zf: zipfile.ZipFile,
    info: zipfile.ZipInfo,
    raw_clip: Any,
    remaining_bytes: int,
) -> tuple[dict[str, Any] | None, int]:
    limit = min(_MAX_VIDEO_BYTES, remaining_bytes)
    if limit <= 12 or info.file_size > limit or not _has_disk_room(path.parent, info.file_size):
        return None, 0
    video = path.with_suffix(".mp4")
    with lineup_files.MOVING:
        stored = jsonstore.read_json(str(path), None)
        if not isinstance(stored, dict) or video.is_file():
            return None, 0
        meta = _validated_clip_meta(raw_clip)
        fd, tmp_name = tempfile.mkstemp(prefix=".clip-import-", suffix=".mp4", dir=str(path.parent))
        tmp = Path(tmp_name)
        written = 0
        try:
            with os.fdopen(fd, "wb") as out_fh, zf.open(info, "r") as in_fh:
                head = in_fh.read(min(_CHUNK_BYTES, limit + 1))
                if not _looks_like_mp4(head) or len(head) > limit:
                    out_fh.close()
                    tmp.unlink(missing_ok=True)
                    return None, 0
                out_fh.write(head)
                written = len(head)
                while chunk := in_fh.read(_CHUNK_BYTES):
                    written += len(chunk)
                    if written > limit:
                        out_fh.close()
                        tmp.unlink(missing_ok=True)
                        return None, 0
                    out_fh.write(chunk)
            jsonstore.patiently(partial(tmp.replace, video))
        except _ZIP_ERRORS:
            with contextlib.suppress(OSError):
                tmp.unlink(missing_ok=True)
            return None, 0
        except Exception:
            with contextlib.suppress(OSError):
                tmp.unlink(missing_ok=True)
            raise
        stored["clip"] = meta
        stored.pop("cut", None)
        lineup_files.gone(path.with_suffix(".failed"))
        if not jsonstore.write_atomic(str(path), stored, prefix=".lineup-"):
            msg = f"Couldn't update {path} with its clip."
            raise lineup_store.UnwrittenError(msg)
        return _shown_from_disk(stored, path), written


def _store_updated_lineup(path: Path, stored: dict[str, Any]) -> None:
    if not jsonstore.write_atomic(str(path), stored, prefix=".lineup-"):
        msg = f"Couldn't update {path} with its pictures."
        raise lineup_store.UnwrittenError(msg)


def _attach_bundled_pictures(
    path: Path,
    zf: zipfile.ZipFile,
    members: dict[tuple[str, ...], zipfile.ZipInfo],
    slug: str,
    pics: list[str],
    *,
    remaining_bytes: int,
) -> tuple[dict[str, Any] | None, int]:
    if not pics or remaining_bytes <= 0:
        return None, 0
    with lineup_files.MOVING:
        stored = jsonstore.read_json(str(path), None)
        if not isinstance(stored, dict):
            return None, 0
        existing = stored.get("images")
        if isinstance(existing, list) and any((path.parent / str(n)).is_file() for n in existing):
            return None, 0
        kept_names: list[str] = []
        written: list[Path] = []
        used = 0
        try:
            for pic_name in pics[:_MAX_PICTURES]:
                info = members.get((slug, pic_name))
                if info is None:
                    continue
                cap = min(_MAX_IMAGE_BYTES, remaining_bytes - used)
                if cap <= 0 or not _has_disk_room(path.parent, info.file_size):
                    continue
                data = _read_member_bytes(zf, info, cap)
                if data is None or not _looks_like_image(pic_name, data):
                    continue
                ext = Path(pic_name).suffix.lower()
                out_name = f"{stored['id']}-pic-{secrets.token_hex(3)}{ext}"
                out = path.parent / out_name
                fd, tmp_name = tempfile.mkstemp(
                    prefix=".pic-import-", suffix=ext, dir=str(path.parent)
                )
                tmp = Path(tmp_name)
                try:
                    with os.fdopen(fd, "wb") as fh:
                        fh.write(data)
                    jsonstore.patiently(partial(tmp.replace, out))
                except Exception:
                    with contextlib.suppress(OSError):
                        tmp.unlink(missing_ok=True)
                    raise
                written.append(out)
                kept_names.append(out_name)
                used += len(data)
            if not kept_names:
                return None, 0
            stored["images"] = kept_names
            _store_updated_lineup(path, stored)
        except Exception:
            lineup_files.gone(*written, owner=path)
            raise
        return _shown_from_disk(stored, path), used


def _shown_from_disk(stored: dict[str, Any], path: Path) -> dict[str, Any]:
    shown = dict(stored)
    video = path.with_suffix(".mp4")
    clip = lineups.clip_of(shown)
    if clip and video.is_file():
        shown["clip"] = {**clip, "file": str(video)}
    raw_imgs = shown.get("images")
    names = [n for n in raw_imgs if isinstance(n, str)] if isinstance(raw_imgs, list) else []
    shown["images"] = [str(path.parent / name) for name in names]
    shown["saved"] = path.stat().st_mtime
    return shown


@dataclass
class _ImportRun:
    added: list[dict[str, Any]] = field(default_factory=list)
    updated: list[dict[str, Any]] = field(default_factory=list)
    drawings: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    shapes_added: int = 0
    already: int = 0
    unreadable: int = 0
    unwritten: int = 0
    cutting: int = 0
    budget: list[float] = field(default_factory=lambda: [clip_queue.CUT_SECS])

    def places(self) -> set[str]:
        return {item["map"] for item in self.added + self.updated} | set(self.drawings)

    def summary(self, name: str) -> str:
        bits: list[str] = []
        if self.added:
            bits.append(_counted(len(self.added), "lineup"))
        if self.shapes_added:
            bits.append(_counted(self.shapes_added, "drawing shape"))
        if bits:
            places = self.places()
            where = f" to {next(iter(places))}" if len(places) == 1 else ""
            head = f"Imported {' and '.join(bits)}{where} from {name}."
        elif self.updated:
            head = (
                f"Added media to {_counted(len(self.updated), 'lineup')} "
                f"you already had from {name}."
            )
        else:
            return f"You already have everything in {name}."
        notes = [head]
        if bits and self.updated:
            notes.append(f"Updated media on {len(self.updated)} you already had.")
        if self.already:
            notes.append(f"Skipped {self.already} you already had.")
        if self.unreadable:
            notes.append(f"Skipped {self.unreadable} unreadable.")
        if self.unwritten:
            notes.append(f"Couldn't save {self.unwritten}.")
        if self.cutting:
            clip = "clip is" if self.cutting == 1 else "clips are"
            notes.append(f"{self.cutting} {clip} cutting in the background.")
        return " ".join(notes)


def import_zip(source: Any, *, small: bool = False) -> dict[str, Any]:
    """Import new lineups, bundled clips, pictures, and map drawings from a zip at `source`."""
    raw_src = str(source or "").strip()
    if not raw_src:
        msg = "Choose a lineup zip file to import."
        raise LineupError(msg)
    zip_path = Path(raw_src)
    try:
        if not zip_path.is_file():
            msg = f"Couldn't find {zip_path.name}."
            raise LineupError(msg)
        size = zip_path.stat().st_size
    except OSError as e:
        msg = f"Couldn't read {zip_path.name}."
        raise LineupError(msg) from e
    if size > _MAX_ZIP_BYTES:
        msg = f"{zip_path.name} is too large to import."
        raise LineupError(msg)

    lib = _library_index()
    if not lib.known_maps or not lib.kits:
        msg = "Overseer couldn't load the maps and agents to check that file against. Try again."
        raise LineupError(msg)

    try:
        zf = zipfile.ZipFile(zip_path, "r")
    except _ZIP_ERRORS as e:
        msg = f"{zip_path.name} isn't a valid zip file."
        raise LineupError(msg) from e

    run = _ImportRun()
    remaining_bytes = _MAX_EXTRACT_BYTES
    with zf:
        members = _archive_members(zf)
        entries, drawn, unreadable = _archive_entries(zf, members, lib.known_maps, lib.kits)
        run.unreadable += unreadable
        taken: set[tuple[str, str, str]] = {
            lineup_codes.throw_key(raw) for _, _, raw, _, _, _ in entries
        }
        for slug, stem, raw, link_clip, body, pics in entries:
            alike = lib.have.setdefault(lineup_codes.same_key(raw), [])
            try:
                saved = lineup_codes.match_lineup(raw, alike, taken)
                is_new = saved is None
                if saved is None:
                    saved = lineup_store.save(raw)
                    alike.append(saved)
            except (lineup_store.UnwrittenError, OSError) as e:
                LOG.warning("couldn't save imported lineup from %s: %r", zip_path.name, e)
                run.unwritten += 1
                continue
            except _UNREADABLE:
                run.unreadable += 1
                continue

            path = lineups.folder_of(saved["map"]) / f"{saved['id']}.json"
            got: dict[str, Any] | None = None
            mp4_info = members.get((slug, f"{stem}.mp4"))
            if mp4_info is not None and not path.with_suffix(".mp4").is_file():
                with contextlib.suppress(LineupError, OSError):
                    got, used = _attach_bundled_clip(
                        path, zf, mp4_info, body.get("clip"), remaining_bytes
                    )
                    remaining_bytes = max(0, remaining_bytes - used)
            elif link_clip is not None and not lineups.clip_of(saved):
                with contextlib.suppress(LineupError, OSError):
                    cut = lineup_store.add_clip(path, link_clip, run.budget, small=small)
                    if cut is not None:
                        got = cut
                        run.cutting += 1
            if pics:
                with contextlib.suppress(LineupError, OSError):
                    with_pics, used = _attach_bundled_pictures(
                        path, zf, members, slug, pics, remaining_bytes=remaining_bytes
                    )
                    remaining_bytes = max(0, remaining_bytes - used)
                    if with_pics is not None:
                        got = with_pics

            final = got or saved
            if got is not None:
                alike[:] = [final if one is saved else one for one in alike]
            if is_new:
                run.added.append(final)
            elif got is not None:
                run.updated.append(final)
            else:
                run.already += 1

        for map_name, shapes in drawn:
            try:
                merged, added_count = drawings.merge(map_name, shapes)
            except (LineupError, OSError) as e:
                LOG.warning("couldn't merge drawings for %s: %r", map_name, e)
                run.unwritten += 1
                continue
            if added_count:
                run.drawings[map_name] = merged["shapes"]
                run.shapes_added += added_count

    if not run.added and not run.updated and not run.shapes_added and not run.already:
        if run.unwritten:
            msg = "The lineups in that zip couldn't be saved. Check that the drive isn't full."
            raise lineup_store.UnwrittenError(msg)
        msg = f"{zip_path.name} doesn't contain any Overseer lineups or drawings."
        raise LineupError(msg)

    places = run.places()
    return {
        "added": run.added + run.updated,
        "drawings": run.drawings,
        "map": next(iter(places)) if len(places) == 1 else None,
        "cutting": run.cutting,
        "said": run.summary(zip_path.name),
    }


def _self_check() -> None:
    from unittest import mock

    fake_mp4 = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom"
    fake_png = b"\x89PNG\r\n\x1a\n" + b"\x00" * 32
    kit = {"name": "Brimstone", "abilities": [{"name": "Incendiary"}]}
    molly = {
        "map": "Ascent",
        "agent": "Brimstone",
        "ability": "Incendiary",
        "title": "A Default",
        "stand": [0.2, 0.7],
        "land": [0.6, 0.2],
    }
    shape = {"kind": "circle", "colour": "#FF4655", "a": [0.4, 0.4], "b": [0.5, 0.5]}

    with tempfile.TemporaryDirectory() as tmp_str:
        tmp = Path(tmp_str)
        mine_root = tmp / "mine"
        friend_root = tmp / "friend"
        downloads = tmp / "downloads"
        downloads.mkdir()
        origin_a = tmp / "origin-a.json"
        origin_b = tmp / "origin-b.json"

        patches = (
            mock.patch("atlas.maps", return_value=[{"name": "Ascent"}]),
            mock.patch("atlas.agents", return_value=[kit]),
            mock.patch("lineups._CLIP_HOSTS", frozenset({"localhost"})),
        )
        with patches[0], patches[1], patches[2]:
            # Build friend's lineup + mp4 + png + drawing and export it.
            with (
                mock.patch("lineups.ROOT", friend_root),
                mock.patch(f"{__name__}._ORIGIN_FILE", origin_b),
            ):
                saved = lineup_store.save(molly)
                folder = friend_root / "ascent"
                (folder / f"{saved['id']}.mp4").write_bytes(fake_mp4)
                pic_name = f"{saved['id']}-pic-abc123.png"
                (folder / pic_name).write_bytes(fake_png)
                raw = present(lineups.read(folder / f"{saved['id']}.json"))
                raw["images"] = [pic_name]
                raw["clip"] = {"source": "https://localhost/v", "from": 1.0, "to": 5.0}
                jsonstore.write_atomic(str(folder / f"{saved['id']}.json"), raw, prefix=".test-")
                drawings.save("Ascent", [shape])
                friend_zip = downloads / "friend-pack.zip"
                exported = export_zip(friend_zip)
                check(
                    exported["counts"] == {"lineups": 1, "clips": 1, "pictures": 1, "drawings": 1}
                )

            # On my machine: export my own lineup to Downloads too, and verify
            # find_imports skips my own export and finds friend's zip!
            with (
                mock.patch("lineups.ROOT", mine_root),
                mock.patch(f"{__name__}._ORIGIN_FILE", origin_a),
            ):
                mine = {**molly, "title": "My Own Molly", "stand": [0.1, 0.9]}
                lineup_store.save(mine)
                my_zip = downloads / "my-backup.zip"
                export_zip(my_zip)
                moved_copy = downloads / "renamed-copy-of-mine.zip"
                moved_copy.write_bytes(my_zip.read_bytes())

                found = find_imports([("Downloads", downloads)])["candidates"]
                check([c["name"] for c in found] == ["friend-pack.zip"], found)
                check(found[0]["newLineups"] == 1 and found[0]["newDrawings"] == 1, found)

                # Import friend's zip: clip, picture, and drawing arrive immediately.
                got = import_zip(friend_zip)
                check(len(got["added"]) == 1, got)
                imported = got["added"][0]
                check(Path(imported["clip"]["file"]).is_file(), imported)
                check(len(imported["images"]) == 1 and Path(imported["images"][0]).is_file())
                check(len(drawings.listing()["Ascent"]) == 1)

                # After importing, friend's zip has nothing new, so find_imports skips it too.
                check(find_imports([("Downloads", downloads)])["candidates"] == [])

                # Zip slip / corrupt archive are refused cleanly.
                bad_zip = downloads / "evil.zip"
                with zipfile.ZipFile(bad_zip, "w") as zf:
                    zf.writestr("../escape.json", "{}")
                refused(partial(import_zip, bad_zip), LineupError, "zip slip was accepted")

                # A corrupt deflate stream in Downloads must not break find_imports.
                corrupt_zip = downloads / "corrupt-deflate.zip"
                with zipfile.ZipFile(corrupt_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                    zf.writestr("ascent/broken.json", json.dumps(molly) * 8)
                raw_bytes = bytearray(corrupt_zip.read_bytes())
                # Flip bytes inside the deflated payload (after the 30-byte local header + name).
                for idx in range(60, min(90, len(raw_bytes))):
                    raw_bytes[idx] ^= 0xFF
                corrupt_zip.write_bytes(bytes(raw_bytes))
                check(find_imports([("Downloads", downloads)])["candidates"] == [])

                # Bundled clips with NaN/Infinity/reversed times or huge volume are sanitized.
                weird_zip = downloads / "weird-clip.zip"
                weird_lineup = {
                    **molly,
                    "title": "Weird Clip",
                    "stand": [0.3, 0.3],
                    "clip": {"source": "https://127.0.0.1/v", "from": 50.0, "to": 10.0},
                }
                raw_weird = json.dumps(weird_lineup).replace("50.0", "NaN").replace("10.0", "1e9")
                with zipfile.ZipFile(weird_zip, "w") as zf:
                    zf.writestr("ascent/weird.json", raw_weird)
                    zf.writestr("ascent/weird.mp4", fake_mp4)
                weird_out = import_zip(weird_zip)
                weird_clip = weird_out["added"][0]["clip"]
                check(weird_clip["source"] == "imported", weird_clip)
                check("from" not in weird_clip and "to" not in weird_clip, weird_clip)
                check(weird_clip["volume"] == 100.0, weird_clip)
                # Ensure the stored file is strict RFC 8259 JSON (no NaN/Infinity).
                stored_weird = jsonstore.read_json(
                    str(mine_root / "ascent" / f"{weird_out['added'][0]['id']}.json"), None
                )
                json.dumps(stored_weird, allow_nan=False)

                # Dotted export destinations keep their full stem when appending .zip.
                dotted = export_zip(tmp / "my.lineups")
                check(Path(dotted["path"]).name == "my.lineups.zip", dotted)

                # Deleting own export and receiving a friend's zip at the same path still finds it.
                my_zip.unlink()
                my_zip.write_bytes(friend_zip.read_bytes())
                # Remove the previously imported friend lineup so friend_zip counts as new again.
                for p in (mine_root / "ascent").glob("*"):
                    if p.name.startswith(imported["id"]):
                        p.unlink()
                re_found = find_imports([("Downloads", downloads)])["candidates"]
                check(any(c["name"] == "my-backup.zip" for c in re_found), re_found)

    print("lineup_archive self-check OK (export, auto-find, import, sanitize, corrupt deflate)")


if __name__ == "__main__":
    logging.disable()
    _self_check()
