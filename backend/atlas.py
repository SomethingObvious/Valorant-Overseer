# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The maps and abilities the Lineups screen draws from, with their pictures on this PC."""

from __future__ import annotations

import contextlib
import logging
import os
import re
import threading
import time
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import overseerlog
import valapi
from common import jsonstore
from common.check import check
from common.png import is_whole, save_png

import lineups

LOG = overseerlog.get_logger("lineups")

_MINIMAPS = Path(jsonstore.data_path("minimaps"))
_CHANGES = _MINIMAPS / "changes.json"
# How long a saved minimap is trusted, so a window left open across a patch
# still fetches a redrawn one.
_FRESH = 3600.0
# When each minimap that couldn't be checked may be asked about again.
_UNCHECKED: dict[str, float] = {}
_ICONS = Path(jsonstore.data_path("abilities"))
_KEYS = {"Grenade": "C", "Ability1": "Q", "Ability2": "E", "Ultimate": "X"}
_SLOT_BY_KEY = {key: slot for slot, key in _KEYS.items()}
_POOL = ThreadPoolExecutor(max_workers=4, thread_name_prefix="lineups")
# Held while the pictures are looked at and what changed is written down.
_MAPS = threading.Lock()


def _image(url: str | None, path: Path) -> str | None:
    if is_whole(path):
        return str(path)
    if not url:
        return None
    try:
        save_png(url, path)
    except (OSError, ValueError) as e:
        LOG.warning("could not fetch %s to %s: %r", url, path, e)
        return None
    return str(path)


def _pixels(path: Path) -> bytes:
    read: list[bytes] = []
    jsonstore.patiently(lambda: read.append(path.read_bytes()))
    data = read[0]
    header, packed, at = b"", [], 8
    while at + 8 <= len(data):
        size = int.from_bytes(data[at : at + 4], "big")
        kind, body = data[at + 4 : at + 8], data[at + 8 : at + 8 + size]
        if kind == b"IHDR":
            header = body
        elif kind == b"IDAT":
            packed.append(body)
        at += 12 + size
    try:
        return header + zlib.decompress(b"".join(packed))
    except zlib.error:
        return data


def _differ(old: bytes | Path, new: Path) -> bool:
    # One that can't be read may well differ, and asking for a look at its
    # lineups costs less than never saying that the map changed.
    try:
        return (_pixels(old) if isinstance(old, Path) else old) != _pixels(new)
    except OSError as e:
        LOG.warning("could not compare %s with the picture before it: %r", new, e)
        return True


def _redrawn(url: str, path: Path) -> bool:
    # valorant-api can redraw a minimap without the game's build changing, so
    # a saved one is asked about again hourly. The file's time is when it was
    # last known to be current.
    saved = path.stat().st_mtime
    if 0 <= time.time() - saved < _FRESH or time.monotonic() < _UNCHECKED.get(url, 0.0):
        return False
    try:
        before = _pixels(path)
        if not save_png(url, path, since=saved):
            path.touch()
            return False
    except (OSError, ValueError) as e:
        LOG.warning("could not check %s for a redrawn %s: %r", url, path, e)
        _UNCHECKED[url] = time.monotonic() + valapi.RETRY_SECS
        return False
    return _differ(before, path)


def _minimap(
    url: str | None, name: str, build: str | None, noted: float = 0.0
) -> tuple[str | None, bool, list[Path]]:
    # The picture, whether the map changed since `noted`, and the older
    # pictures, which are the only sign of the change until it's written down.
    file = f"{lineups.slug(name)}.png"
    if not build:
        return _image(url, _MINIMAPS / file), False, []
    wanted = _MINIMAPS / lineups.slug(build) / file
    new = not is_whole(wanted)
    redrawn = not new and bool(url) and _redrawn(str(url), wanted)
    copies = sorted(_MINIMAPS.glob(f"**/{file}"), key=lambda p: p.stat().st_mtime)
    got = _image(url, wanted)
    if not got:
        return next((str(c) for c in reversed(copies) if is_whole(c)), None), False, []
    before = [c for c in copies if c != wanted]
    unsaid = bool(before) and (new or noted < wanted.stat().st_birthtime)
    return got, redrawn or (unsaid and _differ(before[-1], wanted)), before


def _where(m: dict[str, Any], at: dict[str, Any]) -> list[float]:
    # valorant-api's own formula: the world's y runs across the minimap and
    # its x runs down.
    x = float(at.get("y") or 0) * float(m["xMultiplier"]) + float(m["xScalarToAdd"])
    y = float(at.get("x") or 0) * float(m["yMultiplier"]) + float(m["yScalarToAdd"])
    return [round(x, 4), round(y, 4)]


def maps() -> list[dict[str, Any]]:
    """Every map with bomb sites: its minimap, sites, callouts and when the minimap changed."""
    with _MAPS:
        return _maps()


def _plan(m: dict[str, Any], minimap: str | None) -> dict[str, Any]:
    callouts = m.get("callouts") or []
    spawns = {
        c.get("superRegionName"): _where(m, c.get("location") or {})
        for c in callouts
        if c.get("regionName") == "Spawn"
    }
    return {
        "name": m["displayName"],
        "minimap": minimap,
        "sites": re.findall(r"[A-C](?=[/ ])", m.get("tacticalDescription") or ""),
        "callouts": [
            {
                "name": f"{c.get('superRegionName')} {c.get('regionName')}".strip(),
                "at": _where(m, c.get("location") or {}),
            }
            for c in callouts
            if c.get("regionName") and "Spawn" not in (c.get("regionName") or "")
        ],
        "scale": abs(float(m["xMultiplier"])),
        "attack": spawns.get("Attacker Side"),
        "defend": spawns.get("Defender Side"),
    }


def _maps() -> list[dict[str, Any]]:
    standard = [
        m
        for m in valapi.get("maps") or []
        if m.get("tacticalDescription") and m.get("displayIcon") and m.get("xMultiplier")
    ]
    build = (valapi.get("version") or {}).get("version")
    held = False
    try:
        changes = jsonstore.read_json(str(_CHANGES), {})
    except OSError as e:
        # Not written this time either, since that would drop its other maps.
        LOG.warning("%s is in use, so no map shows as changed: %r", _CHANGES, e)
        changes, held = {}, True
    if not isinstance(changes, dict):
        changes = {}

    def one(m: dict[str, Any]) -> tuple[dict[str, Any], bool, list[Path]]:
        name = m["displayName"]
        noted = changes.get(name)
        noted = float(noted) if isinstance(noted, (int, float)) else 0.0
        minimap, changed, before = _minimap(m.get("displayIcon"), name, build, noted)
        return _plan(m, minimap), changed, before

    plans = []
    for plan, changed, before in _POOL.map(one, standard):
        said = True
        if changed:
            changes[plan["name"]] = time.time()
            said = not held and jsonstore.write_atomic(str(_CHANGES), changes, prefix=".changes-")
        for old in before if said else []:
            # One that is in use goes at the next look instead.
            with contextlib.suppress(OSError):
                old.unlink(missing_ok=True)
                if old.parent != _MINIMAPS:
                    old.parent.rmdir()
        plan["changed"] = changes.get(plan["name"])
        plans.append(plan)
    return sorted(plans, key=lambda m: m["name"])


def agents() -> list[dict[str, Any]]:
    """Every agent and the four abilities a lineup can be for, with their icons on disk."""
    out = []
    for a in valapi.get("agents?isPlayableCharacter=true") or []:
        name = a.get("displayName")
        if not name:
            continue
        kit = [ab for ab in a.get("abilities") or [] if ab.get("slot") in _KEYS]
        kit.sort(key=lambda ab: "CQEX".index(_KEYS[ab["slot"]]))
        out.append(
            {
                "name": name,
                "abilities": [
                    {
                        "slot": ab["slot"],
                        "key": _KEYS[ab["slot"]],
                        "name": ab.get("displayName"),
                        "icon": f"{lineups.slug(name)}-{ab['slot'].lower()}",
                        "_url": ab.get("displayIcon"),
                    }
                    for ab in kit
                ],
            }
        )
    kits = [ab for a in out for ab in a["abilities"]]
    for ab, icon in zip(kits, _POOL.map(_icon, kits), strict=True):
        ab.pop("_url")
        ab["icon"] = icon
    return sorted(out, key=lambda a: a["name"])


def ability_icon(agent: str | None, key: str, name: str | None = None) -> str | None:
    """Return a cached ability icon's path on disk, or None when it hasn't been fetched yet."""
    if not agent or key not in _SLOT_BY_KEY:
        return None
    prefix = f"{lineups.slug(agent)}-{_SLOT_BY_KEY[key].lower()}"
    if name:
        wanted = _ICONS / f"{prefix}-{lineups.slug(name)}.png"
        if is_whole(wanted):
            return str(wanted)
    return next((str(p) for p in sorted(_ICONS.glob(f"{prefix}-*.png")) if is_whole(p)), None)


def _icon(ability: dict[str, Any]) -> str | None:
    # The ability's name is in the file's, so a reworked one gets its new icon.
    place = ability["icon"]
    wanted = _ICONS / f"{place}-{lineups.slug(str(ability['name'] or ''))}.png"
    if is_whole(wanted):
        return str(wanted)
    older = sorted(p for p in _ICONS.glob(f"{place}*.png") if p != wanted)
    got = _image(ability["_url"], wanted)
    if not got:
        return str(older[-1]) if older else None
    for path in older:
        with contextlib.suppress(OSError):
            path.unlink()
    return got


def _check_icons() -> None:
    from unittest import mock

    def fake_png(_url: str, path: Path) -> bool:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"IEND")
        return True

    def ability(name: str) -> dict[str, Any]:
        return {"icon": "sova-grenade", "name": name, "_url": "u"}

    old = _ICONS / "sova-grenade.png"
    old.parent.mkdir(parents=True)
    old.write_bytes(b"x")
    with mock.patch(f"{__name__}.save_png", side_effect=OSError("down")):
        check(_icon(ability("Owl Drone")) == str(old), "the saved icon stands in")
    with mock.patch(f"{__name__}.save_png", side_effect=fake_png) as fetched:
        named = _icon(ability("Owl Drone"))
        check(named == _icon(ability("Owl Drone")) and fetched.call_count == 1)
        Path(str(named)).write_bytes(bytes(40))
        check(named == _icon(ability("Owl Drone")) and fetched.call_count == 2, "zeros stayed")
        reworked = _icon(ability("Crow Drone"))
    check(reworked != named and list(_ICONS.iterdir()) == [Path(str(reworked))], "one icon each")


def _png(pixels: bytes, level: int = 6) -> bytes:
    def chunk(kind: bytes, body: bytes) -> bytes:
        crc = zlib.crc32(kind + body).to_bytes(4, "big")
        return len(body).to_bytes(4, "big") + kind + body + crc

    header = (2).to_bytes(4, "big") * 2 + bytes([8, 0, 0, 0, 0])
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(pixels, level))
        + chunk(b"IEND", b"")
    )


_ASCENT = {
    "xMultiplier": 7e-05,
    "yMultiplier": -7e-05,
    "xScalarToAdd": 0.813895,
    "yScalarToAdd": 0.573242,
}


def _check_minimaps(kept: Path) -> None:
    from unittest import mock

    (kept / "corrode.png").write_bytes(_png(b"old map"))
    served = {"a": _png(b"old map", 9), "b": _png(b"new map"), "c": _png(b"newer map")}
    asked: list[str] = []

    def fake_png(url: str, path: Path, since: float | None = None) -> bool:
        if url == "down":
            raise OSError(url)
        asked.append(url)
        if since and url == "same":
            return False
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(served[url])
        return True

    noted: list[Any] = [None]

    def look(url: str, build: str) -> tuple[str, bool]:
        # The map's picture, and whether this look found it changed.
        listed = {**_ASCENT, "displayName": "Corrode", "displayIcon": url}
        listed["tacticalDescription"] = "A/B Sites"
        answers = {"maps": [listed], "version": {"version": build}}
        with mock.patch.object(valapi, "get", side_effect=answers.get):
            (plan,) = maps()
        noted.append(plan["changed"])
        return str(plan["minimap"]), noted[-1] != noted[-2]

    with (
        mock.patch(f"{__name__}._MINIMAPS", kept),
        mock.patch(f"{__name__}._CHANGES", kept / "changes.json"),
        mock.patch(f"{__name__}.save_png", side_effect=fake_png),
    ):
        first, changed = look("a", "13.08.00.1")
        check(not changed, "the same picture packed again is not a change")
        check(Path(first).read_bytes() == served["a"])
        check(not (kept / "corrode.png").exists())
        check(look("down", "13.09.00.2") == (first, False))
        broken = kept / "13-09-00-2" / "corrode.png"
        broken.parent.mkdir(exist_ok=True)
        broken.write_bytes(served["b"][:-20])
        check(look("down", "13.09.00.2") == (first, False), "a broken minimap was shown")
        broken.unlink()
        dates = kept / "changes.json"
        dates.write_text('{"Bind": 5}', encoding="utf-8")
        with mock.patch("common.jsonstore.read_json", side_effect=PermissionError("held")):
            look("b", "13.09.00.2")
        check(
            jsonstore.read_json(str(dates), None) == {"Bind": 5}, "a held list lost its other maps"
        )
        with mock.patch("common.jsonstore.write_atomic", return_value=False):
            look("b", "13.09.00.2")
        noted.append(None)
        second, changed = look("b", "13.09.00.2")
        check(changed and Path(second).read_bytes() == served["b"], "a change was never noted")
        check(not Path(first).parent.exists())
        check(look("c", "13.09.00.2") == (second, False))
        check(asked == ["a", "b"], "a minimap saved this hour isn't asked about")
        hour_ago = time.time() - _FRESH - 1
        os.utime(second, (hour_ago, hour_ago))
        check(look("same", "13.09.00.2") == (second, False))
        touched = Path(second).stat().st_mtime
        check(touched > hour_ago + 1, "unchanged, so asked again later")
        os.utime(second, (hour_ago, hour_ago))
        third, changed = look("c", "13.09.00.2")
        check(changed and third == second, "redrawn within one build")
        check(Path(third).read_bytes() == served["c"])
        os.utime(third, (hour_ago, hour_ago))
        with mock.patch(f"{__name__}.save_png", side_effect=OSError("hung")) as hung:
            for _ in range(2):
                check(look("d", "13.09.00.2") == (third, False))
        check(hung.call_count == 1, "a server that hangs was asked again at once")
        with Path(third).open("rb"):
            fourth, changed = look("a", "13.10.00.1")
            check(changed and Path(third).exists(), "a map in use hid what changed")
            check(look("a", "13.10.00.1") == (fourth, False), "one change was noted twice")
        check(look("a", "13.10.00.1") == (fourth, False))
        check(not Path(third).exists(), "and was never cleaned up")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    check(_where(_ASCENT, {"x": 6153.585, "y": -6626.2114}) == [0.3501, 0.1425])
    with tempfile.TemporaryDirectory() as tmp:
        _check_minimaps(Path(tmp))
    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch(f"{__name__}._ICONS", Path(tmp) / "icons"),
    ):
        _check_icons()
    print("atlas self-check OK (map points, redrawn minimaps, icons)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
