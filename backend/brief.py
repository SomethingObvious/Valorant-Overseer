# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The brief on each player: players in, lines out, each with the count behind it."""

from __future__ import annotations

import json
from typing import Any

import overseerlog
from common.check import check
from likely_buy import OPENING_KIND, forecast, forecast_line, opening_stage, opening_tag
from line_picks import MAX_SHOWN, ROUND_KINDS
from peers import norms
from player_lines import STYLE_Z, lines_for
from round_economy import (
    full_halves,
    money_carries,
    pistol_rounds,
    round_context,
    round_ctx,
    scores_seen,
)
from shield_pick import shield_advice
from tendency_panel import OTHER_ROUND, card_tags, tendencies

LOG = overseerlog.get_logger("brief")
# An observer in a custom match is on a third team.
TEAMS = {"Blue", "Red"}


class _Lobby:
    """What every player's brief takes from the board, worked out once."""

    def __init__(self, board: dict[str, Any]) -> None:
        """Read the round, the sides, and the enemies' games before any brief is made."""
        self.map = str(board.get("map") or "")
        self.mine = str(board.get("selfTeam") or "")
        self.side = str(board.get("side") or "").lower() or None
        self.state = str(board.get("state") or "")
        self.score = board.get("score") or {}
        self.reading = bool(board.get("reading"))
        self.full_halves = full_halves(board)
        self.round, self.pistol_lost_by = round_context(board)
        self.pistols = pistol_rounds(board)
        self.seen = scores_seen(board)
        self.players = [p for p in board.get("players") or [] if isinstance(p, dict)]
        self.against = [
            list(p.get("reads") or [])
            for p in self.players
            if {self.mine, str(p.get("team") or "")} == TEAMS
        ]

    def buying(self) -> bool:
        """Whether a shield is a real choice this round."""
        # The Range comes through as a match too, and a pistol buy is a few
        # hundred credits.
        pistol = opening_stage(self.state, self.round, None, self.pistols) == "pistol"
        return bool(self.pistols) and self.map != "The Range" and not pistol

    def others(self, player: dict[str, Any], *, ours: bool) -> tuple[str, ...]:
        """Return the agents of everyone else on your team, or on theirs."""
        return tuple(
            str(q.get("agent") or "")
            for q in self.players
            if q is not player
            and q.get("team") in TEAMS
            and (str(q.get("team") or "") == self.mine) == ours
        )


def _scope(brief: list[dict[str, Any]], agent: str) -> str:
    """Say how much of a brief comes from games on other agents."""
    row: dict[str, Any] = next((row for row in brief if row["read"] == "agents"), {})
    options = row.get("options") or []
    total = int(row.get("count") or 0)
    on_agent = next((int(o["count"]) for o in options if o["option"] == agent), 0)
    if agent and total and on_agent < total:
        return f"{agent}: {on_agent}/{total} games"
    if len(options) < 2:
        return ""
    played = ", ".join(str(o["option"]) for o in options[:3])
    return f"Includes {played}" + ("…" if len(options) > 3 else "")


def _compose(p: dict[str, Any], lobby: _Lobby, reads: list[Any], *, ready: bool) -> None:
    """Put a player's brief, tendencies, shield, and tags on their row."""
    team = str(p.get("team") or "")
    teammate = bool(lobby.mine) and team == lobby.mine
    placed = {lobby.mine, team} <= TEAMS
    n = lobby.round
    side = None
    if placed:
        other = {"attack": "defense", "defense": "attack"}.get(lobby.side or "")
        side = lobby.side if teammate else other
    round_kind = OTHER_ROUND if n and lobby.pistols else None
    if n in lobby.pistols:
        round_kind = "pistol"
    elif placed and lobby.pistol_lost_by and (lobby.pistol_lost_by == "ally") == teammate:
        round_kind = "after_lost_pistol"

    puuid = str(p.get("puuid") or "")
    # "Unknown" is one valorant-api doesn't list yet.
    agent = "" if p.get("agent") in (None, "Unknown") else str(p["agent"])
    brief = p["brief"] = (
        lines_for(
            puuid,
            reads,
            lobby.map,
            teammate=teammate,
            on_side=side,
            round_kind=round_kind,
            agent=agent,
        )
        if puuid
        else []
    )
    scope = _scope(brief, agent)
    counted = [r.get("agent") for r in reads if r]
    ctx = None
    if n and placed and lobby.full_halves:
        ctx = round_ctx(lobby.seen, n, "ally" if teammate else "enemy")
    likely = forecast(brief, ctx, next((row.get("band") for row in brief), None))
    if likely is not None:
        brief.append(forecast_line(likely, puuid, len(counted), scope))
    p["tendencies"] = tendencies(
        brief,
        is_self=bool(p.get("isSelf")),
        side=side,
        round_kind=round_kind,
        likely=likely,
        after_pistol=n is not None and n - 1 in lobby.pistols,
        agent=agent,
        on_agent=counted.count(agent),
        agents_known=bool(counted) and all(counted),
        matches=len(counted),
        reading=lobby.reading and not ready,
    )
    if teammate and placed and lobby.buying():
        p["tendencies"]["shields"] = shield_advice(
            reads,
            lobby.against,
            agent,
            allies=lobby.others(p, ours=True),
            foes=lobby.others(p, ours=False),
            money=money_carries(lobby.score, lobby.seen, full_halves=lobby.full_halves),
            you=bool(p.get("isSelf")),
        )
    for row in brief:
        row["scope"] = scope
    p["autoTags"] = list(p.get("autoTags") or []) + card_tags(p["tendencies"])
    if not teammate and team in TEAMS:
        stage = opening_stage(lobby.state, n, ctx, lobby.pistols)
        chip = opening_tag(reads, agent, stage, side) if stage else None
        if chip:
            p["autoTags"].insert(0, chip)


def attach(board: dict[str, Any]) -> dict[str, Any]:
    """Compose every player's brief for this board, and drop the raw measurements."""
    lobby = _Lobby(board)
    for p in lobby.players:
        reads = p.pop("reads", None) or []
        ready = bool(p.pop("readsReady", None))
        try:
            _compose(p, lobby, reads, ready=ready)
        except Exception as e:
            LOG.warning("brief not composed for %s: %r", str(p.get("puuid") or "")[:8], e)
            p["brief"] = []
    return board


def _games(**pistol: float) -> list[dict[str, Any]]:
    from common.sample_read import sample_buys, sample_read

    buys = sample_buys(pistol=pistol or {"rounds": 5.0, "unknown": 5.0, "shield_none": 5.0})
    sums = {"open_all": [8.0, 20.0], "first_lethal_attack": [324000.0, 12.0]}
    return [sample_read(match_id=f"m{i}", sums=sums, buys=buys) for i in range(6)]


TIE = {"rounds": 4.0, "ghost": 2.0, "sheriff": 2.0, "shield_none": 4.0}


def _board(match_id: str, ally: int, enemy: int, *players: dict[str, Any]) -> dict[str, Any]:
    return {
        "matchId": match_id,
        "map": "Bind",
        "fullHalves": True,
        "selfTeam": "Red",
        "score": {"ally": ally, "enemy": enemy, "round": ally + enemy + 1},
        "players": [{"puuid": "p0", "team": "Red", **p} for p in players],
    }


def _check_lines() -> None:
    rows = _games()
    board: dict[str, Any] = {
        "map": "Bind",
        "fullHalves": True,
        "selfTeam": "Red",
        "players": [
            {"puuid": "p0", "team": "Red", "reads": rows},
            {"puuid": "p5", "team": "Blue", "reads": rows},
            {"puuid": "p6", "team": "Blue", "reads": rows[:2]},
            {"puuid": "p7", "team": "Blue"},
        ],
    }
    attach(board)
    players: dict[str, dict[str, Any]] = {p["puuid"]: p for p in board["players"]}
    check(all("reads" not in p for p in players.values()), "raw measurements dropped")
    check(players["p6"]["brief"] == [] and players["p7"]["brief"] == [], "too few, no lines")
    check(players["p0"]["brief"] and players["p5"]["brief"], "lines for the readable players")
    laddered = [r for r in players["p0"]["brief"] if r["kind"] == "tendency"]
    check(
        bool(laddered) and all(r.get("low") and r.get("high") and r.get("own") for r in laddered),
        "every tendency row has its ladder figures",
    )
    styles = [row for row in players["p0"]["brief"] if row["kind"] == "style"]
    check([row["read"] for row in styles] == ["pace"], styles)
    check(styles[0]["count"] == 6 and 0 < float(styles[0]["pct"]) < 1, styles[0])
    check(not styles[0]["show"], "the pace score stays off the panel")
    check(
        all(abs(float(row["value"])) >= STYLE_Z or not row["words"] for row in styles), "no typical"
    )
    carries = [row for row in players["p0"]["brief"] if row["read"].startswith("carry_")]
    check([row["read"] for row in carries] == ["carry_ghost"], carries)
    check(carries[0]["headline"] == "Rounds with Ghost", carries[0]["headline"])
    unlisted = {**board, "players": [{"puuid": "p5", "team": "Blue", "reads": rows}]}
    unlisted["players"][0]["agent"] = "Unknown"
    said = json.dumps(attach(unlisted))
    check(said.count("Unknown") == 1, "an agent with no name yet read as one")
    check(
        all(row["matches"] >= int(norms()["min_read"]) for row in players["p0"]["brief"]),
        "enough behind every line",
    )
    check(
        all(row["for"] == "teammate" for row in players["p0"]["brief"])
        and all(row["for"] == "opponent" for row in players["p5"]["brief"]),
        "composed for this side of the lobby",
    )


def _check_most_shown() -> None:
    """Hold back the least of three habits, each with a theme of its own."""
    from unittest import mock

    from common.sample_read import sample_buys

    sums = {"open_all": [20.0, 20.0], "plant_rate": [12.0, 12.0]}
    buys = sample_buys(full={"rounds": 5.0, "operator": 5.0, "shield_heavy": 5.0})
    habits = [{**r, "sums": sums, "buys": buys} for r in _games()]
    for most in (3, MAX_SHOWN):
        with mock.patch("line_picks.MAX_SHOWN", most):
            board = attach(_board("m9", 1, 1, {"reads": habits}))
        shown = [r for r in board["players"][0]["brief"] if r["show"] and r["kind"] != "style"]
        check(len(shown) == most, (most, [r["read"] for r in shown]))


def _check_rounds() -> None:
    from common.sample_read import sample_buys

    rows, tied = _games(), _games(**TIE)
    round_one = _board("m1", 0, 0, {"reads": rows})
    attach(round_one)
    check(
        any(r.get("now") and r["read"] == "pistol" for r in round_one["players"][0]["brief"]),
        "pistol now",
    )
    round_five = _board("m1", 2, 2, {"reads": rows})
    attach(round_five)
    five = round_five["players"][0]["brief"]
    check(not any(r.get("now") for r in five), "no family is round five's")
    check(not any(r.get("show") and r["read"] in ROUND_KINDS for r in five), "pistol yields")
    check(all("scope" in r for r in five), "scope on every line")
    round_two = _board("m1", 0, 1, {"reads": tied, "agent": "Jett"})
    attach(round_two)
    sc = round_two["players"][0]["tendencies"]
    check(sc["title"] == "Tendencies" and sc["footer"] == "Last 6 ranked games · all on Jett", sc)
    check(sc["buy"] is None and sc["empty"] == "Too little post-loss history.", sc)
    check(sc["main"] is None and sc["habits"], sc)
    check(all("of peers" in h["evidence"] for h in sc["habits"]), sc["habits"])
    check(
        all(0 < h["pct"] < 1 and (h["pos"] > 0) == (h["pct"] > 0.5) for h in sc["habits"]), "curve"
    )
    lost = {"rounds": 2.0, "ghost": 1.0, "sheriff": 1.0, "shield_none": 2.0}
    both = sample_buys(pistol=TIE, after_lost_pistol=lost)
    round_two["players"] = [
        {"puuid": "p0", "team": "Red", "reads": [{**r, "buys": both} for r in rows]}
    ]
    attach(round_two)
    sc = round_two["players"][0]["tendencies"]
    check(sc["buy"]["label"] == "After pistol loss · 12 past rounds", sc["buy"])
    check(sc["buy"]["guns"] == "Ghost / Sheriff: 6/12 each", sc["buy"])
    check(sc["buy"]["armor"].startswith("No armor 12/12"), sc["buy"])
    check(sc["empty"] == "", sc)
    round_one = _board("m1", 0, 0, {"reads": tied, "isSelf": True})
    attach(round_one)
    sc = round_one["players"][0]["tendencies"]
    check(sc["title"] == "Your history" and sc["buy"]["label"] == "Pistol · 24 past rounds", sc)
    check(sc["buy"]["guns"] == "Ghost / Sheriff: 12/24 each" and sc["habits"], sc)
    check("shields" not in sc, "no shield card on a pistol")
    round_five = _board("m1", 2, 2, {"reads": tied, "isSelf": True})
    attach(round_five)
    sc = round_five["players"][0]["tendencies"]
    check(sc["buy"] is None and sc["empty"] == "" and sc["main"] is None, sc)
    check(sc["habits"] and all(not h["suggest"] for h in sc["habits"]), "no coaching on own card")


def _check_observer() -> None:
    from common.sample_read import sample_buys

    # An observer's own kills are nobody's to play against, and they buy nothing.
    casts = {"carried": {"Vandal": 20}, "opening": {"lost": {"saved": 1}}}
    casts["buys"] = sample_buys(pistol=TIE)
    kills = {"heavy_margin_kill": [20.0, 20.0]}
    for you_on, n_now, chipped, shielded in (
        ("Red", 1, ["p5"], []),
        ("Red", 2, ["p5"], ["p0"]),
        ("Neutral", 2, [], []),
    ):
        watched = {**_board(f"seen-{you_on}", n_now - 1, 0), "selfTeam": you_on}
        watched["players"] = [
            {
                "puuid": puuid,
                "team": team,
                "reads": [
                    {**r, **casts, "sums": kills if puuid == "caster" else {}} for r in _games()
                ],
            }
            for puuid, team in (("p0", "Red"), ("p5", "Blue"), ("caster", "Neutral"))
        ]
        attach(watched)
        by_id = {q["puuid"]: q for q in watched["players"]}
        chips = [
            w for w, q in by_id.items() if any(t["kind"] == OPENING_KIND for t in q["autoTags"])
        ]
        check(chips == chipped, (you_on, n_now, chips))
        cards = {w: q["tendencies"].get("shields") for w, q in by_id.items()}
        check([w for w, card in cards.items() if card] == shielded, (you_on, n_now, cards))
        check("this team" not in str((cards["p0"] or {}).get("evidence")), cards)


def _check_whose_shield() -> None:
    from unittest import mock

    rows = _games()
    players: list[dict[str, Any]] = [
        {"reads": rows, "isSelf": True},
        {"puuid": "p1", "reads": rows},
        {"puuid": "p2", "team": "Blue", "reads": rows},
    ]
    for where, want in (
        ({}, [True, False, None]),
        ({"map": "The Range"}, [None] * 3),
        ({"mode": "Custom", "fullHalves": False}, [None] * 3),
    ):
        lobby = {**_board("m1", 2, 2, *players), **where}
        with mock.patch(f"{__name__}.shield_advice", lambda *_a, **k: {"you": k["you"]}):
            attach(lobby)
        got = [(q["tendencies"].get("shields") or {}).get("you") for q in lobby["players"]]
        check(got == want, (where, got))


def _check_later_rounds() -> None:
    from common.sample_read import sample_buys

    full = sample_buys(full={"rounds": 4.0, "vandal": 4.0, "shield_heavy": 4.0})
    enemy = {"puuid": "p5", "team": "Blue"}
    for won in range(4):
        round_context(_board("m7", won, 0))
    swept = _board("m7", 4, 0, {**enemy, "reads": [{**r, "buys": full} for r in _games()]})
    attach(swept)
    sc = swept["players"][0]["tendencies"]
    check(sc["buy"]["label"] == "Likely this round · after three or more lost rounds", sc["buy"])
    check(sc["buy"]["guns"].startswith("Vandal"), sc["buy"])
    check(any(r["kind"] == "forecast" for r in swept["players"][0]["brief"]), "line")
    for mode, kind in (
        ("Swiftplay", "Pistol · 24 past rounds"),
        ("Spike Rush", ""),
        ("Custom", ""),
    ):
        elsewhere = _board("m7", 4, 0, {**enemy, "reads": _games(**TIE)})
        elsewhere.update(mode=mode, fullHalves=False)
        attach(elsewhere)
        buy = elsewhere["players"][0]["tendencies"]["buy"] or {}
        check(buy.get("label", "") == kind, (mode, buy))


def _check_few_games() -> None:
    enemy = {"puuid": "p6", "team": "Blue"}
    few = _board("m8", 0, 0, {**enemy, "reads": _games()[:2]})
    attach(few)
    sc = few["players"][0]["tendencies"]
    check(sc["empty"] == "Need 5 ranked games for a read." and "Last 2" in sc["footer"], sc)
    loading = {**_board("m8", 0, 0, enemy), "reading": {"done": 1}}
    attach(loading)
    sc = loading["players"][0]["tendencies"]
    check(sc["empty"] == "Reading their games." and sc["footer"] is None, sc)
    loading["players"] = [{**enemy, "reads": _games()[:2], "readsReady": True}]
    attach(loading)
    sc = loading["players"][0]["tendencies"]
    check(sc["empty"] == "Need 5 ranked games for a read.", "their games are all in")
    check("readsReady" not in loading["players"][0], loading["players"][0])


def _self_check() -> None:
    _check_lines()
    _check_most_shown()
    _check_rounds()
    _check_observer()
    _check_whose_shield()
    _check_later_rounds()
    _check_few_games()
    print("brief self-check OK (rounds, sides, observers, shields, thin samples)")


if __name__ == "__main__":
    _self_check()
