# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The shapes you draw over each map, kept in its folder in `lineups/`."""

from __future__ import annotations

import logging
import re
import shutil
import time
from functools import partial
from pathlib import Path
from typing import Any

import overseerlog
import valapi
from common import jsonstore
from common.check import check, refused

import lineups
from lineups import LineupError

LOG = overseerlog.get_logger("lineups")

_KINDS = ("rect", "circle", "oval", "cone", "triangle", "text", "textbox", "brush")
_MOST_POINTS = 4000
_COLOUR = re.compile(r"^#[0-9A-Fa-f]{6}$")


def _drawn(path: Path) -> dict[str, Any] | None:
    kept = jsonstore.read_json(str(path), None)
    if not isinstance(kept, dict) or not lineups.at_home(path, kept.get("map")):
        return None
    return kept if isinstance(kept.get("shapes"), list) else None


def _map_in(path: Path) -> str | None:
    # A map newer than valorant-api's list is guessed from its folder.
    folder = path.parent.name
    listed = [str(m.get("displayName") or "") for m in valapi.get("maps") or []]
    names = [*listed, folder.replace("-", " ").title()]
    return next((name for name in names if lineups.at_home(path, name)), None)


def listing() -> dict[str, Any]:
    """Return the shapes drawn on each map, by map name, or "unreadable" for ones in use."""
    out: dict[str, Any] = {}
    for path in sorted(lineups.ROOT.glob("*/drawing.json")):
        try:
            kept = _drawn(path)
        except OSError as e:
            LOG.warning("couldn't read %s, which another program has open: %r", path, e)
            # Left out, the map would look empty, and be saved over as that.
            if name := _map_in(path):
                out[name] = "unreadable"
            continue
        if kept is None:
            LOG.warning("left out %s, which isn't a drawing saved here", path)
        else:
            out[str(kept["map"])] = kept["shapes"]
    return out


def _within(raw: Any, low: float, high: float, places: int, refusal: str) -> float:
    try:
        return round(min(high, max(low, float(raw))), places)
    except (TypeError, ValueError) as e:
        raise LineupError(refusal) from e


def validate_shape(raw: Any) -> dict[str, Any]:
    """Validate and normalize one drawn shape, raising LineupError if invalid."""
    if not isinstance(raw, dict) or raw.get("kind") not in _KINDS:
        msg = "A shape is a rectangle, a circle, an oval, a cone, a triangle, text or a stroke."
        raise LineupError(msg)
    colour = str(raw.get("colour") or "")
    if not _COLOUR.match(colour):
        msg = f"{colour or 'An empty colour'} isn't a colour like #FF4655."
        raise LineupError(msg)
    start, end = (
        lineups.point(raw.get("a"), "a shape starts"),
        lineups.point(raw.get("b"), "a shape ends"),
    )
    if start is None or end is None:
        msg = "A shape needs both of its points."
        raise LineupError(msg)
    spread = _within(
        raw.get("spread") or 60, 5.0, 180.0, 1, "A cone's width is in degrees, like 60."
    )
    solid = raw.get("opacity")
    opacity = _within(
        1.0 if solid is None else solid, 0.1, 1.0, 2, "A shape's opacity is a fraction, like 0.5."
    )
    kept = {
        "kind": raw["kind"],
        "colour": colour.upper(),
        "a": start,
        "b": end,
        "spread": spread,
        "opacity": opacity,
    }
    if raw["kind"] == "text":
        words = " ".join(str(raw.get("text") or "").split())[:60]
        if not words:
            msg = "A label on the map needs some words."
            raise LineupError(msg)
        kept["text"] = words
    if raw["kind"] == "textbox":
        lines = [" ".join(line.split()) for line in str(raw.get("text") or "").splitlines()]
        kept["text"] = "\n".join(lines).strip("\n")[:400]
    if raw["kind"] == "brush":
        points = lineups.points(raw.get("points"))
        if not 2 <= len(points) <= _MOST_POINTS:
            msg = f"A stroke has 2 to {_MOST_POINTS} points, not {len(points)}."
            raise LineupError(msg)
        refusal = "A stroke's width is a share of the map, like 0.008."
        kept["points"] = points
        kept["width"] = _within(raw.get("width") or 0.008, 0.001, 0.06, 4, refusal)
    return kept


def save(map_name: Any, shapes: Any) -> dict[str, Any]:
    """Keep a map's shapes, all of them at once, the way the window has them."""
    folder = lineups.folder_of(map_name)
    if not isinstance(shapes, list):
        msg = "The shapes didn't come through as a list."
        raise LineupError(msg)
    kept = {"map": str(map_name), "shapes": [validate_shape(s) for s in shapes]}
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / "drawing.json"
    try:
        strange = path.exists() and _drawn(path) is None and path.exists()
    except OSError as e:
        msg = (
            f"Couldn't read the shapes saved for {map_name}, as another program has them open. "
            "Close it and try again."
        )
        raise LineupError(msg) from e
    if strange:
        # Something listing() leaves out, so the window showed an empty map.
        aside = f"{path}.unreadable-{time.strftime('%Y%m%d-%H%M%S')}"
        jsonstore.patiently(lambda: path.rename(aside))
        LOG.warning("%s wasn't a drawing Overseer reads, so it is now %s", path, aside)
    if not jsonstore.write_atomic(str(path), kept, prefix=".drawing-"):
        msg = f"Couldn't write the shapes for {map_name}."
        raise LineupError(msg)
    return kept


def merge(map_name: Any, shapes: Any) -> tuple[dict[str, Any], int]:
    """Append validated `shapes` not already on `map_name`, returning the map and added count."""
    if not isinstance(shapes, list):
        msg = "The shapes didn't come through as a list."
        raise LineupError(msg)
    clean = [validate_shape(s) for s in shapes]
    folder = lineups.folder_of(map_name)
    path = folder / "drawing.json"
    existing: list[dict[str, Any]] = []
    if path.exists():
        try:
            kept = _drawn(path)
        except OSError as e:
            msg = (
                f"Couldn't read the shapes saved for {map_name}, as another program has them open. "
                "Close it and try again."
            )
            raise LineupError(msg) from e
        if kept is not None:
            existing = list(kept["shapes"])
    added = [shape for shape in clean if shape not in existing]
    if not added:
        return {"map": str(map_name), "shapes": existing}, 0
    return save(map_name, existing + added), len(added)


def _check_shapes() -> None:
    circle: dict[str, Any] = {
        "kind": "circle",
        "colour": "#ff4655",
        "a": [0.5, 0.5],
        "b": [0.6, 0.5],
    }
    cone = {
        "kind": "cone",
        "colour": "#18E5A7",
        "a": [0.2, 0.2],
        "b": [0.3, 0.3],
        "spread": 400,
        "opacity": 0.456,
    }
    faint = {**circle, "opacity": 0}
    label = {**circle, "kind": "text", "text": "  Stack\n here  "}
    boxed = {**circle, "kind": "textbox", "text": "Smoke  first\n\nthen   go"}
    stroke = {**circle, "kind": "brush", "points": [[0.1, 0.1], [0.2, 0.15]], "width": 1}
    save("Ascent", [circle, cone, faint, label, boxed, stroke])
    drawn = listing()["Ascent"]
    check(
        [(s["kind"], s["colour"], s["spread"], s["opacity"]) for s in drawn]
        == [
            ("circle", "#FF4655", 60.0, 1.0),
            ("cone", "#18E5A7", 180.0, 0.46),
            ("circle", "#FF4655", 60.0, 0.1),
            ("text", "#FF4655", 60.0, 1.0),
            ("textbox", "#FF4655", 60.0, 1.0),
            ("brush", "#FF4655", 60.0, 1.0),
        ],
        drawn,
    )
    check(drawn[5]["points"] == [[0.1, 0.1], [0.2, 0.15]] and drawn[5]["width"] == 0.06)
    for wrong in (
        {**circle, "kind": "star"},
        {**circle, "colour": "red"},
        {**circle, "b": [2, 0]},
        {**circle, "opacity": "half"},
        {**label, "text": "   "},
        {**stroke, "points": [[0.1, 0.1]]},
        {**stroke, "points": [[0.1, 0.1], [1.5, 0.1]]},
    ):
        refused(partial(save, "Ascent", [wrong]), LineupError, wrong)


def _check_files() -> None:
    """Try what a hand, a sync tool, or another program can do to a drawing."""
    from unittest import mock

    folder = lineups.ROOT / "icebox"
    dot = {"kind": "circle", "colour": "#ff4655", "a": [0.5, 0.5], "b": [0.6, 0.5]}
    save("Icebox", [dot])
    copied = folder.with_name("icebox - Copy")
    shutil.copytree(folder, copied)
    save("Icebox", [dot, dot])
    check(len(listing()["Icebox"]) == 2, "a copied folder was read")
    shutil.rmtree(copied)
    for odd in ('{"shapes": [1, 2]}', '{"map": "Icebox", "shapes": {}}'):
        (folder / "drawing.json").write_text(odd, encoding="utf-8")
        check(listing() == {})
        save("Icebox", [dot])
        (aside,) = folder.glob("drawing.json.unreadable-*")
        check(aside.read_text(encoding="utf-8") == odd, "a drawing by hand was drawn over")
        aside.unlink()

    # Two maps in use, one of them newer than the list, and a copied folder.
    listed = [{"displayName": "Icebox"}]
    drawing = folder / "drawing.json"
    save("New Place", [dot])
    copied.mkdir()
    shutil.copy(drawing, copied)
    was = drawing.read_bytes()
    with (
        mock.patch("common.jsonstore.read_json", side_effect=PermissionError("held")),
        mock.patch.object(valapi, "get", return_value=listed),
    ):
        seen = listing()
        check(seen == {"Icebox": "unreadable", "New Place": "unreadable"}, seen)
        said = refused(lambda: save("Icebox", [dot]), LineupError)
        check("another program" in said, said)
    check(drawing.read_bytes() == was, "a drawing in use was saved over")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    for checked in (_check_shapes, _check_files):
        with tempfile.TemporaryDirectory() as tmp, mock.patch("lineups.ROOT", Path(tmp)):
            checked()
    print("drawings self-check OK (shapes, a copied folder, files changed by hand or in use)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
