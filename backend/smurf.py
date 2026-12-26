# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Whether an account looks like it is playing under its real rank."""

from __future__ import annotations

from typing import NotRequired, TypedDict, Unpack

from common.check import check
from vconstants import rank_from_tier

# Tier 20 is Diamond 3. Tiers run three to a rank from Iron 1 at 3, so Diamond
# is 18 to 20 and Immortal starts at 24.
#
# Signals carry weights because they are not the same size. A level 40 account
# whose peak is Immortal is most of an argument by itself, and one good
# headshot percentage is a hint. Two points is a flag.
_SMURF_PEAK_TIER = 20
_SMURF_LEVEL = 60
_SMURF_KD = 1.5
_SMURF_KD_STRONG = 2.2
_SMURF_KD_LEVEL = 80
_SMURF_KD_MATCHES = 5
_SMURF_WR = 62.0
_SMURF_WR_STRONG = 70.0
_SMURF_WR_GAMES = 15
_SMURF_WR_GAMES_STRONG = 20
_SMURF_WR_LEVEL = 100
_SMURF_HS = 35.0
_SMURF_GAP_TIERS = 3
_SMURF_GAP = 6
_SMURF_GAP_STRONG = 9
_SMURF_FLAG_SCORE = 2


class Evidence(TypedDict):
    """One line of evidence in the panel: a label, the number, and what it is out of."""

    label: str
    value: str
    note: str | None


def _row(label: str, value: str, note: str | None = None) -> Evidence:
    return {"label": label, "value": value, "note": note}


class Signs(TypedDict):
    """What is known of an account."""

    level: int | None
    peak_tier: int | None
    rank_tier: int | None
    kd: float | None
    win_rate: float | None
    games: int | None
    kd_matches: NotRequired[int | None]
    hs: NotRequired[float | None]
    peak_act: NotRequired[str | None]


# A signal's text, what it is worth, and its evidence rows.
Signal = tuple[str, int, list[Evidence]]


def _young(signs: Signs, under: int) -> int | None:
    """Return the account's level when it is known and under a limit."""
    level = signs["level"] or 0
    return level if 0 < level < under else None


def _peak_signal(signs: Signs) -> Signal | None:
    peak, now = signs["peak_tier"] or 0, signs["rank_tier"] or 0
    if not peak:
        return None
    gap = peak - now if now >= 3 else 0
    level = _young(signs, _SMURF_LEVEL)
    name = rank_from_tier(peak)["name"]
    peak_row = _row("Peak", name, signs.get("peak_act"))
    if level and peak >= _SMURF_PEAK_TIER:
        rows = [_row("Level", str(level), f"under {_SMURF_LEVEL}"), peak_row]
        return f"Level {level}, peak {name}", 2, rows
    if gap >= _SMURF_GAP:
        rows = [peak_row, _row("Below Peak", str(gap), "ranks")]
        weight = 2 if gap >= _SMURF_GAP_STRONG else 1
        return f"{gap} ranks below their peak of {name}", weight, rows
    if level and gap >= _SMURF_GAP_TIERS:
        rows = [peak_row, _row("Below Peak", str(gap), f"ranks at level {level}")]
        return f"{gap} ranks below peak", 1, rows
    return None


def _kd_signal(signs: Signs) -> Signal | None:
    kd, matches = signs["kd"], signs.get("kd_matches") or 0
    if kd is None or kd < _SMURF_KD or matches < _SMURF_KD_MATCHES:
        return None
    level = _young(signs, _SMURF_KD_LEVEL)
    weight = 2 if kd >= _SMURF_KD_STRONG else 1
    row = _row("K/D", f"{kd}", f"over {matches} games")
    if level:
        rows = [row, _row("Level", str(level), f"under {_SMURF_KD_LEVEL}")]
        return f"K/D {kd} at level {level}", weight, rows
    return (f"K/D {kd} over {matches} games", weight, [row]) if weight == 2 else None


def _wins_signal(signs: Signs) -> Signal | None:
    rate, games = signs["win_rate"], signs["games"] or 0
    if rate is None or rate < _SMURF_WR or games < _SMURF_WR_GAMES:
        return None
    said = f"Won {rate}% of {games} games"
    row = _row("Won", f"{round(rate)}%", f"of {games} games")
    if rate >= _SMURF_WR_STRONG and games >= _SMURF_WR_GAMES_STRONG:
        return said, 2, [row]
    level = _young(signs, _SMURF_WR_LEVEL)
    if level:
        return said, 1, [row, _row("Level", str(level), f"under {_SMURF_WR_LEVEL}")]
    return None


def _headshot_signal(signs: Signs) -> Signal | None:
    hs, matches = signs.get("hs"), signs.get("kd_matches") or 0
    if hs is None or hs < _SMURF_HS or matches < _SMURF_KD_MATCHES:
        return None
    row = _row("Headshots", f"{round(hs)}%", f"over {matches} games")
    return f"{round(hs)}% headshots", 1, [row]


def _signals(signs: Signs) -> list[Signal]:
    found = (_peak_signal(signs), _kd_signal(signs), _wins_signal(signs), _headshot_signal(signs))
    return [signal for signal in found if signal]


def smurf_evidence(**signs: Unpack[Signs]) -> list[Evidence]:
    """Return the signals as rows for the panel, each label once, in the order they fired."""
    seen: dict[str, Evidence] = {}
    for _, _, rows in _signals(signs):
        for row in rows:
            seen.setdefault(row["label"], row)
    return list(seen.values())


def compute_smurf(**signs: Unpack[Signs]) -> tuple[bool, list[str]]:
    """Return whether a player looks like a smurf, and the reasons why."""
    signals = _signals(signs)
    score = sum(weight for _, weight, _ in signals)
    return score >= _SMURF_FLAG_SCORE, [text for text, _, _ in signals]


def _self_check() -> None:
    hidden, why = compute_smurf(
        level=0, peak_tier=26, rank_tier=12, kd=2.5, win_rate=90.0, games=50
    )
    check(
        hidden
        and why
        == [
            "14 ranks below their peak of Immortal 3",
            "Won 90.0% of 50 games",
        ],
        why,
    )
    check(
        compute_smurf(level=0, peak_tier=12, rank_tier=12, kd=1.5, win_rate=64.0, games=30)
        == (
            False,
            [],
        )
    )
    fallen, why = compute_smurf(
        level=124, peak_tier=21, rank_tier=12, kd=None, win_rate=None, games=None
    )
    check(fallen and why == ["9 ranks below their peak of Ascendant 1"], why)
    drifted, why = compute_smurf(
        level=124, peak_tier=19, rank_tier=12, kd=None, win_rate=None, games=None
    )
    check(not drifted and why == ["7 ranks below their peak of Diamond 2"], why)
    check(
        compute_smurf(level=124, peak_tier=15, rank_tier=12, kd=None, win_rate=None, games=None)[1]
        == []
    )
    check(
        compute_smurf(level=124, peak_tier=26, rank_tier=0, kd=None, win_rate=None, games=None)[1]
        == []
    )
    dominant, why = compute_smurf(
        level=300, peak_tier=12, rank_tier=12, kd=2.4, win_rate=None, games=None, kd_matches=5
    )
    check(dominant and why == ["K/D 2.4 over 5 games"], why)
    check(
        compute_smurf(
            level=300, peak_tier=12, rank_tier=12, kd=1.9, win_rate=None, games=None, kd_matches=5
        )
        == (False, [])
    )
    hot, why = compute_smurf(
        level=41, peak_tier=12, rank_tier=12, kd=1.9, win_rate=None, games=None, kd_matches=3
    )
    check((hot, why) == (False, []), why)
    hot, why = compute_smurf(
        level=41, peak_tier=12, rank_tier=12, kd=1.9, win_rate=None, games=None, kd_matches=5
    )
    check(not hot and why == ["K/D 1.9 at level 41"], why)
    warm, why = compute_smurf(
        level=41, peak_tier=12, rank_tier=12, kd=1.4, win_rate=None, games=None, kd_matches=5
    )
    check((warm, why) == (False, []), why)
    check(
        compute_smurf(
            level=41, peak_tier=12, rank_tier=12, kd=None, win_rate=None, games=None, hs=40.0
        )[1]
        == []
    )
    aim, why = compute_smurf(
        level=90,
        peak_tier=12,
        rank_tier=12,
        kd=None,
        win_rate=None,
        games=None,
        kd_matches=5,
        hs=40.0,
    )
    check(not aim and why == ["40% headshots"], why)
    gap, why = compute_smurf(
        level=41, peak_tier=17, rank_tier=12, kd=None, win_rate=None, games=None
    )
    check(not gap and why == ["5 ranks below peak"], why)
    flagged, why = compute_smurf(
        level=41, peak_tier=24, rank_tier=12, kd=None, win_rate=None, games=None
    )
    check(flagged and why == ["Level 41, peak Immortal 1"], why)
    # Above 60 the level stops arguing for itself. One ordinary number is not
    # enough, two are, and an extreme one is on its own.
    one, why = compute_smurf(
        level=75, peak_tier=12, rank_tier=12, kd=1.5, win_rate=None, games=None, kd_matches=5
    )
    check(not one and why == ["K/D 1.5 at level 75"], why)
    two, why = compute_smurf(
        level=75, peak_tier=12, rank_tier=12, kd=1.5, win_rate=64.0, games=30, kd_matches=5
    )
    check(two and len(why) == 2, why)
    alone, why = compute_smurf(
        level=75, peak_tier=12, rank_tier=12, kd=None, win_rate=88.0, games=40
    )
    check(alone and why == ["Won 88.0% of 40 games"], why)
    check(
        compute_smurf(level=75, peak_tier=12, rank_tier=12, kd=None, win_rate=80.0, games=9)[1]
        == []
    )
    rows = smurf_evidence(
        level=28,
        peak_tier=24,
        rank_tier=17,
        kd=1.6,
        win_rate=None,
        games=None,
        kd_matches=18,
        hs=36.0,
        peak_act="V25 Act 3",
    )
    check(
        [(r["label"], r["value"], r["note"]) for r in rows]
        == [
            ("Level", "28", "under 60"),
            ("Peak", "Immortal 1", "V25 Act 3"),
            ("K/D", "1.6", "over 18 games"),
            ("Headshots", "36%", "over 18 games"),
        ],
        rows,
    )
    check(
        smurf_evidence(level=300, peak_tier=12, rank_tier=12, kd=None, win_rate=None, games=None)
        == []
    )
    rows = smurf_evidence(
        level=41, peak_tier=12, rank_tier=12, kd=1.9, win_rate=None, games=None, kd_matches=5
    )
    check(
        [(r["label"], r["value"], r["note"]) for r in rows]
        == [("K/D", "1.9", "over 5 games"), ("Level", "41", "under 80")],
        rows,
    )

    print("smurf self-check OK (peak gaps, dominant runs, aim, thin samples, evidence rows)")


if __name__ == "__main__":
    _self_check()
