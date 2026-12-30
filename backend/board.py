# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What a board and each row on it look like, from everything gathered."""

from __future__ import annotations

import math
import statistics
from typing import Any

from agents import resolve_agent
from common.check import check
from match_tally import mode_label
from read_depth import DEPTH
from smurf import compute_smurf, smurf_evidence
from vconstants import STATES, rank_from_tier

# Riot never labels the side. It hands over the team colour, and the
# convention behind that is fixed, with Red starting on attack and Blue on
# defence.
SIDE_BY_TEAM = {"Red": "Attack", "Blue": "Defense"}

ONE_ROUND_MODES = {"deathmatch", "ggteam", "hurm", "snowball"}
MODES_WITHOUT_SIDES = {*ONE_ROUND_MODES, "skirmish2v2", "abilitydraftarena"}

HALF_LENGTH = {"competitive": 12, "unrated": 12, "premier": 12, "custom": 12}

# Ten competitive games (~150 deaths) earn a full seat in the team K/D, and a
# side needs ~4 games a seat (60 deaths) before its pooled K/D stands without a
# neutral 1.00 prior. Pooling capped kills and deaths stops 1-4 game outliers
# from skewing the side, and matches the plain mean once everyone has enough
# games.
_KD_FULL_DEATHS = 150.0
_KD_FLOOR_PER_SEAT = 60.0
_KD_FIGHTS_PER_GAME = 30.0
_RAW_KD = {"on": False}


def set_raw_kd(*, raw: bool) -> bool:
    """Switch whether team win probability uses the raw or death-weighted team K/D."""
    changed = _RAW_KD["on"] != raw
    _RAW_KD["on"] = raw
    return changed


def rank_figures(rank: dict[str, Any]) -> dict[str, Any]:
    """Return a rank as assemble_player takes it."""
    return {
        "rank_tier": rank["tier"],
        "rr": rank["rr"],
        "leaderboard": rank["lb"],
        "peak_tier": rank["peak"],
        "win_rate": rank["wr"],
        "games": rank["games"],
    }


def _history_end(intel: dict[str, Any], stopped: str | None) -> dict[str, Any]:
    depth, days = DEPTH["games"], DEPTH["days"]
    if intel.get("days", days) != days:
        # From before the setting changed, and on show until the new read.
        return {"historyDone": False, "historyNote": None}
    got = len(intel.get("form") or [])
    habits = intel.get("habits") or {}
    asked = int(habits.get("asked") or 0)
    within = f"in the last {days} days" if days else "in their history"
    if got >= depth:
        return {"historyDone": True, "historyNote": f"Found all {depth} games {within}."}
    if got <= 0:
        return {"historyDone": False, "historyNote": None}
    if asked >= depth:
        # Reading stops at the first queue with a recent game in it.
        queue = intel.get("queue")
        note = f"Found only {got} of {depth} {f'{queue} ' if queue else ''}games {within}."
        if missing := int(habits.get("missing") or 0):
            note += f" Riot didn't send {missing} of them."
            return {"historyDone": False, "historyNote": note}
        if queue:
            note += " Other modes weren't counted."
        return {"historyDone": True, "historyNote": note}
    if stopped:
        why = (
            "Riot kept turning the lookups away, since it allows only so many a minute."
            if stopped in ("throttled", "partial")
            else "Riot's servers stopped answering, so VALORANT may be down."
        )
        return {"historyDone": False, "historyNote": f"Stopped at {got} of {depth} games. {why}"}
    return {"historyDone": False, "historyNote": None}


def assemble_player(
    *,
    puuid: str,
    name: str,
    name_hidden: Any,
    team: Any,
    is_self: bool,
    agent_id: Any,
    rank_tier: Any,
    rr: Any,
    leaderboard: Any,
    peak_tier: Any,
    prev_tier: Any,
    win_rate: Any,
    games: Any,
    kd: Any,
    hs: Any,
    level: Any,
    level_hidden: Any,
    party: Any,
    skin: Any = None,
    peak_act: Any = None,
    rr_earned: Any = None,
    rr_actual: Any = None,
    player_card: Any = None,
    title: Any = None,
    weapons: Any = None,
    selection: Any = None,
    intel: Any = None,
    stopped: str | None = None,
    no_games: bool = False,
) -> dict[str, Any]:
    """Return one player's row for the board, from everything gathered about them."""
    agent = resolve_agent(agent_id or "") or {}

    def ranked(tier: Any) -> dict[str, Any]:
        # Riot not answering is no reason to call them Unranked.
        return {"tier": None, "name": None} if tier is None else rank_from_tier(tier)

    rank, peak, prev = ranked(rank_tier), ranked(peak_tier), ranked(prev_tier)
    intel = intel or {}
    signs: dict[str, Any] = {
        "level": level,
        "peak_tier": peak_tier,
        "rank_tier": rank_tier,
        "kd": kd,
        "win_rate": win_rate,
        "games": games,
        "kd_matches": len(intel.get("form") or []),
        "hs": hs,
    }
    smurf, smurf_reasons = compute_smurf(**signs)
    return {
        "puuid": puuid,
        "name": name,
        "nameHidden": bool(name_hidden),
        "team": team,
        "isSelf": bool(is_self),
        "title": title,
        "playerCard": player_card,
        "agent": agent.get("name") or (agent_id and "Unknown") or None,
        "agentColor": agent.get("color", "#8B978F"),
        "role": agent.get("role"),
        "selection": selection,
        "rankTier": rank["tier"],
        "rank": rank["name"],
        "rr": rr,
        "rrEarned": rr_earned,
        "rrActual": rr_actual,
        "leaderboard": leaderboard or 0,
        "peakRankTier": peak["tier"],
        "peakRank": peak["name"],
        "peakAct": peak_act,
        "previousRank": prev["name"],
        "previousRankTier": prev["tier"],
        "winRate": win_rate,
        "games": games,
        "kd": kd,
        "hsPct": hs,
        "skin": skin,
        "weapons": weapons or [],
        "level": level,
        "levelHidden": bool(level_hidden),
        "party": party,
        "smurf": smurf,
        "smurfReasons": smurf_reasons,
        "smurfEvidence": smurf_evidence(**signs, peak_act=peak_act) if smurf_reasons else [],
        # Named here, since valorant-api can list an agent after it was counted.
        "topAgents": [
            {"agent": top["name"], "games": t["games"], "role": top.get("role")}
            for t in intel.get("topAgents") or []
            if (top := resolve_agent(t["agentId"]))
        ],
        "form": intel.get("form") or [],
        "kdTotals": intel.get("kdTotals"),
        "readQueue": intel.get("queue"),
        "streak": intel.get("streak"),
        "mapWins": intel.get("mapWins") or {},
        "habits": intel.get("habits"),
        "reads": intel.get("reads") or [],
        "readsReady": no_games
        or int((intel.get("habits") or {}).get("asked") or 0) >= DEPTH["games"],
        **_history_end(intel, stopped),
    }


def _player_fights(player: dict[str, Any]) -> tuple[float, float] | None:
    if player.get("kd") is None:
        return None
    totals = player.get("kdTotals")
    if (
        isinstance(totals, (list, tuple))
        and len(totals) == 2
        and all(
            isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)
            for v in totals
        )
    ):
        kills, deaths = max(0.0, float(totals[0])), max(0.0, float(totals[1]))
        if kills == 0.0 and deaths == 0.0:
            return None
    else:
        raw_kd = player["kd"]
        if (
            not isinstance(raw_kd, (int, float))
            or isinstance(raw_kd, bool)
            or not math.isfinite(raw_kd)
        ):
            return None
        kd = max(0.0, float(raw_kd))
        form = player.get("form")
        if isinstance(form, list) and form:
            fights = len(form) * _KD_FIGHTS_PER_GAME
            deaths = fights / (1.0 + kd)
            kills = fights - deaths
        else:
            deaths = _KD_FULL_DEATHS
            kills = kd * deaths
    if deaths > _KD_FULL_DEATHS:
        scale = _KD_FULL_DEATHS / deaths
        return kills * scale, _KD_FULL_DEATHS
    return kills, deaths


def _team_kd(team: list[Any]) -> float | None:
    fights = [pair for p in team if (pair := _player_fights(p)) is not None]
    if not fights:
        return None
    kills = sum(k for k, _ in fights)
    deaths = sum(d for _, d in fights)
    pad = max(0.0, _KD_FLOOR_PER_SEAT * len(team) - deaths)
    return round((kills + pad) / (deaths + pad), 2)


def _raw_team_kd(team: list[Any]) -> float | None:
    kds = [
        float(p["kd"])
        for p in team
        if isinstance(p.get("kd"), (int, float))
        and not isinstance(p.get("kd"), bool)
        and math.isfinite(p["kd"])
    ]
    return round(statistics.fmean(kds), 2) if kds else None


def _team_stats(team: list[Any]) -> dict[str, Any]:
    known = [p["rankTier"] for p in team if p.get("rankTier") is not None]
    tiers = [tier for tier in known if tier > 0]
    rates = [p["winRate"] for p in team if p.get("winRate") is not None]
    tier = statistics.fmean(tiers) if tiers else 0
    return {
        "avgRankTier": round(tier, 2),
        "avgRank": rank_from_tier(int(tier + 0.5))["name"] if known else None,
        "avgKd": _team_kd(team),
        "rawAvgKd": _raw_team_kd(team),
        "avgWinRate": round(statistics.fmean(rates)) if rates else None,
        "size": len(team),
    }


def _win_prob(ours: dict[str, Any], theirs: dict[str, Any]) -> int | None:
    odds = 50.0
    # A side with no rank read yet averages 0, which isn't Iron, so ranks only
    # count once both sides have some.
    ranks = ours["avgRankTier"] and theirs["avgRankTier"]
    kd_key = (
        "rawAvgKd" if _RAW_KD["on"] and "rawAvgKd" in ours and "rawAvgKd" in theirs else "avgKd"
    )
    kds = ours[kd_key] is not None and theirs[kd_key] is not None
    if not ranks and not kds:
        return None
    if ranks:
        odds += 5 * (ours["avgRankTier"] - theirs["avgRankTier"])
    if kds:
        odds += 20 * (ours[kd_key] - theirs[kd_key])
    return min(95, max(5, round(odds)))


def side_now(state: str, self_team: Any, queue: Any, round_number: Any) -> str | None:
    """Which side you are on right now, or None when that cannot be known."""
    mode = str(queue or "").lower()
    if mode in MODES_WITHOUT_SIDES:
        return None
    start = SIDE_BY_TEAM.get(str(self_team))
    if not start:
        return None
    if state == "PREGAME":
        return start
    if state != "INGAME":
        return None
    half = HALF_LENGTH.get(mode)
    rounds = round_number if isinstance(round_number, int) and round_number > 0 else None
    if not half or rounds is None or rounds > 2 * half:
        return None
    swapped = (rounds - 1) // half % 2 == 1
    other = "Defense" if start == "Attack" else "Attack"
    return other if swapped else start


def finalize(
    players: list[dict[str, Any]],
    *,
    state: str,
    source: str,
    self_team: Any,
    map_name: str | None,
    queue: Any,
    match_id: Any,
    score: Any = None,
) -> dict[str, Any]:
    """Return the finished board."""
    for p in players:
        here = (p.pop("mapWins", None) or {}).get(map_name) if map_name else None
        won, games = here or (0, 0)
        p["mapWinRate"] = {"winRate": round(100 * won / games), "games": games} if games else None
    players.sort(key=lambda x: (x["team"] != self_team, -(x["rankTier"] or 0), -(x["level"] or 0)))
    teams = {
        team: [p for p in players if p["team"] == team]
        for team in dict.fromkeys(p["team"] for p in players)
    }
    stats = {team: _team_stats(members) for team, members in teams.items()}
    for p in players:
        p.pop("kdTotals", None)
    # An observer in a custom match is on a third team.
    theirs = {"Blue": "Red", "Red": "Blue"}.get(str(self_team))
    odds = None
    if state == "INGAME" and self_team in stats and theirs in stats:
        odds = _win_prob(stats[self_team], stats[theirs])
    locked = sum(p.get("selection") == "locked" for p in players)
    return {
        "state": state,
        "stateLabel": STATES.get(state, state),
        "source": source,
        "map": map_name,
        "mode": mode_label(queue),
        "fullHalves": str(queue or "").lower() in HALF_LENGTH,
        "matchId": match_id,
        "selfTeam": self_team,
        "side": side_now(state, self_team, queue, (score or {}).get("round")),
        "players": players,
        "teams": teams,
        "teamStats": stats,
        "winProb": odds,
        "score": score,
        "lockProgress": {"locked": locked, "total": len(players)} if state == "PREGAME" else None,
    }


_ROW_KEYS = (
    "name_hidden",
    "team",
    "agent_id",
    "rank_tier",
    "rr",
    "leaderboard",
    "peak_tier",
    "prev_tier",
    "win_rate",
    "games",
    "kd",
    "hs",
    "level",
    "level_hidden",
    "party",
)


def _blank_row(**known: Any) -> dict[str, Any]:
    blank: dict[str, Any] = dict.fromkeys(_ROW_KEYS)
    return assemble_player(**blank, puuid="p", name="P#1", is_self=False, **known)


def _check_sides() -> None:
    check(side_now("PREGAME", "Red", "competitive", None) == "Attack")
    check(side_now("PREGAME", "Blue", "competitive", None) == "Defense")
    check(side_now("PREGAME", "Red", "swiftplay", None) == "Attack")

    check(side_now("INGAME", "Red", "competitive", 12) == "Attack")
    check(side_now("INGAME", "Red", "competitive", 13) == "Defense")
    check(side_now("INGAME", "Blue", "competitive", 13) == "Attack")
    check(side_now("INGAME", "Red", "competitive", 24) == "Defense")
    check(side_now("INGAME", "Red", "premier", 13) == "Defense")

    check(side_now("INGAME", "Red", "competitive", 25) is None)
    check(side_now("INGAME", "Red", "swiftplay", 3) is None)
    check(side_now("INGAME", "Red", "competitive", None) is None)
    check(side_now("PREGAME", "Blue", "deathmatch", None) is None)
    check(side_now("PREGAME", "Blue", "skirmish2v2", None) is None)
    check(side_now("PREGAME", None, "competitive", None) is None)


def _check_history_done() -> None:
    def row(asked: int, games: int) -> dict[str, Any]:
        return _blank_row(intel={"habits": {"asked": asked}, "form": ["W"] * games})

    depth = DEPTH["games"]
    check(row(depth, 7)["historyDone"], "every game read and only seven of them")
    check(f"only 7 of {depth} games" in row(depth, 7)["historyNote"], row(depth, 7))
    halted = _blank_row(intel={"habits": {"asked": 10}, "form": ["W"] * 10}, stopped="error")
    check(not halted["historyDone"] and "VALORANT may be down" in halted["historyNote"], halted)
    check(row(10, 10)["historyNote"] is None, "still reading says nothing")
    check(row(depth, depth)["historyDone"], "a full history is ticked too")
    note = _history_end(
        {"form": ["W"] * 3, "habits": {"asked": depth}, "queue": "Competitive"}, None
    )["historyNote"]
    check(f"3 of {depth} Competitive games" in note and "Other modes" in note, note)
    gaps = _history_end({"form": ["W"], "habits": {"asked": depth, "missing": 2}}, None)
    check(not gaps["historyDone"] and "didn't send 2" in gaps["historyNote"], gaps)
    check("so many a minute" in _history_end({"form": ["W"]}, "partial")["historyNote"])
    unread = row(0, 0)
    check(unread["rank"] is None and unread["rankTier"] is None, "nothing read as Unranked")
    check(f"all {depth} games" in row(0, depth)["historyNote"], row(0, depth))
    check(not row(0, 7)["historyDone"], "a lookup Riot cut short may have more")
    check(not row(depth, 0)["historyDone"], "no games says nothing to tick")
    DEPTH["days"] = 7
    old = _history_end({"form": ["W"] * 20, "habits": {"asked": 20}, "days": 30}, None)
    check(old["historyNote"] is None, "the old games under the new setting's name")
    DEPTH["days"] = 30


def _check_named_late() -> None:
    from unittest import mock

    from common.check import present
    from match_tally import tally

    # An agent valorant-api lists only after the games were counted.
    game = {
        "teams": [{"teamId": "Red", "won": True}],
        "players": [{"subject": "me", "teamId": "Red", "characterId": "new"}],
    }
    agents = present(tally([game], "me"))["agents"]
    counted = [{"agentId": a, "games": n} for a, n in agents.items()]
    named = {"name": "Newcomer", "role": "Duelist"}
    for listed, tops in ((None, []), (named, [{"agent": "Newcomer", "games": 1}])):
        with mock.patch(f"{__name__}.resolve_agent", return_value=listed):
            row = _blank_row(intel={"topAgents": counted})
        got = [{k: t[k] for k in ("agent", "games")} for t in row["topAgents"]]
        check(got == tops, row["topAgents"])


def _check_teams() -> None:
    sides = [{"avgRankTier": 0, "avgKd": kd} for kd in (1.2, 1.0)]
    check(_win_prob(sides[0], sides[1]) == 54)
    average = _team_stats([{"rankTier": 12}, {"rankTier": 13}])["avgRank"]
    check(average == "Gold 2", "a half went down to the even rank")

    steady = [{"kd": 1.0, "kdTotals": [300, 300]}] * 4
    skewed = [*steady, {"kd": 2.5, "kdTotals": [25, 10]}]
    check(_team_stats(skewed)["avgKd"] == 1.02)
    check(_team_stats(skewed)["rawAvgKd"] == 1.3)
    check(_team_stats([*steady, {"kd": 2.5, "kdTotals": [100, 40]}])["avgKd"] == 1.09)
    check(_team_stats([*steady, {"kd": 10.0, "kdTotals": [10, 0]}])["avgKd"] == 1.02)
    check(_team_stats([*steady, {"kd": 2.0, "kdTotals": [400, 200]}])["avgKd"] == 1.2)
    check(_team_stats([{"kd": 1.2, "kdTotals": [360, 300]}] * 5)["avgKd"] == 1.2)
    check(_team_stats([{"kd": 2.5, "kdTotals": [25, 10]}, *([{"kd": None}] * 4)])["avgKd"] == 1.05)
    check(_team_stats([*steady, {"kd": 0.0, "kdTotals": [0, 0]}])["avgKd"] == 1.0)
    check(_team_stats([{"kd": 0.0, "kdTotals": [0, 0]}])["avgKd"] is None)
    check(_team_stats([])["avgKd"] is None)
    check(_team_stats([{"kd": float("inf")}, {"kd": float("nan")}])["avgKd"] is None)
    check(_team_stats([*steady, {"kd": 0.0, "kdTotals": [0, 150]}])["avgKd"] == 0.8)
    # Fallback without kdTotals: form length scales thin samples, bare rows keep equal weight.
    form_steady = [{"kd": 1.0, "form": ["W"] * 20}] * 4
    check(_team_stats([*form_steady, {"kd": 2.5, "form": ["W"]}])["avgKd"] == 1.02)
    check(_team_stats([*form_steady, {"kd": 10.0, "form": ["W"]}])["avgKd"] == 1.04)
    check(_team_stats([{"kd": 1.2}, {"kd": 1.0}])["avgKd"] == 1.1)


def _check_finalize() -> None:
    for queue, halves in (("custom", True), ("premier", True), ("", False), ("swiftplay", False)):
        made = finalize(
            [],
            state="INGAME",
            source="local",
            self_team="Blue",
            map_name=None,
            queue=queue,
            match_id="m",
        )
        check(made["fullHalves"] is halves, (queue, made["mode"]))
    row = {
        "p": 1,
        "mapWins": {"Ascent": [2, 3]},
        "kd": 1.5,
        "kdTotals": [150, 100],
        "team": "Blue",
        "rankTier": None,
        "level": 1,
    }
    lobby = finalize(
        [row],
        state="MENUS",
        source="local",
        self_team="Blue",
        map_name="Ascent",
        queue="Lobby",
        match_id="lobby",
    )
    check(lobby["players"][0]["mapWinRate"] == {"winRate": 67, "games": 3}, lobby)
    check("kdTotals" not in lobby["players"][0], "kdTotals leaked onto the board")
    check(lobby["teamStats"]["Blue"]["avgKd"] == 1.5, lobby["teamStats"])


if __name__ == "__main__":
    _check_sides()
    _check_history_done()
    _check_named_late()
    _check_teams()
    _check_finalize()
    print("board self-check OK (sides, history notes, agents, team averages, and maps)")
