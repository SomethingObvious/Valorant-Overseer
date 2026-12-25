# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""A player's rank, peak, and previous act, from Riot's rank service."""

from __future__ import annotations

import time
from typing import Any

from common import console_logger
from common.check import check
from lookups import MANY, cache_put, due
from match_details import DETAILS
from match_lists import LISTED, holds
from match_tally import player_in
from riot_budget import BUDGET
from your_client import SEEN, SETTLE_SECS, settling

# Acts from before Ascendant existed. Their tiers above Diamond 3 are three
# lower than today's, so a peak from one of them moves up by three.
BEFORE_ASCENDANT = {
    "0df5adb9-4dcb-6899-1306-3e9860661dd3",
    "3f61c772-4560-cd3f-5d3f-a7ab5abda6b3",
    "0530b9c4-4980-f2ee-df5d-09864cd00542",
    "46ea6166-4573-1128-9cea-60a15640059b",
    "fcf2c8f4-4324-e50b-2e23-718e4a3ab046",
    "97b6e739-44cc-ffa7-49ad-398ba502ceb0",
    "ab57ef51-4e59-da91-cc8d-51a5a2b9b8ff",
    "52e9749a-429b-7060-99fe-4595426a0cf7",
    "71c81c67-4fae-ceb1-844c-aab2bb8710fa",
    "2a27e5d2-4d30-c9e2-b15a-93b8909a442c",
    "4cb622e1-4244-6da3-7276-8daaf1c01be2",
    "a16955a5-4ad0-f761-5e9e-389df1c892fb",
    "97b39124-46ce-8b55-8fd1-7cbf7ffe173f",
    "573f53ac-41a5-3a7d-d9ce-d6a6298e5704",
    "d929bc38-4ab6-7da4-94f0-ee84f8ac141e",
    "3e47230a-463c-a301-eb7d-67bb60357d4f",
    "808202d6-4f2b-a8ff-1feb-b3a0590ad79f",
}

# Each rank with the act and the newest ranked match it was read under, None
# for a match that wasn't known.
RANKS: dict[str, tuple[dict[str, Any], tuple[str, str | None]]] = {}
# The newest ranked match Riot listed before its rating, and when that was
# first seen, by puuid.
_UNRATED: dict[str, tuple[str, float]] = {}
# When a dodge should have been taken off a rating, by the puuid of whoever
# dodged, until that rating is read.
_CHARGED: dict[str, float] = {}
_DODGE_SECS = 20.0

_log = console_logger("reveal")


def dodged(puuid: str) -> None:
    """Have a player's rating read again once Riot has charged them for a dodge."""
    # Riot takes a moment to charge a dodge, and another account can have
    # signed in since.
    _CHARGED[puuid] = time.time() + _DODGE_SECS


def rank_from_mmr(mmr: dict[str, Any], season: str, prev_season: str | None) -> dict[str, Any]:
    """Return what Riot's answer says of a player's rank in `season`."""
    acts = ((mmr.get("QueueSkills") or {}).get("competitive") or {}).get(
        "SeasonalInfoBySeasonID"
    ) or {}
    now = acts.get(season) or {}
    tier = now.get("CompetitiveTier", 0) or 0
    rr = now.get("RankedRating", 0) or 0
    latest = mmr.get("LatestCompetitiveUpdate") or {}
    if not tier and latest.get("SeasonID") == season:
        tier = int(latest.get("TierAfterUpdate") or 0)
        rr = int(latest.get("RankedRatingAfterUpdate") or 0)
    peak, peak_season = int(tier), season
    for act, info in acts.items():
        moved = 3 if act in BEFORE_ASCENDANT else 0
        for won_at in info.get("WinsByTier") or {}:
            reached = int(won_at) + (moved if int(won_at) > 20 else 0)
            if reached > peak:
                peak, peak_season = reached, act
    wins = next(
        (
            w
            for w in (now.get("NumberOfWinsWithPlacements"), now.get("NumberOfWins"))
            if w is not None
        ),
        None,
    )
    games = now.get("NumberOfGames", 0) or 0
    if tier and not games:
        _log(f"a rank with no games, as {sorted(now)}")
    return {
        "tier": tier,
        "rr": rr,
        "lb": now.get("LeaderboardRank", 0) or 0,
        "peak": peak,
        "wr": round(int(wins) / games * 100) if games and wins is not None else None,
        "games": games,
        "prev": ((acts.get(prev_season) or {}).get("CompetitiveTier", 0) or 0)
        if prev_season
        else None,
        "peak_season": peak_season,
        "ok": True,
    }


def _tier_from_games(puuid: str, season: str | None) -> int | None:
    # Their tier in their newest ranked game this act, from details already
    # in hand. It stands in while Riot's rank service won't answer.
    hit = LISTED.get(puuid)
    if not season or not hit or hit[1] != "competitive":
        return None
    for mid in hit[0][:5]:
        md = DETAILS.get(mid) or {}
        if (md.get("matchInfo") or {}).get("seasonId") != season:
            continue
        return int((player_in(md, puuid) or {}).get("competitiveTier") or 0) or None
    return None


def _unanswered(puuid: str, season: str | None, kept: dict[str, Any] | None) -> dict[str, Any]:
    # None until Riot says, so a failed lookup never reads as
    # Unranked or 0. Not ok either way, so it is asked for again.
    if kept:
        return {**kept, "ok": False}
    return {
        "tier": _tier_from_games(puuid, season),
        "rr": None,
        "lb": 0,
        "peak": None,
        "wr": None,
        "games": None,
        "prev": None,
        "peak_season": None,
        "ok": False,
    }


def _unrated(puuid: str, latest: str | None, listed: tuple[list[str], str, float] | None) -> bool:
    # Whether Riot has yet to rate the newest match on their list, which it
    # may never do. A dodge's update has an ID that no list has.
    if not listed or listed[1] != "competitive" or latest not in listed[0][1:]:
        return False
    unrated, since = _UNRATED.get(puuid, ("", 0.0))
    if unrated != listed[0][0]:
        since = time.monotonic()
        cache_put(_UNRATED, MANY, puuid, (listed[0][0], since))
    return time.monotonic() - since < SETTLE_SECS


def rank_info(
    auth: Any, puuid: str, season: str | None, prev_season: str | None = None
) -> dict[str, Any]:
    """Return a player's rank, rating, peak, and previous act, with the act labels."""
    cached = RANKS.get(puuid)
    # A rank from another act isn't their rank now, whatever else fails.
    kept = cached[0] if cached and season in (None, cached[1][0]) else None
    # Only a list already in hand, since the board waits on this and a
    # match list can wait a minute for Riot's limit. Rank lookups don't.
    listed = LISTED.get(puuid)
    newest = None
    just_ended = settling(puuid)
    if just_ended:
        newest = SEEN["last"]
    elif listed and holds(puuid, listed):
        newest = listed[0][0] if listed[1] == "competitive" else "nocomp"
    # A dodge changes your rating and neither the act nor the match.
    charged = puuid in _CHARGED and due(_CHARGED[puuid])
    if cached and newest is not None and cached[1] == (season, newest) and not charged:
        return cached[0]
    # Without the act there is no rank to read, and one read as tier 0
    # would be kept as Unranked until their next ranked game.
    if not season or BUDGET.held_secs("/mmr/") > 0:
        return _unanswered(puuid, season, kept)
    try:
        mmr = auth.pd_get(f"/mmr/v1/players/{puuid}")
        if not isinstance(mmr, dict) or "QueueSkills" not in mmr:
            return _unanswered(puuid, season, kept)
        rank = rank_from_mmr(mmr, season, prev_season)
    except Exception as e:
        _log(f"rank lookup failed for {puuid[:8]}: {type(e).__name__}: {e}")
        return _unanswered(puuid, season, kept)
    latest = (mmr.get("LatestCompetitiveUpdate") or {}).get("MatchID")
    if (just_ended and latest != newest) or _unrated(puuid, latest, listed):
        # Riot hasn't posted the last match's rating, so it's asked again.
        return {**rank, "ok": False}
    if charged:
        _CHARGED.pop(puuid, None)
    cache_put(RANKS, MANY, puuid, (rank, (season, newest)))
    return rank


def _check_read() -> None:
    old_act = next(iter(BEFORE_ASCENDANT))
    now = {
        "CompetitiveTier": 15,
        "RankedRating": 40,
        "NumberOfWins": 6,
        "NumberOfGames": 10,
        "WinsByTier": {"15": 6},
    }
    acts = {"now": now, "last": {"CompetitiveTier": 12}, old_act: {"WinsByTier": {"21": 1}}}
    mmr = {"QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": acts}}}
    rank = rank_from_mmr(mmr, "now", "last")
    want = {"tier": 15, "rr": 40, "peak": 24, "peak_season": old_act, "wr": 60, "prev": 12}
    check({k: rank[k] for k in want} == want, rank)
    latest = {"SeasonID": "new", "TierAfterUpdate": 9, "RankedRatingAfterUpdate": 77}
    rank = rank_from_mmr({"QueueSkills": {}, "LatestCompetitiveUpdate": latest}, "new", None)
    check((rank["tier"], rank["rr"], rank["wr"]) == (9, 77, None), rank)
    check(rank["prev"] is None, "an act nobody knows read as Unranked")


def _bare() -> Any:
    from unittest import mock

    RANKS.clear()
    return mock.Mock(puuid="me")


def _check_stand_ins() -> None:
    auth = _bare()
    auth.pd_get.return_value = {
        "QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": {}}},
        "LatestCompetitiveUpdate": {
            "SeasonID": "s1",
            "TierAfterUpdate": 15,
            "RankedRatingAfterUpdate": 40,
        },
    }
    got = rank_info(auth, "r1", "s1", None)
    check((got["ok"], got["tier"], got["rr"]) == (True, 15, 40), got)
    RANKS.clear()
    auth.pd_get.return_value = {"errorCode": "RATE_LIMITED", "status": 429}
    LISTED["r2"] = (["rg"], "competitive", time.time())
    DETAILS.put(
        "rg",
        {"matchInfo": {"seasonId": "s1"}, "players": [{"subject": "r2", "competitiveTier": 18}]},
    )
    got = rank_info(auth, "r2", "s1", None)
    check((got["ok"], got["tier"]) == (False, 18), got)
    check(rank_info(auth, "r2", "s0", None)["tier"] is None, "a game from another act stood in")
    check(got["rr"] is None and got["peak"] is None, "a failed lookup read as 0 RR")
    LISTED.pop("r2")
    DETAILS.clear()


def _check_kept() -> None:
    import requests

    auth = _bare()

    def answer(season: str, tier: int) -> dict[str, Any]:
        acts = {season: {"CompetitiveTier": tier, "RankedRating": 5}}
        return {"QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": acts}}}

    def tier(season: str = "s1") -> Any:
        return rank_info(auth, "p", season, None)["tier"]

    LISTED["p"] = (["g1"], "competitive", time.time())
    auth.pd_get.return_value = answer("s1", 12)
    check(tier() == 12)
    check(tier() == 12 and auth.pd_get.call_count == 1, "asked twice")
    LISTED["p"] = (["g2", "g1"], "competitive", time.time())
    auth.pd_get.side_effect = requests.Timeout("slow")
    held = rank_info(auth, "p", "s1", None)
    check((held["tier"], held["ok"]) == (12, False), "a dropped request lost the rank")
    check(tier("s2") is None, "last act's rank read as this one's")
    auth.pd_get.side_effect = None
    auth.pd_get.return_value = answer("s1", 13)
    check(tier() == 13, "a rank from before the last match was kept")
    # Read without a list, so it can't say which match it came after.
    LISTED.pop("p")
    tier()
    LISTED["p"] = (["g3"], "competitive", time.time())
    auth.pd_get.return_value = answer("s1", 14)
    check(tier() == 14, "a rank read mid-match counted as newer")
    LISTED.pop("p")


def _check_settled() -> None:
    # Your rating isn't settled until Riot has posted the last match's, and a
    # dodge is read once Riot has charged it.
    from unittest import mock

    auth = _bare()

    def mmr(match: str, rr: int) -> dict[str, Any]:
        now = {"CompetitiveTier": 12, "RankedRating": rr, "NumberOfGames": 1}
        acts = {"competitive": {"SeasonalInfoBySeasonID": {"s1": now}}}
        return {"QueueSkills": acts, "LatestCompetitiveUpdate": {"MatchID": match}}

    def rank(puuid: str = "me") -> dict[str, Any]:
        return rank_info(auth, puuid, "s1", None)

    LISTED["me"] = (["g2", "g1"], "competitive", time.time())
    SEEN.update(left=time.time() - 30, last="g2", queue="competitive", who=["me"])
    auth.pd_get.return_value = mmr("g1", 40)
    early = rank()
    check((early["rr"], early["ok"]) == (40, False), "an old rating was taken for the new one")
    check(rank("stranger")["ok"], "somebody who wasn't in the match was waited on")
    auth.pd_get.return_value = mmr("g2", 62)
    late = rank()
    check((late["rr"], late["ok"]) == (62, True) and rank() == late, late)
    SEEN.update(left=0.0, last="", queue="", who=())
    auth.pd_get.return_value = mmr("dodge", 56)
    dodged("me")
    check(rank()["rr"] == 62, "Riot takes a moment to charge a dodge")
    check(set(_CHARGED) == {"me"}, _CHARGED)
    _CHARGED["me"] = time.time() - 1
    rank("other")
    check(rank()["rr"] == 56, "a dodge's penalty never showed")
    calls = auth.pd_get.call_count
    check(rank()["rr"] == 56 and auth.pd_get.call_count == calls)
    # A rating posted late is waited for, though not for good.
    LISTED["me"] = (["g3", "g2"], "competitive", time.time())
    auth.pd_get.return_value = mmr("g2", 62)
    begun = time.monotonic()
    for after in (*range(20), SETTLE_SECS - 1, SETTLE_SECS + 1):
        with mock.patch.object(time, "monotonic", return_value=begun + after):
            settled = rank()["ok"]
        check(settled == (after > SETTLE_SECS), (after, "a busy lobby gave up on the rating"))


if __name__ == "__main__":
    # Read already, since the real file is the app's.
    BUDGET.loaded = True
    _check_read()
    _check_stand_ins()
    _check_kept()
    _check_settled()
    print("ranks self-check OK (read, stood in for, kept, and settled after a match)")
