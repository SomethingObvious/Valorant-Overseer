# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Codes that share lineups: made from the saved ones, and saved from a pasted one."""

from __future__ import annotations

import base64
import contextlib
import json
import logging
import os
import re
import unicodedata
import zlib
from dataclasses import dataclass, field
from functools import partial
from pathlib import Path
from typing import TYPE_CHECKING, Any

import atlas
import clip_queue
import clips
import drawings
import lineup_files
import lineup_store
import overseerlog
from common import jsonstore
from common.check import check, present, refused

import lineups
from lineups import LineupError

if TYPE_CHECKING:
    from collections.abc import Iterator

LOG = overseerlog.get_logger("lineups")

# A code is OVL1, the lineups as zlib'd JSON in base32, then a 9. Base32 is
# only letters and 2 to 7, so chat markdown can't eat any of it and a
# double-click picks the whole thing, and 9 can only be the end, so a code
# that got cut short says so.
_PREFIX, _END = "OVL1", "9"
_CODE = re.compile(rf"{_PREFIX}([A-Z2-7]+){_END}", re.IGNORECASE)
_SHARED = (
    "map",
    "agent",
    "ability",
    "side",
    "site",
    "title",
    "notes",
    "description",
    "stand",
    "land",
    "points",
)
# A map's lineups come to about 700 characters. These are far past any real
# code, and only stop a hostile one filling the disk or the memory.
_MOST_SHARED = 100
_MOST_UNPACKED = 256 * 1024
# What the window calls a lineup nobody in particular throws, and the guns a
# wallbang can be for.
_ANYONE, _PLANT, _WALLBANG = "Any Agent", "Spike", "Guns"
_GUN_CLASSES = ("Sniper", "LMG", "Rifle")
# The most clips that one code brings in.
_MOST_CUT = 20
# What an entry that isn't a real lineup makes the checks on it raise.
_UNREADABLE = (LineupError, TypeError, ValueError, OverflowError, RecursionError)


def _counted(n: int) -> str:
    return f"{n} lineup" if n == 1 else f"{n} lineups"


def _packed(shared: list[Any]) -> bytes:
    return json.dumps(shared, separators=(",", ":"), ensure_ascii=False).encode()


def _pack(shared: list[Any]) -> str:
    body = base64.b32encode(zlib.compress(_packed(shared), 9)).decode().rstrip("=")
    return f"{_PREFIX}{body}{_END}"


def _to_share(path: Path) -> dict[str, Any] | None:
    # Left out, a lineup would be missing from a code, or come in twice.
    try:
        return lineups.read(path)
    except OSError as e:
        msg = (
            f"Another program has {path.name} in lineups\\{path.parent.name} open. "
            "Close it and try again."
        )
        raise LineupError(msg) from e


def export_code(map_name: Any = None, ids: Any = None) -> dict[str, Any]:
    """Return a code for a map's lineups, or for those with these ids."""
    wanted = {str(i) for i in ids} if isinstance(ids, list) else set()
    folder = lineups.slug(str(map_name or ""))
    out = []
    left = 0
    for path in sorted(lineups.ROOT.glob("*/*.json")):
        if path.stem not in wanted and path.parent.name.lower() != folder:
            continue
        lineup = _to_share(path)
        if lineup is None:
            continue
        kept = {k: lineup[k] for k in _SHARED if lineup.get(k) not in (None, "", [])}
        clip = lineups.clip_of(lineup) or {}
        if lineups.clip_site(str(clip.get("source") or "")):
            kept["clip"] = {k: clip[k] for k in ("source", "from", "to", "volume") if k in clip}
        elif clip:
            left += 1
        out.append(kept)
    if not out:
        msg = "There are no lineups here to share yet."
        raise LineupError(msg)
    if len(out) > _MOST_SHARED:
        msg = (
            f"A code holds up to {_MOST_SHARED} lineups, and there are {len(out)} here. "
            "Open a lineup to share it on its own."
        )
        raise LineupError(msg)
    if len(_packed(out)) >= _MOST_UNPACKED:
        msg = "There's too much text here for one code. Open a lineup to share it on its own."
        raise LineupError(msg)
    code = _pack(out)
    said = [
        (
            f"Copied the code for {_counted(len(out))}, {len(code)} characters. "
            "Whoever you send it to copies it and picks Share, then Paste a Code."
        )
    ]
    if left:
        clips = "clip stays" if left == 1 else "clips stay"
        said.append(f"{left} {clips} out, as they aren't from a video site.")
    return {"code": code, "said": " ".join(said)}


def _flat(text: str) -> str:
    return "".join(c for c in text if not c.isspace() and unicodedata.category(c) != "Cf")


def _unpack(text: str) -> list[Any]:
    flat = _flat(text)
    found = _CODE.search(flat)
    if not found:
        msg = (
            "That code is cut short. Copy all of it, up to the 9 at the end."
            if _PREFIX.lower() in flat.lower()
            else "There's no lineup code on the clipboard. Copy one first."
        )
        raise LineupError(msg)
    body = found[1].upper()
    damaged = "That code is damaged. Copy it again from where it was sent."
    try:
        unpack = zlib.decompressobj()
        raw = unpack.decompress(base64.b32decode(body + "=" * (-len(body) % 8)), _MOST_UNPACKED)
        whole = unpack.eof and not unpack.unconsumed_tail
        shared = json.loads(raw) if whole else None
    except (ValueError, zlib.error, RecursionError) as e:
        raise LineupError(damaged) from e
    if not isinstance(shared, list) or len(shared) > _MOST_SHARED:
        raise LineupError(damaged)
    return shared


def _short_title(raw: Any) -> str:
    return lineups.one_line(raw)[: lineups.TEXT_LIMITS["title"]].strip()


def same_key(lineup: dict[str, Any]) -> str:
    """Return the deduplication key for a lineup's map, agent, title, and spots."""

    def spot(raw: Any) -> Any:
        # Rounded the way a save does it. One that isn't a point stays as it is.
        try:
            return lineups.point(raw, "a throw is")
        except LineupError:
            return raw

    places = [spot(lineup.get("stand")), spot(lineup.get("land"))]
    names = [lineup.get("map"), lineup.get("agent"), _short_title(lineup.get("title"))]
    return json.dumps([str(part).lower() for part in names + places])


def throw_key(lineup: dict[str, Any]) -> tuple[str, str, str]:
    """Return the full matching key including ability and side."""
    return same_key(lineup), str(lineup.get("ability") or ""), str(lineup.get("side") or "")


def match_lineup(
    raw: dict[str, Any], alike: list[dict[str, Any]], taken: set[tuple[str, str, str]]
) -> dict[str, Any] | None:
    """Find an existing lineup in `alike` that matches `raw`, or None if it is new."""

    # Two abilities can be thrown from one spot under one title. One of yours
    # that leaves the ability or side out stands for a single one in the code.
    def fits(one: dict[str, Any], key: str) -> bool:
        return not one.get(key) or not raw.get(key) or one[key] == raw[key]

    exact = next((one for one in alike if throw_key(one) == throw_key(raw)), None)
    if exact:
        return exact
    could = [one for one in alike if fits(one, "ability") and fits(one, "side")]
    found = max(
        (one for one in could if throw_key(one) not in taken),
        key=lambda one: sum(one.get(key) == raw.get(key) for key in ("ability", "side")),
        default=None,
    )
    if found:
        taken.add(throw_key(found))
    return found


def arrival(
    entry: Any, known: dict[str, str], all_kits: dict[str, Any]
) -> tuple[dict[str, Any], dict[str, Any] | None]:
    """Validate an incoming lineup dictionary against known maps and agent kits."""
    if not isinstance(entry, dict):
        msg = "That isn't a lineup."
        raise LineupError(msg)
    kit = all_kits.get(str(entry.get("agent") or "").lower())
    map_name = known.get(str(entry.get("map") or "").lower())
    if not kit or not map_name:
        msg = "That lineup is for a map or an agent the game doesn't have."
        raise LineupError(msg)
    raw = {k: entry.get(k) for k in _SHARED}
    raw["map"], raw["agent"] = map_name, kit["name"]
    raw["title"] = _short_title(raw["title"])
    for key in ("notes", "description"):
        raw[key] = str(raw[key] or "").strip()[: lineups.TEXT_LIMITS[key]]
    ability = str(raw["ability"] or "")
    raw["ability"] = ability if ability in {ab["name"] for ab in kit["abilities"]} else None
    clip = entry.get("clip")
    if not isinstance(clip, dict) or "from" not in clip:
        return raw, None
    # Without an end, the video would have to be asked for its length here,
    # which takes up to a minute a clip.
    if not str(clip.get("to") or "").strip():
        return raw, None
    if not lineups.clip_site(str(clip.get("source") or "")):
        return raw, None
    start, end, volume = clips.trim(clip)
    return raw, {"source": str(clip["source"]).strip(), "from": start, "to": end, "volume": volume}


def kits() -> dict[str, Any]:
    """Return all playable agent kits plus Any Agent, Spike, and Guns."""
    # Every agent by its name, and the three that the window adds to them.
    all_kits = {a["name"].lower(): a for a in atlas.agents()}
    guns = [{"name": gun} for gun in _GUN_CLASSES]
    anything = [ab for kit in all_kits.values() for ab in kit["abilities"]]
    if all_kits:
        for name, abilities in ((_ANYONE, anything), (_PLANT, []), (_WALLBANG, guns)):
            all_kits[name.lower()] = {"name": name, "abilities": abilities}
    return all_kits


def _yours(shared: list[Any]) -> dict[str, list[dict[str, Any]]]:
    # The lineups saved for the maps in a code, by what makes two the same.
    folders = {
        lineups.slug(str(entry.get("map") or "")) for entry in shared if isinstance(entry, dict)
    }
    have: dict[str, list[dict[str, Any]]] = {}
    for path in sorted(lineups.ROOT.glob("*/*.json")):
        mine = _to_share(path) if path.parent.name.lower() in folders else None
        if mine:
            have.setdefault(same_key(mine), []).append(mine)
    return have


@dataclass
class _Paste:
    """What has come of the lineups in one code."""

    added: list[dict[str, Any]] = field(default_factory=list)
    # The ones that were here already, and got the code's clip.
    clipped: list[dict[str, Any]] = field(default_factory=list)
    already: int = 0
    unreadable: int = 0
    unwritten: int = 0
    # Clips being cut, ones that couldn't be added, and ones past the most a code brings.
    cutting: int = 0
    clipless: int = 0
    uncut: int = 0
    budget: list[float] = field(default_factory=lambda: [clip_queue.CUT_SECS])

    def take(
        self,
        raw: dict[str, Any],
        clip: dict[str, Any] | None,
        alike: list[dict[str, Any]],
        taken: set[tuple[str, str, str]],
        *,
        small: bool,
    ) -> None:
        """Save a lineup, or give its clip to the one of `alike` that it is."""
        try:
            saved = match_lineup(raw, alike, taken)
            new = saved is None
            if saved is None:
                saved = lineup_store.save(raw)
                alike.append(saved)
        except (lineup_store.UnwrittenError, OSError) as e:
            LOG.warning("couldn't save a lineup from a code: %r", e)
            self.unwritten += 1
            return
        except _UNREADABLE:
            self.unreadable += 1
            return
        got = (
            self._add_clip(saved, clip, small=small)
            if clip and (new or not lineups.clip_of(saved))
            else None
        )
        if got:
            alike[:] = [got if one is saved else one for one in alike]
        if new:
            self.added.append(got or saved)
        elif got:
            self.clipped.append(got)
        else:
            self.already += 1

    def _add_clip(
        self, saved: dict[str, Any], clip: dict[str, Any], *, small: bool
    ) -> dict[str, Any] | None:
        if self.cutting >= _MOST_CUT:
            self.uncut += 1
            return None
        path = lineups.folder_of(saved["map"]) / f"{saved['id']}.json"
        got = None
        try:
            got = lineup_store.add_clip(path, clip, self.budget, small=small)
        except (LineupError, OSError) as e:
            LOG.warning("couldn't add the clip to %s: %r", path, e)
        self.cutting += got is not None
        self.clipless += got is None
        return got

    def places(self) -> set[str]:
        """Return the maps that something was added to."""
        return {lineup["map"] for lineup in self.added + self.clipped}

    def refuse_nothing(self) -> None:
        """Refuse a code that nothing came of."""
        if self.added or self.clipped or self.already:
            return
        if self.unwritten:
            msg = "The lineups in that code couldn't be saved. Check that the drive isn't full."
            raise lineup_store.UnwrittenError(msg)
        msg = "None of the lineups in that code are ones Overseer can read."
        raise LineupError(msg)

    def _came(self) -> str:
        if not self.added and self.clipped:
            return f"Added the clip to {_counted(len(self.clipped))} you already had."
        if not self.added and self.unwritten:
            return f"You already have {_counted(self.already)} in that code."
        if not self.added:
            return "You already have every lineup in that code."
        places = self.places()
        where = f" to {next(iter(places))}" if len(places) == 1 else ""
        return f"Added {_counted(len(self.added))}{where}."

    def said(self, *, several: bool) -> str:
        """Return what the window says of it, where `several` is more than one code pasted."""
        said = [self._came()]
        if self.added and self.clipped:
            said.append(f"Added the clip to {len(self.clipped)} you already had.")
        if (self.added or self.clipped) and self.already:
            said.append(f"Left out {self.already} you already had.")
        if self.unreadable:
            said.append(f"Left out {self.unreadable} that couldn't be read.")
        if self.unwritten:
            said.append(f"Couldn't save {self.unwritten}.")
        if self.clipless:
            clip = "clip" if self.clipless == 1 else "clips"
            said.append(
                f"Couldn't add {self.clipless} {clip}, so paste the code again to try once more."
            )
        if several:
            said.append("That was the first code in the text, so copy the next one by itself.")
        if self.cutting == 1:
            said.append("Its clip is being cut in the background, which takes a few seconds.")
        elif self.cutting:
            said.append(
                f"Their {self.cutting} clips are being cut in the background, a few seconds each."
            )
        if self.uncut:
            clip = "clip was" if self.uncut == 1 else "clips were"
            said.append(
                f"{self.uncut} more {clip} left out, as one code brings in {_MOST_CUT} at most."
            )
        return " ".join(said)


def import_code(text: Any, *, small: bool = False) -> dict[str, Any]:
    """Save the lineups in a code from `export_code`, and start cutting their clips."""
    shared = _unpack(str(text or ""))
    known = {m["name"].lower(): m["name"] for m in atlas.maps()}
    all_kits = kits()
    if not known or not all_kits:
        msg = "Overseer couldn't load the maps and agents to check that code against. Try again."
        raise LineupError(msg)
    have = _yours(shared)
    paste = _Paste()
    arrivals = []
    # One in the code exactly as you have it keeps that one of yours.
    taken = set()
    for entry in shared:
        try:
            raw, clip = arrival(entry, known, all_kits)
            taken.add(throw_key(raw))
            arrivals.append((raw, clip))
        except _UNREADABLE:
            paste.unreadable += 1
    for raw, clip in arrivals:
        paste.take(raw, clip, have.setdefault(same_key(raw), []), taken, small=small)
    paste.refuse_nothing()
    places = paste.places()
    return {
        "added": paste.added + paste.clipped,
        "map": next(iter(places)) if len(places) == 1 else None,
        "cutting": paste.cutting,
        "said": paste.said(several=len(set(_CODE.findall(_flat(str(text))))) > 1),
    }


@contextlib.contextmanager
def _game(map_names: list[str], agent: str, *abilities: str) -> Iterator[list[list[str]]]:
    """Stand in for the game's lists and the clip tools, and give what the tools ran."""
    from unittest import mock

    kit = {"name": agent, "abilities": [{"name": name} for name in abilities]}
    with (
        lineup_store.fake_tools() as (ran, _),
        mock.patch("atlas.maps", return_value=[{"name": name} for name in map_names]),
        mock.patch("atlas.agents", return_value=[kit]),
        mock.patch("lineups._CLIP_HOSTS", {"localhost"}),
    ):
        yield ran


def _cut_all() -> None:
    clip_queue.CUTTER.submit(lambda: None).result()


_MOLLY = {
    "map": "Ascent",
    "agent": "Brimstone",
    "ability": "Incendiary",
    "title": "B Short",
    "stand": [0.1, 0.2],
    "land": [0.3, 0.4],
}
_VIDEO = {"source": "https://localhost/watch?v=abc", "from": "5", "to": "9"}


def _check_round_trip(tmp: Path) -> None:
    from unittest import mock

    recording = tmp / "mine.mp4"
    recording.write_bytes(b"x")
    with _game(["Ascent"], "Brimstone", "Incendiary") as runs:
        first = lineup_store.save(_MOLLY, _VIDEO)
        recorded = {"map": "Ascent", "agent": "Brimstone", "title": "Mine", "stand": [0.5, 0.5]}
        lineup_store.save(recorded, {"source": str(recording), "from": "1", "to": "3"})
        _cut_all()
        circle = {"kind": "circle", "colour": "#ff4655", "a": [0.5, 0.5], "b": [0.6, 0.5]}
        drawings.save("Ascent", [circle])

        made = export_code("Ascent")
        code = made["code"]
        shared = _unpack(f"here you go\n{code[:40]}\n{code[40:]} have fun")
        check([s.get("clip", {}).get("source") for s in shared] == [_VIDEO["source"], None])
        check(not any("id" in s or "images" in s for s in shared), shared)
        check(_unpack(code.lower()) == shared)
        broken = code[:30] + ("B" if code[30] == "A" else "A") + code[31:]
        for bad, said in ((code[:-20], "cut short"), (broken, "damaged"), ("hi", "no lineup")):
            message = refused(partial(_unpack, bad), LineupError, bad)
            check(said in message, message)

        check(import_code(code)["said"] == "You already have every lineup in that code.")
        lineup_store.delete("Ascent", first["id"])
        runs.clear()
        back = import_code(code)
        check(
            back["said"] == "Added 1 lineup to Ascent. Left out 1 you already had. "
            "Its clip is being cut in the background, which takes a few seconds.",
            back,
        )
        (arrived,) = back["added"]
        check(arrived["id"] != first["id"] and back["cutting"] == 1, back)
        _cut_all()
        cut_now = next(item for item in lineup_store.listing() if item["id"] == arrived["id"])
        check(Path(cut_now["clip"]["file"]).exists(), cut_now)
        check([Path(r[0]).stem for r in runs] == ["ffmpeg"], runs)

        lineup_store.delete("Ascent", arrived["id"])
        with mock.patch("clip_tools.which", return_value=None):
            late = import_code(code)
            _cut_all()
        (waiting,) = late["added"]
        stored = next(item for item in lineup_store.listing() if item["id"] == waiting["id"])
        check("being cut" in late["said"] and "file" not in stored["clip"], stored)
        check(stored["clip"]["source"] == _VIDEO["source"] and stored["clip"]["to"] == 9.0)


def _check_hostile(tmp: Path) -> None:
    recording = tmp / "mine.mp4"
    recording.write_bytes(b"x")
    with _game(["Ascent"], "Brimstone", "Incendiary") as runs:
        recorded = {**_MOLLY, "title": "Mine", "stand": [0.5, 0.5]}
        mine = lineup_store.save(recorded, {"source": str(recording), "from": "1", "to": "3"})
        _cut_all()
        hostile = [
            {
                "map": "ascent",
                "agent": "brimstone",
                "title": "x" * 999,
                "id": mine["id"],
                "images": [str(recording)],
                "stand": [0.9, 0.9],
                "clip": {"source": str(recording), "from": 1, "to": 2},
            },
            {"map": "Nowhere", "agent": "Brimstone", "title": "Lost"},
            {
                "map": "Ascent",
                "agent": "Brimstone",
                "title": "Router",
                "stand": [0.2, 0.2],
                "clip": {"source": "http://127.0.0.1:8080/v", "from": 1, "to": 2},
            },
            {
                "map": "Ascent",
                "agent": "Brimstone",
                "title": "Odd",
                "ability": [],
                "stand": [0.3, 0.3],
            },
            {
                "map": "Ascent",
                "agent": "Brimstone",
                "title": "Loud",
                "stand": [0.4, 0.4],
                "clip": {"source": "https://localhost/v", "from": 1, "to": 2, "volume": 1e400},
            },
            {
                "map": "Ascent",
                "agent": "Brimstone",
                "title": "Bad link",
                "stand": [0.6, 0.6],
                "clip": {"source": "https://localhost:[/v", "from": 1, "to": 2},
            },
            "not a lineup",
        ]
        runs.clear()
        took = import_code(_pack(hostile))
        _cut_all()
        check(runs == [] and "Left out 3 that couldn't be read." in took["said"], took)
        long_one, router, odd, bad_link = took["added"]
        check(
            len(long_one["title"]) == lineups.TEXT_LIMITS["title"] and long_one["images"] == [],
            long_one,
        )
        check(long_one["id"] != mine["id"] and not long_one.get("clip") and not router.get("clip"))
        check(odd["ability"] is None and not bad_link.get("clip"), (odd, bad_link))
        check((lineups.ROOT / "ascent" / f"{mine['id']}.mp4").exists())
    bomb = zlib.compress(b"[" + b"0," * 5_000_000 + b"0]")
    deep = zlib.compress(b"[" * 3000 + b"]" * 3000)
    for hostile_code, why in ((bomb, "one that unpacks to 10 MB"), (deep, "one 3000 deep")):
        text = f"{_PREFIX}{base64.b32encode(hostile_code).decode().rstrip('=')}{_END}"
        refused(partial(_unpack, text), LineupError, f"{why} was read")


def _check_kept_text(_tmp: Path) -> None:
    with _game(["Bind"], "Sova", "Recon Bolt"):
        long_title = {"map": "Bind", "title": "a\n" * 50, "stand": [0.1, 0.1]}
        lineup_store.save({**long_title, "agent": "Guns", "ability": "Sniper", "notes": "n" * 1500})
        lineup_store.save(
            {**long_title, "agent": "Any Agent", "ability": "Recon Bolt", "stand": [0.2, 0.2]}
        )
        lineup_store.save({**long_title, "agent": "Spike", "stand": None, "land": [0.3, 0.3]})
        check(
            all("\n" not in item["title"] for item in lineup_store.listing()),
            "a title over many lines",
        )
        code = export_code("Bind")["code"]
        check(import_code(code)["said"] == "You already have every lineup in that code.")
        for lineup in lineup_store.listing():
            lineup_store.delete(lineup["map"], lineup["id"])
        back = {item["agent"]: item for item in import_code(code)["added"]}
        check(back["Guns"]["ability"] == "Sniper" and len(back["Guns"]["notes"]) == 1500, back)
        check(back["Any Agent"]["ability"] == "Recon Bolt" and "Spike" in back, back)


def _check_many(_tmp: Path) -> None:
    link = {"source": "https://localhost/v", "from": "1", "to": "2"}

    def sent(n: int, **clip: Any) -> dict[str, Any]:
        entry = {"map": "Bind", "agent": "Sova", "title": f"No. {n}"}
        return {**entry, "clip": {**link, **clip}}

    with _game(["Bind"], "Sova", "Recon Bolt") as ran:
        odd = [sent(1, to=None), sent(2, to=" "), sent(3, source="https://localhost/\x00")]
        odd += [sent(4, source="https://localhost/\ud800")]
        text = json.dumps(odd).encode()
        body = base64.b32encode(zlib.compress(text)).decode().rstrip("=")
        took = import_code(f"{_PREFIX}{body}{_END}")
        _cut_all()
        check(ran == [] and took["cutting"] == 0 and len(took["added"]) == 4, took)
        json.dumps(took, ensure_ascii=False).encode()

        whole = _pack([sent(n, source=f"https://localhost/{n}") for n in range(5, 30)])
        many = import_code(whole)
        check("5 more clips were left out" in many["said"] and many["cutting"] == _MOST_CUT, many)
        _cut_all()
        rest = import_code(whole)
        check(rest["said"].startswith("Added the clip to 5 lineups you already had."), rest)
        check(len(rest["added"]) == rest["cutting"] == 5 and rest["map"] == "Bind", rest)
        _cut_all()
        cut = {item["title"] for item in lineup_store.listing() if "file" in item.get("clip", {})}
        check(cut == {f"No. {n}" for n in range(5, 30)}, cut)
        check(import_code(whole)["said"] == "You already have every lineup in that code.")

        for n in range(30, 110):
            lineup_store.save({"map": "Bind", "agent": "Sova", "title": f"No. {n}"})
        said = refused(lambda: export_code("Bind"), LineupError, "a code nobody can paste was made")
        check("up to 100" in said, said)


def _check_by_hand(_tmp: Path) -> None:
    throw = {"map": "Icebox", "agent": "Sova", "title": "Dart", "stand": [0.123456, 1]}
    good = lineup_store.save(throw)
    linked = {**throw, "id": "linked", "clip": "https://localhost/v"}
    (lineups.ROOT / "icebox" / "linked.json").write_text(json.dumps(linked), encoding="utf-8")
    check(export_code("Icebox")["code"], "a clip that's only a link stopped the export")
    check(len({same_key(throw), same_key(good), same_key({**throw, "stand": [0.1235, 1.0]})}) == 1)
    check(same_key({**throw, "stand": "?"}) != same_key(throw), "a point that isn't one")


_PASTED = {"source": "https://localhost/v", "from": 1.0, "to": 3.0, "volume": 100}
_DEFAULT = {"map": "Lotus", "agent": "Sova", "title": "B Default", "stand": [0.1, 0.1]}
_RECON, _SHOCK = {**_DEFAULT, "ability": "Recon Bolt"}, {**_DEFAULT, "ability": "Shock Bolt"}


def _check_matches(_tmp: Path) -> None:
    """Paste codes over lineups that are there already."""
    from unittest import mock

    with (
        _game(["Lotus", "Haven"], "Sova", "Recon Bolt", "Shock Bolt"),
        mock.patch("clip_queue.CUTTER"),
    ):
        mine = lineup_store.save(_RECON)
        path = lineups.ROOT / "lotus" / f"{mine['id']}.json"
        os.utime(path, (5000, 5000))
        code = _pack([{**_SHOCK, "clip": _PASTED}])
        took = import_code(code)
        check(len(took["added"]) == 1 and not (lineups.saved(path) or {}).get("clip"), took)
        check(import_code(code)["said"] == "You already have every lineup in that code.")

        # Yours has no ability, so it is one of the code's two and not both.
        plain = {**_DEFAULT, "title": "C Default"}
        lineup_store.save(plain)
        two = _pack([{**_RECON, **plain}, {**_SHOCK, "title": "C Default"}])
        check(len(import_code(two)["added"]) == 1, "one of yours kept a second one out")
        check(import_code(two)["said"] == "You already have every lineup in that code.")
        lineup_store.save({**_SHOCK, "title": "D Default"})
        listed = _pack([{**_DEFAULT, "title": "D Default"}, {**_SHOCK, "title": "D Default"}])
        check(len(import_code(listed)["added"]) == 1, "an exact match was taken by another")
        check(import_code(listed)["added"] == [])
        odd = import_code(_pack([{**_SHOCK, "title": "Odd", "side": ["attack"]}]))["said"]
        check("Added 1" in odd, odd)
        several = import_code(f"Lotus {code} and Haven {_pack([_SHOCK])}")["said"]
        check("first code" in several and "first code" not in import_code(f"{code} {code}")["said"])


def _check_added_clips(_tmp: Path) -> None:
    """Paste clips for lineups that are there already, in use, or can't be saved."""
    from unittest import mock

    with (
        _game(["Lotus", "Haven"], "Sova", "Recon Bolt", "Shock Bolt"),
        mock.patch("clip_queue.CUTTER"),
    ):
        path = lineups.ROOT / "lotus" / f"{lineup_store.save(_RECON)['id']}.json"
        os.utime(path, (5000, 5000))

        # A clip that was cut at 720p was taken off, and this PC is a fast one.
        had_small = lineup_store.save({**_DEFAULT, "title": "Small"})
        its_path = lineups.ROOT / "lotus" / f"{had_small['id']}.json"
        its_path.write_text(
            json.dumps({**present(lineups.saved(its_path)), "small": True}), encoding="utf-8"
        )
        import_code(_pack([{**_DEFAULT, "title": "Small", "clip": _PASTED}]))
        check("small" not in present(lineups.saved(its_path)), "a full size clip kept the old mark")

        # A clip for a lineup that was last checked before its map changed.
        both = _pack([{**_RECON, "clip": _PASTED}, {**_DEFAULT, "title": "New"}])
        with mock.patch("lineup_store.add_clip", side_effect=PermissionError("held")):
            said = import_code(both)["said"]
        check("Added 1 lineup" in said and "Couldn't add 1 clip" in said, said)
        check("Added the clip" not in said and "Left out 1 you already had" in said, said)
        aside = lineup_files.aside_of(path)
        aside.write_bytes(b"removed")
        (clipped,) = import_code(both)["added"]
        check(clipped["clip"]["to"] == 3.0 and clipped["saved"] == 5000, clipped)
        check(not aside.exists(), "a clip that was taken off is kept for the next failure")

        # Any lineup of the code's map can be the one that is in use.
        elsewhere = lineup_store.save({**_DEFAULT, "map": "Haven"})
        away = lineups.ROOT / "haven" / f"{elsewhere['id']}.json"
        in_use = path

        def held(file: str, _default: Any) -> Any:
            if file == str(in_use):
                raise PermissionError(file)
            return mock.DEFAULT

        with mock.patch("common.jsonstore.read_json", wraps=jsonstore.read_json, side_effect=held):
            check(path.name in refused(lambda: import_code(both), LineupError))
            check(path.name in refused(lambda: export_code("Lotus"), LineupError))
            in_use = away
            check(import_code(both)["said"].startswith("You already have"))

        more = _pack([{**_DEFAULT, "title": "One"}, {**_DEFAULT, "title": "Two"}])
        with mock.patch("common.jsonstore.write_atomic", return_value=False):
            check("couldn't be saved" in refused(lambda: import_code(more), LineupError))
            mixed = import_code(_pack([_RECON, {**_DEFAULT, "title": "One"}]))["said"]
        check(mixed == "You already have 1 lineup in that code. Couldn't save 1.", mixed)


def _self_check() -> None:
    import tempfile
    from unittest import mock

    for checked in (
        _check_round_trip,
        _check_hostile,
        _check_kept_text,
        _check_many,
        _check_by_hand,
        _check_matches,
        _check_added_clips,
    ):
        with tempfile.TemporaryDirectory() as tmp, mock.patch("lineups.ROOT", Path(tmp)):
            checked(Path(tmp))
    print("lineup codes self-check OK (shared and back, hostile codes, ones here already, in use)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
