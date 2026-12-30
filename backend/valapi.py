# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Art and names from valorant-api.com: skins, weapons, ranks, titles and maps."""

from __future__ import annotations

import logging
import re
import threading
import time
from typing import TYPE_CHECKING, Any

import overseerlog
import requests
from common import data_path, read_json, write_atomic
from common.riot import own_headers

if TYPE_CHECKING:
    from collections.abc import Callable

LOG = overseerlog.get_logger("backend")

BASE = "https://valorant-api.com/v1"
SKIN_SOCKET = "bcef87d6-209b-46c6-8b19-fbe40bd95abc"

cache: dict[str, Any] = {}

RETRY_SECS = 300.0
# With no copy at all the board has no names, so it is tried again sooner.
_EMPTY_RETRY_SECS = 60.0
# How long a list is trusted, so a patch shows up without a restart.
FRESH_SECS = 3600.0
# How long a caller waits for the site when there is an older copy to use.
_PATIENCE = 2.0
failed_at: dict[str, float] = {}
fetched_at: dict[str, float] = {}
_LOCK = threading.Lock()
_ASKING: dict[str, threading.Thread] = {}
_ON_DISK: dict[str, Any] = {}
_SKIN_LEVELS: dict[str, dict[str, Any]] = {}


def _stored(path: str) -> str:
    return data_path(f"valapi/{re.sub(r'[^a-z0-9]+', '-', path.lower()).strip('-')}.json")


def _fallback(path: str, shape: Callable[[Any], Any] | None) -> Any:
    if path in cache:
        return cache[path]
    if path in _ON_DISK:
        return _ON_DISK.get(path)
    kept = None
    try:
        data = read_json(_stored(path), None)
        kept = shape(data) if shape and data else data
    except Exception as e:
        LOG.warning("the saved copy of valorant-api /%s doesn't read: %r", path, e)
    _ON_DISK[path] = kept
    return kept


def _ask(path: str, shape: Callable[[Any], Any] | None) -> None:
    try:
        answer = requests.get(f"{BASE}/{path}", timeout=10, auth=own_headers)
        _take(path, answer.json().get("data"), shape)
    except Exception as e:
        LOG.warning("valorant-api /%s failed: %r", path, e)
        failed_at[path] = time.time()
        # The copy on disk may only have been held by another program.
        if _ON_DISK.get(path) is None:
            _ON_DISK.pop(path, None)
    finally:
        with _LOCK:
            _ASKING.pop(path, None)


def _take(path: str, data: Any, shape: Callable[[Any], Any] | None) -> None:
    if not data:
        msg = "the answer had no data in it"
        raise ValueError(msg)
    made = shape(data) if shape else data
    changed = path not in cache or made != cache[path]
    # The same answer keeps the same object, which is how a caller can tell.
    if changed:
        cache[path] = made
    _ON_DISK.pop(path, None)
    fetched_at[path] = time.time()
    failed_at.pop(path, None)
    if changed:
        write_atomic(_stored(path), data, prefix=".valapi-")


def _recent(at: dict[str, float], path: str, secs: float) -> bool:
    # Read once, since another thread can take it out in between.
    then = at.get(path)
    return then is not None and 0 <= time.time() - then < secs


def get(path: str, shape: Callable[[Any], Any] | None = None, *, stale_ok: bool = False) -> Any:
    """Return the `data` of valorant-api's `path`, asked for again every hour."""
    # With `shape`, what it makes of the data is kept instead. When the site is
    # slow, an older copy is returned while the answer is on its way. With
    # `stale_ok`, a copy on disk returns right away while the refresh runs.
    if path in cache and _recent(fetched_at, path, FRESH_SECS):
        return cache[path]
    kept = _fallback(path, shape)
    wait = RETRY_SECS if kept else _EMPTY_RETRY_SECS
    with _LOCK:
        asking = _ASKING.get(path)
        first = asking is None
        if asking is None and not (
            _recent(failed_at, path, wait) or _recent(fetched_at, path, FRESH_SECS)
        ):
            asking = threading.Thread(target=_ask, args=(path, shape), daemon=True, name="valapi")
            _ASKING[path] = asking
            asking.start()
    if stale_ok and kept:
        return kept
    # With no copy the answer is worth waiting for, until a list has failed. A
    # board asks for several, and would wait out a site that hangs for each.
    brief = bool(kept or failed_at)
    if asking is not None and (first or not brief):
        asking.join(_PATIENCE if brief else None)
    return cache.get(path, kept)


def _by_id(listed: list[dict[str, Any]]) -> tuple[dict[str, Any], dict[str, Any]]:
    weapons, skins, levels = {}, {}, {}
    for w in listed:
        gun = str(w.get("displayName") or "").strip()
        if w.get("uuid") and gun:
            weapons[w["uuid"].lower()] = {"name": gun, "icon": w.get("displayIcon")}
        for skin in w.get("skins") or []:
            skin_name = (skin.get("displayName") or "").strip()
            skin_icon = skin.get("displayIcon")
            tier_id = str(skin.get("contentTierUuid") or "").lower() or None
            if skin.get("uuid"):
                skins[skin["uuid"].lower()] = {
                    "name": skin_name,
                    "icon": skin_icon,
                }
            for level in skin.get("levels") or []:
                if not isinstance(level, dict) or not level.get("uuid"):
                    continue
                levels[str(level["uuid"]).lower()] = {
                    "name": (level.get("displayName") or skin_name).strip() or skin_name,
                    "weapon": gun or None,
                    "icon": level.get("displayIcon") or skin_icon,
                    "tierId": tier_id,
                }
    _SKIN_LEVELS.clear()
    _SKIN_LEVELS.update(levels)
    return weapons, skins


def _guns() -> tuple[dict[str, Any], dict[str, Any]]:
    # The whole answer is a few MB, so only the tables made from it are kept.
    return get("weapons", _by_id) or ({}, {})


def skin_level(level_id: str | None) -> dict[str, Any] | None:
    """Return a weapon skin level's name, weapon, icon and content tier id."""
    if not level_id:
        return None
    _guns()
    entry = _SKIN_LEVELS.get(level_id.lower())
    return dict(entry) if entry else None


def _tiers(listed: list[dict[str, Any]]) -> dict[str, dict[str, str]]:
    out: dict[str, dict[str, str]] = {}
    for tier in listed:
        uid = str(tier.get("uuid") or "").lower()
        if not uid:
            continue
        raw_name = str(tier.get("displayName") or tier.get("devName") or "").strip()
        short = raw_name.removesuffix(" Edition").strip() or raw_name
        raw_hex = str(tier.get("highlightColor") or "").strip().lstrip("#")
        hex6 = raw_hex[:6]
        color = (
            f"#{hex6.upper()}"
            if len(hex6) == 6 and all(c in "0123456789abcdefABCDEF" for c in hex6)
            else ""
        )
        out[uid] = {"name": short, "color": color}
    return out


def content_tiers() -> dict[str, dict[str, str]]:
    """Return weapon skin edition tiers keyed by lowercase uuid."""
    return get("contenttiers", _tiers) or {}


def _buddies(listed: list[dict[str, Any]]) -> dict[str, dict[str, Any]]:
    return {
        str(b["uuid"]).lower(): {
            "name": str(b.get("displayName") or "").strip(),
            "icon": b.get("displayIcon"),
        }
        for b in listed
        if isinstance(b, dict) and b.get("uuid")
    }


def buddy_level(level_id: str | None) -> dict[str, Any] | None:
    """Return a gun buddy level's name and icon, by its uuid."""
    if not level_id:
        return None
    entry = (get("buddies/levels", _buddies) or {}).get(level_id.lower())
    return dict(entry) if entry else None


def _sprays(listed: list[dict[str, Any]]) -> dict[str, dict[str, Any]]:
    return {
        str(s["uuid"]).lower(): {
            "name": str(s.get("displayName") or "").strip(),
            "icon": s.get("fullTransparentIcon") or s.get("fullIcon") or s.get("displayIcon"),
        }
        for s in listed
        if isinstance(s, dict) and s.get("uuid")
    }


def spray_info(spray_id: str | None) -> dict[str, Any] | None:
    """Return a spray's name and best icon, by its uuid."""
    if not spray_id:
        return None
    entry = (get("sprays", _sprays) or {}).get(spray_id.lower())
    return dict(entry) if entry else None


def _cards(listed: list[dict[str, Any]]) -> dict[str, dict[str, Any]]:
    return {
        str(c["uuid"]).lower(): {
            "name": str(c.get("displayName") or "").strip(),
            "icon": c.get("wideArt") or c.get("displayIcon"),
        }
        for c in listed
        if isinstance(c, dict) and c.get("uuid")
    }


def card_info(card_id: str | None) -> dict[str, Any] | None:
    """Return a player card's name and wide banner art, by its uuid."""
    if not card_id:
        return None
    entry = (get("playercards", _cards) or {}).get(card_id.lower())
    return dict(entry) if entry else None


def weapons() -> list[dict[str, Any]]:
    """Return every weapon's name and icon."""
    return list(_guns()[0].values())


def skin_from_id(skin_id: str, weapon: str) -> dict[str, Any] | None:
    """Return a skin's name without its weapon's, and its icon, by skin id."""
    entry = _guns()[1].get(skin_id.lower()) if skin_id else None
    if entry is None:
        return None
    short = entry["name"].replace(f" {weapon}", "").strip()
    return {"name": short or entry["name"], "icon": entry["icon"]}


WEAPON_ORDER = [
    "Vandal",
    "Phantom",
    "Operator",
    "Sheriff",
    "Classic",
    "Ghost",
    "Frenzy",
    "Bandit",
    "Spectre",
    "Stinger",
    "Bulldog",
    "Guardian",
    "Warden",
    "Marshal",
    "Outlaw",
    "Bucky",
    "Judge",
    "Ares",
    "Odin",
    "Shorty",
    "Melee",
]


def weapon_name(uuid: str) -> str | None:
    """Return a weapon's name by its id."""
    if not uuid:
        return None
    entry = _guns()[0].get(uuid.lower())
    return entry["name"] if entry else None


def weapon_icon(uuid: str) -> str | None:
    """Return a weapon's icon by its id."""
    if not uuid:
        return None
    entry = _guns()[0].get(uuid.lower())
    return entry["icon"] if entry else None


def skins_for_weapon(weapon: str) -> list[Any]:
    """Return every skin a weapon has, by the weapon's name, standard ones left out."""
    key = f"_skinsfor_{weapon.lower()}"
    skins = _guns()[1]
    if key in cache and cache[key][0] is skins:
        return cache[key][1]
    ending = f" {weapon.lower()}"
    found = []
    for skin in skins.values():
        full = skin.get("name") or ""
        lowered = full.lower()
        if skin.get("icon") and lowered.endswith(ending) and not lowered.startswith("standard"):
            found.append({"name": full[: -len(ending)].strip() or full, "icon": skin["icon"]})
    cache[key] = (skins, found)
    return found


_GUN_PLACE = {name: place for place, name in enumerate(WEAPON_ORDER)}


def loadout_weapons(items: dict[str, Any]) -> list[Any]:
    """Return the weapons in a loadout, each with the skin on it."""
    found = []
    for gun_id, item in (items or {}).items():
        gun = weapon_name(gun_id)
        if not gun:
            continue
        socket = ((item or {}).get("Sockets") or {}).get(SKIN_SOCKET) or {}
        skin_id = (socket.get("Item") or {}).get("ID")
        skin = skin_from_id(skin_id, gun) if skin_id else None
        if (
            not skin
            or not skin.get("icon")
            or (skin.get("name") or "").strip().lower() == "standard"
        ):
            skin = {"name": "Standard", "icon": weapon_icon(gun_id)}
        found.append({"weapon": gun, "skin": skin})
    return sorted(found, key=lambda w: _GUN_PLACE.get(str(w["weapon"]), len(_GUN_PLACE)))


def _titles(listed: list[dict[str, Any]]) -> dict[str, str]:
    return {t["uuid"].lower(): t.get("titleText") or "" for t in listed if t.get("uuid")}


def title_text(title_id: str | None) -> str | None:
    """Return what a player's title says, by its id."""
    if not title_id:
        return None
    return (get("playertitles", _titles) or {}).get(title_id.lower()) or None


def player_card(card_id: str | None) -> str | None:
    """Return the address of a player card's wide art, by its id."""
    if not card_id:
        return None
    return f"https://media.valorant-api.com/playercards/{card_id}/wideart.png"


_ABILITY_SLOTS = {"Grenade": "C", "Ability1": "Q", "Ability2": "E", "Ultimate": "X"}


def ability_names(agent: str | None) -> dict[str, str]:
    """Return an agent's ability names keyed by C, Q, E, and X."""
    if not agent:
        return {}
    listed = get("agents?isPlayableCharacter=true", stale_ok=True) or []
    hit = cache.get("_ability_names")
    if hit and hit[0] is listed:
        table = hit[1]
    else:
        table = {}
        for entry in listed:
            if not isinstance(entry, dict):
                continue
            name = str(entry.get("displayName") or "")
            if not name:
                continue
            slots = {
                _ABILITY_SLOTS[ab["slot"]]: str(ab["displayName"])
                for ab in entry.get("abilities") or []
                if isinstance(ab, dict)
                and ab.get("slot") in _ABILITY_SLOTS
                and ab.get("displayName")
            }
            if slots:
                table[name.lower()] = slots
        cache["_ability_names"] = (listed, table)
    return dict(table.get(agent.lower()) or {})


def map_by_url(map_url: str) -> str | None:
    """Return a map's name from its match path, for maps newer than the table in vconstants."""
    # The path's last part does too, which is what's saved for a map that
    # wasn't listed yet when it was played.
    wanted = map_url.rstrip("/").lower()
    for m in get("maps") or []:
        path = (m.get("mapUrl") or "").lower()
        if path and m.get("displayName") and wanted in (path, path.rpartition("/")[2]):
            return m["displayName"]
    return None


_ROMAN = {"I": 1, "V": 5, "X": 10, "L": 50, "C": 100}


def act_number(name: str) -> int | None:
    """Return the number in an act's name, from digits or a roman numeral."""
    words = (name or "").split()
    word = words[-1].upper() if words else ""
    if word.isdigit():
        return int(word)
    if not word or any(c not in _ROMAN for c in word):
        return None
    values = [_ROMAN[c] for c in word]
    return (
        sum(-v if v < after else v for v, after in zip(values, [*values[1:], 0], strict=True))
        or None
    )


def episode_label(name: str | None) -> str | None:
    """Return an episode's short label, like E9, from its name."""
    words = (name or "").split()
    short = next(
        (w for w in words if any(c.isalpha() for c in w) and any(c.isdigit() for c in w)), None
    )
    if short:
        return short.upper()
    if words and words[0].upper() == "EPISODE" and (number := act_number(name or "")):
        return f"E{number}"
    return None


def _season_labels(seasons: list[dict[str, Any]]) -> dict[str, Any]:
    names = {s["uuid"].lower(): s.get("displayName") for s in seasons if s.get("uuid")}
    labels = {}
    for act in seasons:
        number = act_number(act.get("displayName") or "")
        if number is None or "Act" not in (act.get("type") or "") or not act.get("uuid"):
            continue
        episode = episode_label(names.get((act.get("parentUuid") or "").lower()))
        labels[act["uuid"].lower()] = f"{episode} Act {number}" if episode else f"Act {number}"
    return labels


def season_label(season_id: str) -> str | None:
    """Return a season's label, like E9 A3, by its id."""
    if not season_id:
        return None
    return (get("seasons", _season_labels) or {}).get(season_id.lower())


def _self_check() -> None:
    import shutil
    import tempfile
    from concurrent.futures import ThreadPoolExecutor
    from pathlib import Path
    from unittest import mock

    from common.check import check

    listed = [
        {
            "uuid": "G1",
            "displayName": "Vandal",
            "displayIcon": "v.png",
            "skins": [
                {
                    "uuid": "S1",
                    "displayName": " Prime Vandal ",
                    "displayIcon": "p.png",
                    "contentTierUuid": "T1",
                    "levels": [
                        {"uuid": "L1", "displayName": "Prime Vandal", "displayIcon": "l.png"}
                    ],
                }
            ],
        }
    ]

    odd = [{}, {"uuid": "S9", "displayName": None}, *listed[0]["skins"]]
    check(set(_by_id([{**listed[0], "skins": odd}])[1]) == {"s9", "s1"}, "one odd skin cost all")
    check(
        _SKIN_LEVELS.get("l1")
        == {"name": "Prime Vandal", "weapon": "Vandal", "icon": "l.png", "tierId": "t1"}
    )
    check(
        _tiers([{"uuid": "T1", "displayName": "Premium Edition", "highlightColor": "d1548d33"}])
        == {"t1": {"name": "Premium", "color": "#D1548D"}}
    )
    check(
        _buddies([{"uuid": "B1", "displayName": "Backpack Buddy", "displayIcon": "b.png"}])
        == {"b1": {"name": "Backpack Buddy", "icon": "b.png"}}
    )
    check(
        _sprays(
            [
                {
                    "uuid": "SP1",
                    "displayName": "Nice Spray",
                    "fullTransparentIcon": "st.png",
                    "displayIcon": "s.png",
                }
            ]
        )
        == {"sp1": {"name": "Nice Spray", "icon": "st.png"}}
    )
    check(
        _cards([{"uuid": "C1", "displayName": "Port Card", "wideArt": "cw.png"}])
        == {"c1": {"name": "Port Card", "icon": "cw.png"}}
    )
    check(_titles([{}, {"uuid": "T", "titleText": "Ace"}]) == {"t": "Ace"})
    acts = [{"displayName": "ACT 1", "type": "EAresSeasonType::Act"}]
    check(_season_labels([*acts, {**acts[0], "uuid": "A"}]) == {"a": "Act 1"})
    brim = [
        {
            "displayName": "Brimstone",
            "abilities": [
                {"slot": "Grenade", "displayName": "Stim Beacon"},
                {"slot": "Ability1", "displayName": "Incendiary"},
                {"slot": "Ability2", "displayName": "Sky Smoke"},
                {"slot": "Ultimate", "displayName": "Orbital Strike"},
                {"slot": "Passive", "displayName": "Ignored"},
            ],
        }
    ]
    with mock.patch(f"{__name__}.get", return_value=brim):
        check(
            ability_names("Brimstone")
            == {"C": "Stim Beacon", "Q": "Incendiary", "E": "Sky Smoke", "X": "Orbital Strike"}
        )
        check(ability_names("Unknown") == {} and ability_names(None) == {})
    cache.pop("_ability_names", None)

    def slow(*_: Any, **__: Any) -> Any:
        time.sleep(0.05)
        return mock.Mock(json=lambda: {"data": listed})

    kept_in = Path(tempfile.mkdtemp(prefix="valapi-check-"))
    stored = mock.patch(f"{__name__}._stored", lambda path: str(kept_in / f"{path}.json"))
    with stored, mock.patch.object(requests, "get", side_effect=slow) as fetched:
        with ThreadPoolExecutor(max_workers=8) as pool:
            names = list(pool.map(weapon_name, ["g1"] * 8))
        check(names == ["Vandal"] * 8 and fetched.call_count == 1, fetched.call_count)
        check(skin_from_id("s1", "Vandal") == {"name": "Prime", "icon": "p.png"})
        check(
            skin_level("l1")
            == {"name": "Prime Vandal", "weapon": "Vandal", "icon": "l.png", "tierId": "t1"}
        )
        check(skin_level(None) is None and buddy_level(None) is None)
        check(spray_info(None) is None and card_info(None) is None)
        check(weapons() == [{"name": "Vandal", "icon": "v.png"}])
        check(fetched.call_count == 1 and cache["weapons"] != listed, "the whole answer was kept")
        check(skins_for_weapon("Vandal") == [{"name": "Prime", "icon": "p.png"}])
        listed[0]["skins"] = [{"uuid": "S2", "displayName": "New Vandal", "displayIcon": "n.png"}]
        fetched_at["weapons"] -= FRESH_SECS + 1
        check(skin_from_id("s2", "Vandal") == {"name": "New", "icon": "n.png"}, "after a patch")
        check(skins_for_weapon("Vandal") == [{"name": "New", "icon": "n.png"}])
        check(fetched.call_count == 2, fetched.call_count)
        fetched.side_effect = requests.ConnectionError("down")
        check(get("seasons") is None and get("seasons") is None)
        check(fetched.call_count == 3, fetched.call_count)
        for table in (cache, failed_at, fetched_at, _ON_DISK):
            table.clear()
        check(weapons() == [{"name": "Vandal", "icon": "v.png"}], "read back from disk")

        failed_at.clear()
        let_go = threading.Event()

        def hanging(*_: Any, **__: Any) -> Any:
            let_go.wait(10)
            raise requests.Timeout

        fetched.side_effect = hanging
        began = time.monotonic()
        with mock.patch(f"{__name__}._PATIENCE", 0.1):
            check(weapons() and weapons() == [{"name": "Vandal", "icon": "v.png"}])
        check(time.monotonic() - began < 2, "a site that hangs held up a list there's a copy of")
        waiting = list(_ASKING.values())
        let_go.set()
        for asking in waiting:
            asking.join()

        # stale_ok returns a saved disk copy immediately without waiting on _PATIENCE.
        for table in (cache, failed_at, fetched_at, _ON_DISK):
            table.clear()
        let_go.clear()
        began = time.monotonic()
        with mock.patch(f"{__name__}._PATIENCE", 5.0):
            check(get("weapons", _by_id, stale_ok=True) is not None)
        check(time.monotonic() - began < 1.0, "stale_ok waited on a slow network refresh")
        waiting = list(_ASKING.values())
        let_go.set()
        for asking in waiting:
            asking.join()

        # A new install, with the site taking connections and never answering.
        for table in (cache, failed_at, fetched_at, _ON_DISK):
            table.clear()
        failed_at["weapons"] = time.time()
        let_go.clear()
        began = time.monotonic()
        with mock.patch(f"{__name__}._PATIENCE", 0.1):
            for _ in range(20):
                check(get("titles") is None and get("acts") is None)
        check(time.monotonic() - began < 2, "every list waited out a site that hangs")
        _take("bundles", listed, None)
        check("weapons" in failed_at, "one list's answer had a failed one asked for again")
        waiting = list(_ASKING.values())
        let_go.set()
        for asking in waiting:
            asking.join()

        for table in (cache, failed_at, fetched_at, _ON_DISK):
            table.clear()
        fetched.side_effect = slow
        with mock.patch(f"{__name__}.read_json", side_effect=PermissionError("held")):
            check(weapons() != [], "a saved copy in use stopped the site being asked")

        maps = [{"mapUrl": "/Game/Maps/Newcode/Newcode", "displayName": "New Map"}]
        cache["maps"], fetched_at["maps"] = maps, time.time()
        check(map_by_url("/Game/Maps/Newcode/Newcode") == map_by_url("Newcode") == "New Map")
        check(map_by_url("Elsewhere") is None)
        cache["contenttiers"], fetched_at["contenttiers"] = (
            {"t1": {"name": "Premium", "color": "#D1548D"}},
            time.time(),
        )
        check(content_tiers()["t1"]["name"] == "Premium")
    shutil.rmtree(kept_in, ignore_errors=True)
    print("valapi self-check OK (one fetch between threads, hourly, a site that hangs, offline)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
