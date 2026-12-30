# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The measured peer baseline, and where a player's average sits in it."""

from __future__ import annotations

import json
import math
from bisect import bisect_right
from functools import cache
from itertools import pairwise
from pathlib import Path
from statistics import NormalDist
from typing import Any

from common.check import check

NORMS_PATH = Path(__file__).resolve().parent / "norms.json"
READY20_MATCHES = 15
# The percentiles whose figures the ladder prints at its ends. The 0th and
# 100th are single outliers, so the ends say what the 1st and 99th average.
LADDER_ENDS = (0.01, 0.99)
_NORMS: dict[str, Any] = {}


def norms() -> dict[str, Any]:
    """Return the shipped norms, read once."""
    if not _NORMS:
        _NORMS.update(json.loads(NORMS_PATH.read_text(encoding="utf-8")))
    return _NORMS


def band(tier: float | None) -> str | None:
    """Return the rank band a tier falls in."""
    if tier is None or not tier > 0:
        return None
    whole = math.floor(tier + 0.5)
    for lo, hi, name in norms()["bands"]:
        if lo <= whole <= hi:
            return str(name)
    return None


def shield_name(armor: str) -> str:
    """Return a shield's name from its armor ID."""
    return str(norms()["shields"].get(armor, "unknown" if armor else "none"))


def weapon_option(weapon: str | None) -> str:
    """Return the norms' name for a weapon, given None for one with no name yet."""
    if weapon is None:
        return "unknown"
    if not weapon:
        return "none"
    return weapon.lower() if weapon in norms()["weapons"] else "other"


def cell(table: dict[str, Any], agent: str | None, band_name: str | None) -> dict[str, Any]:
    """Return the peers of an agent and band, or of the band on every agent."""
    if agent and f"{agent}|{band_name}" in table:
        return dict(table[f"{agent}|{band_name}"])
    if band_name and f"*|{band_name}" in table:
        return dict(table[f"*|{band_name}"])
    return {}


def flag_bar(matches: int) -> float:
    """Return the mean z that is far enough from peers, lower with more matches."""
    rule = norms()["flag"]
    return max(float(rule["z"]), float(rule["se"]) / math.sqrt(matches))


def flagged(z: float, matches: int) -> bool:
    """Whether a mean z is far enough from peers for the matches behind it."""
    return abs(z) >= flag_bar(matches)


def is_ready(read: str, band_name: str | None, matches: int) -> bool:
    """Whether a read lasts from match to match in this band."""
    if not band_name:
        return False
    n = norms()
    if band_name in n["ready"].get(read, []):
        return True
    return matches >= READY20_MATCHES and band_name in n.get("ready20", {}).get(read, [])


def curve_for(read: str, band_name: str | None) -> dict[str, Any] | None:
    """Return the real distribution of peers' averages for a read, in the band or ladder-wide."""
    curves = norms().get("curves") or {}
    found = curves.get(f"{read}|{band_name}") or curves.get(f"{read}|*")
    return dict(found) if found else None


def _norm_cdf(x: float) -> float:
    return 0.5 * (1 + math.erf(x / math.sqrt(2)))


def percentile(
    z: float,
    read: str,
    band_name: str | None,
    matches: int,
    *,
    bounds: tuple[float, float | None] | None = None,
) -> float:
    """Place a player among peers, as the share of peers whose mean sits below their mean z."""
    found = curve_for(read, band_name)
    if found:
        q = [float(v) for v in found["quantiles"]]
        if z <= q[0]:
            return 0.0
        if z >= q[-1]:
            return 1.0
        i = bisect_right(q, z)
        lo, hi = q[i - 1], q[i]
        frac = (z - lo) / (hi - lo) if hi > lo else 0.0
        return (i - 1 + frac) / (len(q) - 1)
    sp = spread(read, band_name, matches)
    raw = _norm_cdf(z / sp)
    if bounds is not None:
        # Non-negative reads without an empirical curve (like rare gun carry
        # shares) cannot fall below zero; truncate the normal to physical bounds.
        z_lo, z_hi = bounds
        c_lo = _norm_cdf(z_lo / sp)
        c_hi = _norm_cdf(z_hi / sp) if z_hi is not None else 1.0
        if c_hi > c_lo + 1e-9:
            return min(max((raw - c_lo) / (c_hi - c_lo), 0.0), 1.0)
    return raw


def stored_pct(
    z: float,
    read: str,
    band_name: str | None,
    matches: int,
    *,
    bounds: tuple[float, float | None] | None = None,
) -> float:
    """Return the percentile that is shown, short of both ends."""
    # Nobody is measured past every peer there is, only past the ones sampled.
    lo, hi = LADDER_ENDS
    return round(min(max(percentile(z, read, band_name, matches, bounds=bounds), lo), hi), 3)


def weighed(scores: list[tuple[float, float]]) -> float:
    """Average the games' scores, each counted by the rounds, deaths, or kills behind it."""
    return sum(z * behind for z, behind in scores) / sum(behind for _, behind in scores)


def position(
    z: float,
    read: str,
    band_name: str | None,
    matches: int,
    *,
    bounds: tuple[float, float | None] | None = None,
) -> float:
    """Place a player's mean z on the curve's scale."""
    found = curve_for(read, band_name)
    if found:
        return min(max(z, float(found["lo"])), float(found["hi"]))
    if bounds is not None:
        pct = min(max(percentile(z, read, band_name, matches, bounds=bounds), 1e-4), 1 - 1e-4)
        return NormalDist().inv_cdf(pct)
    return z / spread(read, band_name, matches)


def z_at(
    pct: float,
    read: str,
    band_name: str | None,
    matches: int,
    *,
    bounds: tuple[float, float | None] | None = None,
) -> float:
    """Return the mean z of the peer at this percentile, the inverse of `percentile`."""
    found = curve_for(read, band_name)
    if found:
        q = [float(v) for v in found["quantiles"]]
        x = min(max(pct, 0.0), 1.0) * (len(q) - 1)
        i = min(int(x), len(q) - 2)
        return q[i] + (x - i) * (q[i + 1] - q[i])
    sp = spread(read, band_name, matches)
    clamped = min(max(pct, 1e-6), 1 - 1e-6)
    if bounds is not None:
        z_lo, z_hi = bounds
        c_lo = _norm_cdf(z_lo / sp)
        c_hi = _norm_cdf(z_hi / sp) if z_hi is not None else 1.0
        if c_hi > c_lo + 1e-9:
            target = min(max(c_lo + clamped * (c_hi - c_lo), 1e-6), 1 - 1e-6)
            return NormalDist().inv_cdf(target) * sp
    return NormalDist().inv_cdf(clamped) * sp


def spread(read: str, band_name: str | None, matches: int) -> float:
    """Return how far players' true means spread, with the noise of this many matches."""
    r = float((norms().get("persistence") or {}).get(read, {}).get(band_name or "", 0.6))
    r = min(max(r, 0.2), 0.95)
    return math.sqrt(r + (1 - r) / max(1, matches))


@cache
def curve_shape(read: str, band_name: str | None) -> dict[str, Any]:
    """Return the curve that a read is drawn on, empty for a normal one."""
    found = curve_for(read, band_name)
    if not found:
        return {"curve": [], "lo": -2.6, "hi": 2.6}
    return {"curve": _smooth(found["density"]), "lo": float(found["lo"]), "hi": float(found["hi"])}


def _blur(bins: list[float], width: float, points: int) -> list[float]:
    last = len(bins) - 1
    out = []
    for j in range(points):
        x = j * last / (points - 1)
        out.append(sum(b * math.exp(-(((x - i) / width) ** 2) / 2) for i, b in enumerate(bins)))
    return out


def _one_hump(curve: list[float]) -> bool:
    top = curve.index(max(curve))
    return all(a <= b for a, b in pairwise(curve[: top + 1])) and all(
        a >= b for a, b in pairwise(curve[top:])
    )


def _smooth(density: list[float], points: int = 49) -> list[float]:
    bins = [max(0.0, float(v)) for v in density]
    if len(bins) < 2 or max(bins) <= 0:
        return bins
    width = 2.0
    curve = _blur(bins, width, points)
    while not _one_hump(curve) and width < 6:
        width += 0.5
        curve = _blur(bins, width, points)
    peak = max(curve)
    return [round(v / peak, 4) for v in curve]


def _self_check() -> None:
    check(NORMS_PATH.stat().st_size <= 2 * 1024 * 1024, "peer baseline exceeds 2 MiB")
    n = norms()
    pending: list[Any] = [n]
    private_fields = {"puuid", "subject", "gameName", "tagLine", "matchId", "roundResults"}
    while pending:
        value = pending.pop()
        if isinstance(value, dict):
            check(not private_fields.intersection(value), "raw player or match data in baseline")
            pending.extend(value.values())
        elif isinstance(value, list):
            pending.extend(value)
    check(n["bands"][0][2] == "iron-bronze", n["bands"])
    check(band(13) == "silver-gold" and band(27) == "asc+" and band(None) is None, "band")
    check(band(8.5) == "silver-gold" and band(14.5) == "plat-dia", "band between tiers rounds up")
    check(
        weapon_option("Vandal") == "vandal"
        and weapon_option("") == "none"
        and weapon_option("Warden") == "warden"
        and weapon_option("Golden Gun") == "other"
        and weapon_option(None) == "unknown",
        "option",
    )
    check(flagged(0.6, 100) and not flagged(0.4, 100) and not flagged(0.6, 9), "flag rule")
    check(
        all(_one_hump(_smooth(c["density"])) for c in (norms().get("curves") or {}).values()),
        "every bundled curve draws as one hump",
    )
    check(percentile(0.0, "open_all", "silver-gold", 10) > 0.4, "the median sits near the middle")
    check(percentile(9.0, "open_all", "silver-gold", 10) == 1.0, "beyond every peer")
    check(stored_pct(9.0, "open_all", "silver-gold", 10) == 0.99, "never said of every peer")
    check(abs(percentile(0.0, "no_such_read", "silver-gold", 10) - 0.5) < 1e-9, "normal median")
    check(percentile(1.0, "no_such_read", "silver-gold", 10) > 0.85, "a sd above is well up")
    for read in ("open_all", "no_such_read"):
        back = percentile(z_at(0.3, read, "silver-gold", 10), read, "silver-gold", 10)
        check(abs(back - 0.3) < 0.01, f"z_at inverts percentile for {read}: {back}")
    # A rare carry read truncated at 0 places 0.2% near the bottom, not 35th.
    bulldog_bounds = (-0.0172 / 0.0467, (1.0 - 0.0172) / 0.0467)
    z_low = (0.0023 - 0.0172) / 0.0467
    p_low = percentile(z_low, "carry_bulldog", "plat-dia", 20, bounds=bulldog_bounds)
    check(0.01 < p_low < 0.08, f"0.2% bulldog should sit near bottom, got {p_low}")
    pos_low = position(z_low, "carry_bulldog", "plat-dia", 20, bounds=bulldog_bounds)
    check(pos_low < -1.4, f"bounded bell position should sit left too, got {pos_low}")
    inv = z_at(p_low, "carry_bulldog", "plat-dia", 20, bounds=bulldog_bounds)
    check(abs(inv - z_low) < 0.01, f"bounded z_at failed inverse: {inv} vs {z_low}")
    check(weighed([(1.0, 20.0), (8.0, 1.0)]) == 28 / 21, "a one-round game counts once")
    print("peers self-check OK (baseline, bands, curves, percentiles)")


if __name__ == "__main__":
    _self_check()
