# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Your Daily Shop, Accessory Shop, and Night Market, cached until each rotation."""

from __future__ import annotations

import logging
import math
import re
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import overseerlog
import requests
import valapi
from common.check import check
from common.jsonstore import data_path, read_json, write_atomic
from common.png import is_whole, save_png
from lookups import is_throttled
from riot_client import LocalAuth
from riot_local import ClientNotReadyError
from riot_log import GameNotStartedError

LOG = overseerlog.get_logger("storefront")

VP_ID = "85ad13f7-3d1b-5128-9eb2-7cd8ee0b5741"
KC_ID = "85ca954a-41f2-ce94-9b45-8ca3dd39a00d"

BUDDY_TYPE = "dd3bf334-87f3-40bd-b043-682a57a8dc3a"
CARD_TYPE = "3f296c07-64c3-494c-923b-fe692a4fa1bd"
SPRAY_TYPE = "d5f120f8-ff8c-4aac-92ea-f2b5acbe9475"
TITLE_TYPE = "de7caa6b-adf7-4588-bbd1-143831e786c6"

STORE_DIR = Path(data_path("store"))
ART_DIR = STORE_DIR / "art"
CACHE_FILE = STORE_DIR / "cache.json"

_MEDIA = "media.valorant-api.com"
_UUID = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
_LOCK = threading.Lock()
_FETCH_LOCK = threading.Lock()
_RETRY_SECS = 300.0
_ART_RETRY_SECS = 600.0
_CLOCK_SLACK = 2.0
_MIN_TS = 86400.0
_MAX_TS = 32_500_000_000.0
_FAILED_AT: dict[str, float] = {}
_ART_FAILED: dict[str, float] = {}


def _dict(value: Any) -> dict[str, Any]:
    return value if isinstance(value, dict) else {}


def _valid_ts(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    ts = float(value)
    return ts if math.isfinite(ts) and _MIN_TS <= ts <= _MAX_TS else None


def last_daily_reset(now: float) -> float:
    """Return the most recent 00:00 UTC daily store rotation at or before `now`."""
    dt = datetime.fromtimestamp(now, tz=UTC)
    return dt.replace(hour=0, minute=0, second=0, microsecond=0).timestamp()


def next_daily_reset(now: float) -> float:
    """Return the next 00:00 UTC daily store rotation after `now`."""
    return last_daily_reset(now) + 86400.0


def last_weekly_reset(now: float) -> float:
    """Return the most recent Wednesday 00:00 UTC accessory rotation at or before `now`."""
    dt = datetime.fromtimestamp(now, tz=UTC)
    day_start = dt.replace(hour=0, minute=0, second=0, microsecond=0)
    # Wednesday is weekday 2 in Python (Monday = 0).
    days_back = (day_start.weekday() - 2) % 7
    return (day_start - timedelta(days=days_back)).timestamp()


def _clock(local: datetime, *, always_minutes: bool) -> str:
    hour = local.hour % 12 or 12
    suffix = "AM" if local.hour < 12 else "PM"
    if always_minutes or local.minute:
        return f"{hour}:{local.minute:02d} {suffix}"
    return f"{hour} {suffix}"


def _local_rounded(ts: float) -> datetime:
    # Riot truncates remaining seconds, so 00:00 UTC often lands at 6:59:59 PM.
    snapped = round(ts / 60.0) * 60.0
    return datetime.fromtimestamp(snapped, tz=UTC).astimezone()


def format_short(ts: float, now: float) -> str:
    """Format `ts` in the local timezone for a compact section header, like 'Tue 7 PM'."""
    if _valid_ts(ts) is None or _valid_ts(now) is None:
        return ""
    local = _local_rounded(ts)
    ref = datetime.fromtimestamp(now, tz=UTC).astimezone()
    delta_days = (local.date() - ref.date()).days
    clock = _clock(local, always_minutes=False)
    if delta_days == 0:
        return f"Today {clock}"
    if delta_days == 1:
        return f"Tomorrow {clock}"
    if delta_days == -1:
        return f"Yesterday {clock}"
    if -6 <= delta_days <= 6:
        return f"{local.strftime('%a')} {clock}"
    return f"{local.strftime('%b')} {local.day}, {clock}"


def format_long(ts: float, now: float) -> str:
    """Format `ts` in the local timezone for a sentence, like 'Tuesday at 7:00 PM'."""
    if _valid_ts(ts) is None or _valid_ts(now) is None:
        return ""
    local = _local_rounded(ts)
    ref = datetime.fromtimestamp(now, tz=UTC).astimezone()
    delta_days = (local.date() - ref.date()).days
    clock = _clock(local, always_minutes=True)
    if delta_days == 0:
        return f"today at {clock}"
    if delta_days == 1:
        return f"tomorrow at {clock}"
    if delta_days == -1:
        return f"yesterday at {clock}"
    if -6 <= delta_days <= 6:
        return f"on {local.strftime('%A')} at {clock}"
    month = local.strftime("%b")
    return f"on {local.strftime('%A')}, {month} {local.day} at {clock}"


def _clean_suffix(name: str, suffix: str) -> str:
    if name.lower().endswith(suffix.lower()) and len(name) > len(suffix):
        return name[: -len(suffix)].strip()
    return name


def _whole_int(value: Any) -> int | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        return None
    n = int(value)
    return n if n >= 0 else None


def _art_path(item_id: str | None) -> Path | None:
    clean = str(item_id or "").strip().lower()
    if not _UUID.fullmatch(clean):
        return None
    return ART_DIR / f"{clean}.png"


def _allowed_url(url: object) -> str | None:
    raw = str(url or "").strip()
    parsed = urlparse(raw)
    if parsed.scheme != "https" or parsed.netloc != _MEDIA:
        return None
    return raw


def _download_one(item_id: str, url: str) -> str | None:
    path = _art_path(item_id)
    if path is None:
        return None
    if is_whole(path):
        return str(path)
    safe = _allowed_url(url)
    if not safe:
        return None
    try:
        save_png(safe, path, timeout=8)
    except (requests.RequestException, OSError, ValueError) as e:
        LOG.warning("could not fetch store art %s: %r", item_id, e)
        return None
    return str(path) if is_whole(path) else None


def _ensure_art(items: list[dict[str, Any]], *, fetch: bool, now: float) -> None:
    missing: list[tuple[dict[str, Any], str, str]] = []
    for item in items:
        item_id = str(item.get("itemId") or "").lower()
        path = _art_path(item_id)
        if path is not None and is_whole(path):
            item["art"] = str(path)
            continue
        item["art"] = None
        url = _allowed_url(item.get("artUrl"))
        failed_at = _ART_FAILED.get(item_id, 0.0)
        if fetch and path is not None and url and now - failed_at >= _ART_RETRY_SECS:
            missing.append((item, item_id, url))
    if not missing:
        return
    with ThreadPoolExecutor(max_workers=4, thread_name_prefix="store-art") as pool:
        futures = [(item, uid, pool.submit(_download_one, uid, url)) for item, uid, url in missing]
        for item, uid, fut in futures:
            got = fut.result()
            item["art"] = got
            if got is None:
                _ART_FAILED[uid] = now
            else:
                _ART_FAILED.pop(uid, None)


def _prune_art(store_cache: dict[str, Any]) -> None:
    if not ART_DIR.is_dir():
        return
    keep: set[str] = set()
    accounts = store_cache.get("accounts")
    if isinstance(accounts, dict):
        for entry in accounts.values():
            if not isinstance(entry, dict):
                continue
            for key in ("daily", "accessory", "nightMarket"):
                sec = entry.get(key)
                if not isinstance(sec, dict):
                    continue
                for item in sec.get("items") or []:
                    if isinstance(item, dict) and item.get("itemId"):
                        keep.add(str(item["itemId"]).lower())
    for png in ART_DIR.glob("*.png"):
        if png.stem.lower() not in keep:
            try:
                png.unlink()
            except OSError:
                LOG.debug("could not remove old store art %s", png)


def _read_cache() -> dict[str, Any]:
    raw = read_json(str(CACHE_FILE), {})
    if not isinstance(raw, dict):
        return {"lastPuuid": None, "accounts": {}}
    accounts = raw.get("accounts")
    if not isinstance(accounts, dict):
        accounts = {}
    last = raw.get("lastPuuid")
    return {"lastPuuid": last if isinstance(last, str) and last else None, "accounts": accounts}


def _write_cache(store_cache: dict[str, Any]) -> None:
    write_atomic(str(CACHE_FILE), store_cache, prefix=".store-", durable=False)


def _section_fresh(sec: Any, now: float) -> bool:
    if not isinstance(sec, dict):
        return False
    exp = _valid_ts(sec.get("expiresAt"))
    # Stay fresh until _CLOCK_SLACK seconds past expiry so the refresh fires
    # after Riot has actually rolled over the rotation.
    return exp is not None and now - _CLOCK_SLACK < exp


def _needs_refresh(entry: dict[str, Any] | None, now: float) -> bool:
    if not isinstance(entry, dict):
        return True
    return not all(
        _section_fresh(entry.get(key), now) for key in ("daily", "accessory", "nightMarket")
    )


def _parse_weapon_item(
    offer_id: str | None,
    item_id: str,
    price: int | None,
    tiers: dict[str, dict[str, str]],
    extra: dict[str, Any] | None = None,
) -> dict[str, Any]:
    info = valapi.skin_level(item_id) or {}
    tier_info = tiers.get(str(info.get("tierId") or "").lower()) or {}
    item: dict[str, Any] = {
        "offerId": offer_id or item_id,
        "itemId": item_id.lower(),
        "name": info.get("name") or "Unknown Skin",
        "weapon": info.get("weapon"),
        "tier": tier_info.get("name") or None,
        "tierColor": tier_info.get("color") or None,
        "price": price,
        "artUrl": _allowed_url(info.get("icon")),
        "art": None,
        "seen": True,
    }
    if not info:
        item["unresolved"] = True
    if extra:
        item.update(extra)
    return item


def _parse_daily(
    raw: dict[str, Any], now: float, tiers: dict[str, dict[str, str]]
) -> dict[str, Any]:
    panel = raw.get("SkinsPanelLayout")
    if not isinstance(panel, dict):
        return {"items": [], "expiresAt": next_daily_reset(now)}
    rem = _whole_int(panel.get("SingleItemOffersRemainingDurationInSeconds"))
    expires_at = (
        (now + 60.0)
        if rem is not None and rem < _CLOCK_SLACK
        else ((now + rem) if rem is not None else next_daily_reset(now))
    )
    offers = panel.get("SingleItemStoreOffers")
    items: list[dict[str, Any]] = []
    if isinstance(offers, list) and offers:
        for offer in offers:
            if not isinstance(offer, dict):
                continue
            rewards = offer.get("Rewards") or []
            reward = _dict(rewards[0]) if isinstance(rewards, list) and rewards else {}
            item_id = str(reward.get("ItemID") or "").strip()
            if not item_id:
                continue
            price = _whole_int(_dict(offer.get("Cost")).get(VP_ID))
            items.append(_parse_weapon_item(offer.get("OfferID"), item_id, price, tiers))
    else:
        items.extend(
            _parse_weapon_item(None, item_id.strip(), None, tiers)
            for item_id in panel.get("SingleItemOffers") or []
            if isinstance(item_id, str) and item_id.strip()
        )
    return {"items": items, "expiresAt": expires_at}


def _resolve_accessory(
    item_type: str, item_id: str
) -> tuple[str, str, str | None, str | None, bool]:
    kind_id = item_type.lower()
    if kind_id == BUDDY_TYPE:
        info = valapi.buddy_level(item_id) or {}
        name = _clean_suffix(str(info.get("name") or "Gun Buddy"), " Buddy")
        return "Gun Buddy", name, None, _allowed_url(info.get("icon")), bool(info)
    if kind_id == CARD_TYPE:
        info = valapi.card_info(item_id) or {}
        name = _clean_suffix(str(info.get("name") or "Player Card"), " Card")
        return "Player Card", name, None, _allowed_url(info.get("icon")), bool(info)
    if kind_id == SPRAY_TYPE:
        info = valapi.spray_info(item_id) or {}
        name = _clean_suffix(str(info.get("name") or "Spray"), " Spray")
        return "Spray", name, None, _allowed_url(info.get("icon")), bool(info)
    if kind_id == TITLE_TYPE:
        title = valapi.title_text(item_id)
        return "Title", title or "Player Title", title or "Player Title", None, bool(title)
    return "Accessory", "Accessory", None, None, True


def _parse_accessory(raw: dict[str, Any], now: float) -> dict[str, Any]:
    acc = raw.get("AccessoryStore")
    if not isinstance(acc, dict):
        return {"items": [], "expiresAt": last_weekly_reset(now) + 7 * 86400.0}
    rem = _whole_int(acc.get("AccessoryStoreRemainingDurationInSeconds"))
    expires_at = (
        (now + 60.0)
        if rem is not None and rem < _CLOCK_SLACK
        else ((now + rem) if rem is not None else last_weekly_reset(now) + 7 * 86400.0)
    )
    items: list[dict[str, Any]] = []
    for entry in acc.get("AccessoryStoreOffers") or []:
        if not isinstance(entry, dict):
            continue
        offer = _dict(entry.get("Offer"))
        rewards = offer.get("Rewards") or []
        reward = _dict(rewards[0]) if isinstance(rewards, list) and rewards else {}
        item_id = str(reward.get("ItemID") or "").strip()
        item_type = str(reward.get("ItemTypeID") or "").strip()
        if not item_id:
            continue
        price = _whole_int(_dict(offer.get("Cost")).get(KC_ID))
        kind, name, title_text, art_url, resolved = _resolve_accessory(item_type, item_id)
        item: dict[str, Any] = {
            "offerId": offer.get("OfferID") or item_id,
            "itemId": item_id.lower(),
            "itemTypeId": item_type.lower(),
            "kind": kind,
            "name": name,
            "titleText": title_text,
            "price": price,
            "artUrl": art_url,
            "art": None,
        }
        if not resolved:
            item["unresolved"] = True
        items.append(item)
    return {"items": items, "expiresAt": expires_at}


def _parse_night_market(
    raw: dict[str, Any],
    now: float,
    tiers: dict[str, dict[str, str]],
    prev_nm: dict[str, Any] | None,
    prev_flipped: list[str],
) -> tuple[dict[str, Any], list[str]]:
    bonus = raw.get("BonusStore")
    if not isinstance(bonus, dict) or not (bonus.get("BonusStoreOffers") or []):
        return {"active": False, "known": True, "items": [], "expiresAt": next_daily_reset(now)}, []
    rem = _whole_int(bonus.get("BonusStoreRemainingDurationInSeconds"))
    if rem is not None and rem < _CLOCK_SLACK:
        return {"active": False, "known": True, "items": [], "expiresAt": next_daily_reset(now)}, []
    expires_at = (now + rem) if rem is not None else next_daily_reset(now)
    prev_ids = {
        str(i.get("offerId") or "")
        for i in (_dict(prev_nm).get("items") or [])
        if isinstance(i, dict) and i.get("offerId")
    }
    raw_offers = [e for e in bonus.get("BonusStoreOffers") or [] if isinstance(e, dict)]
    cur_ids = {
        str(e.get("BonusOfferID") or _dict(e.get("Offer")).get("OfferID") or "") for e in raw_offers
    }
    same_window = bool(_dict(prev_nm).get("active")) and bool(prev_ids) and prev_ids == cur_ids
    kept_flips = set(prev_flipped) if same_window else set()
    items: list[dict[str, Any]] = []
    valid_ids: set[str] = set()
    for entry in raw_offers:
        offer = _dict(entry.get("Offer"))
        rewards = offer.get("Rewards") or []
        reward = _dict(rewards[0]) if isinstance(rewards, list) and rewards else {}
        item_id = str(reward.get("ItemID") or "").strip()
        if not item_id:
            continue
        offer_id = str(entry.get("BonusOfferID") or offer.get("OfferID") or item_id)
        valid_ids.add(offer_id)
        base_price = _whole_int(_dict(offer.get("Cost")).get(VP_ID))
        disc_price = _whole_int(_dict(entry.get("DiscountCosts")).get(VP_ID))
        disc_pct = _whole_int(entry.get("DiscountPercent"))
        seen = bool(entry.get("IsSeen")) or offer_id in kept_flips
        items.append(
            _parse_weapon_item(
                offer_id,
                item_id,
                disc_price if disc_price is not None else base_price,
                tiers,
                {
                    "basePrice": base_price,
                    "discountPct": disc_pct,
                    "seen": seen,
                },
            )
        )
    if not items:
        return {"active": False, "known": True, "items": [], "expiresAt": next_daily_reset(now)}, []
    flipped = sorted(kept_flips & valid_ids)
    return {"active": True, "known": True, "items": items, "expiresAt": expires_at}, flipped


def _enrich_unresolved(entry: dict[str, Any]) -> bool:
    """Fill in metadata for items whose initial valapi lookup failed, without calling Riot."""
    changed = False
    tiers: dict[str, dict[str, str]] | None = None
    for sec_key in ("daily", "nightMarket"):
        sec = _dict(entry.get(sec_key))
        for item in sec.get("items") or []:
            if not isinstance(item, dict) or not item.get("unresolved"):
                continue
            item_id = str(item.get("itemId") or "")
            info = valapi.skin_level(item_id) or {}
            if not info:
                continue
            if tiers is None:
                tiers = valapi.content_tiers()
            tier_info = tiers.get(str(info.get("tierId") or "").lower()) or {}
            item["name"] = info.get("name") or item.get("name") or "Unknown Skin"
            item["weapon"] = info.get("weapon")
            item["tier"] = tier_info.get("name") or None
            item["tierColor"] = tier_info.get("color") or None
            item["artUrl"] = _allowed_url(info.get("icon"))
            item.pop("unresolved", None)
            changed = True
    acc_sec = _dict(entry.get("accessory"))
    for item in acc_sec.get("items") or []:
        if not isinstance(item, dict) or not item.get("unresolved"):
            continue
        item_type = str(item.get("itemTypeId") or "")
        item_id = str(item.get("itemId") or "")
        if not item_type or not item_id:
            continue
        kind, name, title_text, art_url, resolved = _resolve_accessory(item_type, item_id)
        if not resolved:
            continue
        item["kind"] = kind
        item["name"] = name
        item["titleText"] = title_text
        item["artUrl"] = art_url
        item.pop("unresolved", None)
        changed = True
    return changed


def _parse_wallet(raw: dict[str, Any], prev: dict[str, Any] | None) -> dict[str, Any]:
    balances = raw.get("Balances") if isinstance(raw, dict) else None
    if not isinstance(balances, dict):
        return dict(prev) if isinstance(prev, dict) else {"vp": None, "kc": None}
    return {
        "vp": _whole_int(balances.get(VP_ID)),
        "kc": _whole_int(balances.get(KC_ID)),
    }


def _annotate_section(
    sec: dict[str, Any] | None,
    now: float,
    fallback_reset: float,
) -> dict[str, Any]:
    base = dict(sec) if isinstance(sec, dict) else {}
    exp_ts = _valid_ts(base.get("expiresAt"))
    ref_ts = exp_ts if exp_ts is not None and fallback_reset <= exp_ts <= now else fallback_reset
    return {
        **base,
        "expiresAt": exp_ts,
        "expiresShort": format_short(exp_ts, now) if exp_ts is not None else None,
        "expiresLong": format_long(exp_ts, now) if exp_ts is not None else None,
        "refreshedShort": format_short(ref_ts, now),
        "refreshedLong": format_long(ref_ts, now),
    }


def _strip_urls(items: list[dict[str, Any]]) -> list[dict[str, Any]]:
    hidden = {"artUrl", "itemTypeId", "unresolved"}
    return [{k: v for k, v in item.items() if k not in hidden} for item in items]


def _present(
    puuid: str | None,
    entry: dict[str, Any] | None,
    *,
    signed_in: bool,
    now: float,
    note: str | None = None,
) -> dict[str, Any]:
    daily_reset = last_daily_reset(now)
    weekly_reset = last_weekly_reset(now)
    if not isinstance(entry, dict):
        return {
            "puuid": puuid,
            "fetchedAt": None,
            "signedIn": signed_in,
            "wallet": {"vp": None, "kc": None},
            "daily": _annotate_section({"items": []}, now, daily_reset),
            "accessory": _annotate_section({"items": []}, now, weekly_reset),
            "nightMarket": _annotate_section(
                {"active": False, "known": False, "items": []}, now, daily_reset
            ),
            "note": note,
        }
    daily = _annotate_section(entry.get("daily"), now, daily_reset)
    accessory = _annotate_section(entry.get("accessory"), now, weekly_reset)
    nm = _annotate_section(entry.get("nightMarket"), now, daily_reset)
    daily["items"] = _strip_urls(list(daily.get("items") or []))
    accessory["items"] = _strip_urls(list(accessory.get("items") or []))
    nm["items"] = _strip_urls(list(nm.get("items") or []))
    raw_wallet = entry.get("wallet")
    wallet: dict[str, Any] = raw_wallet if isinstance(raw_wallet, dict) else {}
    return {
        "puuid": puuid,
        "fetchedAt": entry.get("fetchedAt"),
        "signedIn": signed_in,
        "wallet": {"vp": wallet.get("vp"), "kc": wallet.get("kc")},
        "daily": daily,
        "accessory": accessory,
        "nightMarket": nm,
        "note": note,
    }


def _signed_in_auth() -> tuple[LocalAuth | None, str | None, str | None]:
    """Return `(auth, puuid, note)` for the local Riot Client without touching the game."""
    if not LocalAuth.available():
        return None, None, None
    try:
        auth = LocalAuth()
        auth.headers()
    except ClientNotReadyError:
        return None, None, None
    except GameNotStartedError:
        # Riot Client is signed in, but VALORANT hasn't run on this account yet
        # so ShooterGame.log does not have its shard.
        puuid: str | None = None
        try:
            bare = LocalAuth(region=False)
            bare.headers()
            puuid = bare.puuid or None
        except Exception:
            puuid = None
        return (
            None,
            puuid,
            (
                "Open VALORANT once on this account so Overseer knows its region, "
                "then your store will load here."
            ),
        )
    except Exception as e:
        LOG.warning("storefront sign-in check failed: %r", e)
        return None, None, None
    return auth, auth.puuid or None, None


def _fetch_live(
    auth: LocalAuth,
    prev: dict[str, Any] | None,
    now: float,
) -> tuple[dict[str, Any] | None, str | None]:
    raw = auth.storefront()
    if is_throttled(raw):
        return None, "Riot is limiting store requests right now. Overseer will try again shortly."
    if not isinstance(raw, dict) or not ("AccessoryStore" in raw or "SkinsPanelLayout" in raw):
        LOG.warning("unexpected storefront payload: %s", str(raw)[:200])
        return None, "Riot didn't return your store just now. Overseer will try again shortly."
    wallet_raw = auth.pd_get(f"/store/v1/wallet/{auth.puuid}")
    tiers = valapi.content_tiers()
    prev_nm = prev.get("nightMarket") if isinstance(prev, dict) else None
    prev_flipped = list(prev.get("flipped") or []) if isinstance(prev, dict) else []
    daily = _parse_daily(raw, now, tiers)
    accessory = _parse_accessory(raw, now)
    night_market, flipped = _parse_night_market(raw, now, tiers, prev_nm, prev_flipped)
    wallet = _parse_wallet(wallet_raw, prev.get("wallet") if isinstance(prev, dict) else None)
    all_items = [*daily["items"], *accessory["items"], *night_market["items"]]
    _ensure_art(all_items, fetch=True, now=now)
    return (
        {
            "fetchedAt": now,
            "wallet": wallet,
            "daily": daily,
            "accessory": accessory,
            "nightMarket": night_market,
            "flipped": flipped,
        },
        None,
    )


def _merge_concurrent_flips(fresh: dict[str, Any], saved: dict[str, Any] | None) -> None:
    """Preserve any Night Market card flipped locally while a live refresh was in flight."""
    if not isinstance(saved, dict):
        return
    saved_flips = set(saved.get("flipped") or [])
    if not saved_flips:
        return
    nm = _dict(fresh.get("nightMarket"))
    items = nm.get("items") or []
    valid = {str(i.get("offerId") or "") for i in items if isinstance(i, dict) and i.get("offerId")}
    kept = (set(fresh.get("flipped") or []) | saved_flips) & valid
    fresh["flipped"] = sorted(kept)
    for item in items:
        if isinstance(item, dict) and str(item.get("offerId") or "") in kept:
            item["seen"] = True


def _ensure_entry_art(entry: dict[str, Any], *, fetch: bool, now: float) -> None:
    for key in ("daily", "accessory", "nightMarket"):
        sec = entry.get(key)
        if isinstance(sec, dict) and isinstance(sec.get("items"), list):
            _ensure_art(sec["items"], fetch=fetch, now=now)


def snapshot(puuid_hint: str | None = None, *, saved_only: bool = False) -> dict[str, Any]:
    """Return cached store sections, refreshing from Riot once when a rotation has passed."""
    now = time.time()
    auth: LocalAuth | None = None
    puuid: str | None = None
    note: str | None = None
    if not saved_only:
        auth, puuid, note = _signed_in_auth()
    signed_in = auth is not None

    with _LOCK:
        store_cache = _read_cache()
        active_puuid = puuid or puuid_hint or store_cache.get("lastPuuid")
        entry = store_cache["accounts"].get(active_puuid) if active_puuid else None
        need_live = (
            not saved_only
            and auth is not None
            and bool(active_puuid)
            and _needs_refresh(entry, now)
            and now - _FAILED_AT.get(str(active_puuid), 0.0) >= _RETRY_SECS
        )

    if need_live and auth is not None and active_puuid:
        with _FETCH_LOCK:
            with _LOCK:
                store_cache = _read_cache()
                entry = store_cache["accounts"].get(active_puuid)
                still_due = (
                    _needs_refresh(entry, now)
                    and now - _FAILED_AT.get(active_puuid, 0.0) >= _RETRY_SECS
                )
            if still_due:
                fresh, err = _fetch_live(auth, entry, now)
                with _LOCK:
                    store_cache = _read_cache()
                    if fresh is not None:
                        _merge_concurrent_flips(fresh, store_cache["accounts"].get(active_puuid))
                        _FAILED_AT.pop(active_puuid, None)
                        store_cache["accounts"][active_puuid] = fresh
                        store_cache["lastPuuid"] = active_puuid
                        _write_cache(store_cache)
                        _prune_art(store_cache)
                        entry = fresh
                    else:
                        _FAILED_AT[active_puuid] = now
                        note = err
                        entry = store_cache["accounts"].get(active_puuid)
    else:
        enriched = False
        if isinstance(entry, dict):
            if not saved_only:
                enriched = _enrich_unresolved(entry)
            _ensure_entry_art(entry, fetch=not saved_only, now=now)
        if not saved_only and auth is not None and active_puuid and isinstance(entry, dict):
            with _LOCK:
                store_cache = _read_cache()
                saved = store_cache["accounts"].get(active_puuid)
                same_gen = not isinstance(saved, dict) or saved.get("fetchedAt") == entry.get(
                    "fetchedAt"
                )
                dirty = store_cache.get("lastPuuid") != active_puuid or (enriched and same_gen)
                if dirty:
                    if same_gen:
                        _merge_concurrent_flips(entry, saved)
                        store_cache["accounts"][active_puuid] = entry
                    else:
                        entry = saved
                    store_cache["lastPuuid"] = active_puuid
                    _write_cache(store_cache)
    return _present(active_puuid, entry, signed_in=signed_in, now=now, note=note)


def flip(offer_id: object, puuid_hint: str | None = None) -> dict[str, Any]:
    """Record that the player flipped a Night Market card locally in Overseer."""
    oid = str(offer_id or "").strip()
    if not oid or len(oid) > 80:
        return {"ok": False}
    with _LOCK:
        store_cache = _read_cache()
        accounts: dict[str, Any] = store_cache["accounts"]
        puuid = puuid_hint or store_cache.get("lastPuuid")
        entry = accounts.get(puuid) if puuid else None
        if not isinstance(entry, dict):
            return {"ok": False}
        nm = entry.get("nightMarket")
        if not isinstance(nm, dict):
            return {"ok": False}
        matched = False
        for item in nm.get("items") or []:
            if isinstance(item, dict) and item.get("offerId") == oid:
                item["seen"] = True
                matched = True
        if not matched:
            return {"ok": False}
        flipped = set(entry.get("flipped") or [])
        flipped.add(oid)
        entry["flipped"] = sorted(flipped)
        _write_cache(store_cache)
        return {"ok": True}


def _self_check() -> None:
    import tempfile
    from unittest import mock

    # Wednesday 2027-01-06 00:00 UTC is the weekly reset after Tue Jan 5 7 PM EST.
    wed = datetime(2027, 1, 6, 0, 0, tzinfo=UTC).timestamp()
    tue = wed - 3600.0
    check(last_daily_reset(wed + 45) == wed)
    check(next_daily_reset(wed + 45) == wed + 86400.0)
    check(last_weekly_reset(wed + 45) == wed)
    check(last_weekly_reset(tue) == wed - 7 * 86400.0)
    check(bool(format_short(wed, wed)) and bool(format_long(wed, wed)))
    check("," in format_short(wed + 8 * 86400.0, wed), "7+ days out includes calendar date")
    check(format_short(float("nan"), wed) == "" and _whole_int(float("inf")) is None)
    check(_section_fresh({"expiresAt": wed + 100.0}, wed + 99.0), "fresh 1s before expiry")
    check(not _section_fresh({"expiresAt": wed + 100.0}, wed + 102.5), "stale past slack")
    check(_allowed_url("https://media.valorant-api.com/x.png") is not None)
    check(_allowed_url("https://localhost/x.png") is None)
    check(_allowed_url("http://media.valorant-api.com/x.png") is None)
    check(_art_path("../../bad") is None)

    skin_id = "11111111-1111-1111-1111-111111111111"
    buddy_id = "22222222-2222-2222-2222-222222222222"
    title_id = "33333333-3333-3333-3333-333333333333"
    nm_skin_id = "44444444-4444-4444-4444-444444444444"
    stale_id = "99999999-9999-9999-9999-999999999999"

    payload = {
        "SkinsPanelLayout": {
            "SingleItemOffersRemainingDurationInSeconds": 3600,
            "SingleItemStoreOffers": [
                {
                    "OfferID": "d1",
                    "Cost": {VP_ID: 1775},
                    "Rewards": [{"ItemID": skin_id}],
                }
            ],
        },
        "AccessoryStore": {
            "AccessoryStoreRemainingDurationInSeconds": 7 * 86400,
            "AccessoryStoreOffers": [
                {
                    "Offer": {
                        "OfferID": "a1",
                        "Cost": {KC_ID: 5500},
                        "Rewards": [{"ItemTypeID": BUDDY_TYPE, "ItemID": buddy_id}],
                    }
                },
                {
                    "Offer": {
                        "OfferID": "a2",
                        "Cost": {KC_ID: 2500},
                        "Rewards": [{"ItemTypeID": TITLE_TYPE, "ItemID": title_id}],
                    }
                },
            ],
        },
        "BonusStore": {
            "BonusStoreRemainingDurationInSeconds": 10 * 86400,
            "BonusStoreOffers": [
                {
                    "BonusOfferID": "nm1",
                    "Offer": {
                        "OfferID": "nm1",
                        "Cost": {VP_ID: 1775},
                        "Rewards": [{"ItemID": nm_skin_id}],
                    },
                    "DiscountPercent": 34,
                    "DiscountCosts": {VP_ID: 1172},
                    "IsSeen": False,
                }
            ],
        },
    }

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        art_dir = root / "art"
        art_dir.mkdir(parents=True)
        stale_png = art_dir / f"{stale_id}.png"
        stale_png.write_bytes(b"\x89PNG\r\n\x1a\n" + b"\x00" * 16 + b"IEND\xaeB`\x82")

        fake_auth = mock.Mock()
        fake_auth.puuid = "me-puuid"
        fake_auth.storefront.return_value = payload
        fake_auth.pd_get.return_value = {"Balances": {VP_ID: 1250, KC_ID: 6752}}

        def fake_save(_url: str, path: Path, **_kw: Any) -> bool:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"\x89PNG\r\n\x1a\n" + b"\x00" * 16 + b"IEND\xaeB`\x82")
            return True

        with (
            mock.patch(f"{__name__}.STORE_DIR", root),
            mock.patch(f"{__name__}.ART_DIR", art_dir),
            mock.patch(f"{__name__}.CACHE_FILE", root / "cache.json"),
            mock.patch(f"{__name__}._FAILED_AT", {}),
            mock.patch(f"{__name__}._ART_FAILED", {}),
            mock.patch(f"{__name__}.save_png", side_effect=fake_save),
            mock.patch(
                f"{__name__}._signed_in_auth", return_value=(fake_auth, "me-puuid", None)
            ) as signed,
            mock.patch.object(
                valapi,
                "skin_level",
                return_value={
                    "name": "Prime Vandal",
                    "weapon": "Vandal",
                    "icon": f"https://{_MEDIA}/weaponskinlevels/{skin_id}/displayicon.png",
                    "tierId": "t-prem",
                },
            ),
            mock.patch.object(
                valapi,
                "content_tiers",
                return_value={"t-prem": {"name": "Premium", "color": "#D1548D"}},
            ),
            mock.patch.object(
                valapi,
                "buddy_level",
                return_value={
                    "name": "Backpack Buddy",
                    "icon": f"https://{_MEDIA}/buddies/{buddy_id}/displayicon.png",
                },
            ),
            mock.patch.object(valapi, "title_text", return_value="Bestie"),
            mock.patch("time.time", return_value=wed + 100.0) as clock,
        ):
            first = snapshot()
            check(fake_auth.storefront.call_count == 1, "should pull once on empty cache")
            check(first["wallet"] == {"vp": 1250, "kc": 6752})
            check(first["daily"]["items"][0]["name"] == "Prime Vandal")
            check(first["accessory"]["items"][0]["name"] == "Backpack")
            check(first["accessory"]["items"][1]["titleText"] == "Bestie")
            check(first["nightMarket"]["active"] and not first["nightMarket"]["items"][0]["seen"])
            check(not stale_png.exists(), "stale store PNG was not pruned")

            # Second call within rotation window makes zero Riot calls.
            clock.return_value = wed + 500.0
            again = snapshot()
            check(fake_auth.storefront.call_count == 1, "cached store pulled Riot again")
            check(again["daily"]["items"][0]["art"] is not None)

            # Local Night Market flip persists across reads.
            check(flip("nm1") == {"ok": True})
            flipped = snapshot()
            check(flipped["nightMarket"]["items"][0]["seen"] is True)
            check(fake_auth.storefront.call_count == 1)

            # After daily reset with Riot Client closed: serves cached weekly accessory
            # and marks daily as past expiresAt with refreshed labels.
            signed.return_value = (None, None, None)
            clock.return_value = wed + 4000.0
            offline = snapshot()
            check(not offline["signedIn"])
            check(offline["daily"]["expiresAt"] < clock.return_value)
            check(offline["accessory"]["expiresAt"] > clock.return_value)
            check(fake_auth.storefront.call_count == 1)

            # Back online after daily expiry pulls once and preserves local flip.
            signed.return_value = (fake_auth, "me-puuid", None)
            payload["BonusStore"]["BonusStoreRemainingDurationInSeconds"] = 10 * 86400 - 3900
            refreshed = snapshot()
            check(fake_auth.storefront.call_count == 2)
            check(refreshed["nightMarket"]["items"][0]["seen"] is True)

            # 429 backs off instead of hammering Riot.
            clock.return_value = wed + 9000.0
            fake_auth.storefront.return_value = {"status": 429, "errorCode": "RATE_LIMITED"}
            throttled = snapshot()
            check(throttled["note"] is not None and fake_auth.storefront.call_count == 3)
            clock.return_value = wed + 9010.0
            snapshot()
            check(fake_auth.storefront.call_count == 3, "backoff did not hold")

    print("storefront self-check OK (cache, resets, art prune, local flip, offline, backoff)")


if __name__ == "__main__":
    logging.disable()
    _self_check()
