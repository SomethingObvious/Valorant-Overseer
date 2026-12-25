# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""A player's career, read from their recent matches."""

from __future__ import annotations

from typing import Any

from common.check import check
from vconstants import map_name_from_path, rank_from_tier, rr_moved


def form_streak(form: list[Any]) -> dict[str, Any] | None:
    """Return the run of wins or losses at the head of `form`, or None."""
    if not form or form[0] == "D":
        return None
    first = form[0]
    run = next((n for n, result in enumerate(form) if result != first), len(form))
    return {"type": first, "count": run}


TOP_GUNS = 10
STANDARD_QUEUES = frozenset({"competitive", "unrated", "swiftplay", "premier"})


def career_mids(entries: list[dict[str, Any]], count: int) -> list[str]:
    """Return the last `count` standard-mode matches, however few that is."""
    return [
        e["MatchID"]
        for e in entries
        if e.get("MatchID") and str(e.get("QueueID") or "").lower() in STANDARD_QUEUES
    ][:count]


def _came_from(update: dict[str, Any]) -> dict[str, Any]:
    moved = rr_moved(update)
    if moved is None:
        return {}
    return {"rrMoved": moved, "rankBefore": rank_from_tier(update["TierBeforeUpdate"]).get("name")}


def rating_run(updates: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Riot's rating history as the chart wants it, newest first, without placements or dodges."""
    out: list[dict[str, Any]] = []
    for update in updates:
        tier = int(update.get("TierAfterUpdate") or 0)
        # A dodge costs rating with no map behind it.
        if tier < 3 or not update.get("MapID"):
            continue
        out.append(
            {
                "matchId": update.get("MatchID"),
                "startMillis": update.get("MatchStartTime"),
                "map": map_name_from_path(update.get("MapID") or ""),
                "tierAfter": tier,
                "rrAfter": update.get("RankedRatingAfterUpdate"),
                "rrDelta": update.get("RankedRatingEarned"),
                "rankAfter": rank_from_tier(tier).get("name"),
                **_came_from(update),
            }
        )
    out.sort(key=lambda r: -int(r.get("startMillis") or 0))
    return out


def career_summary(matches: list[Any]) -> dict[str, Any]:
    """Return what a career's matches add up to: averages, agents, maps, guns and buys."""
    n = len(matches)
    if not n:
        return {
            "averages": {
                "games": 0,
                "wins": 0,
                "winRate": 0,
                "kd": 0,
                "kills": 0,
                "deaths": 0,
                "assists": 0,
                "hsPct": 0,
            },
            "coPlayers": [],
        }
    wins = sum(1 for m in matches if m["result"] == "Victory")
    k = sum(m["kills"] for m in matches)
    d = sum(m["deaths"] for m in matches)
    a = sum(m["assists"] for m in matches)
    hs = [m["hsPct"] for m in matches if m.get("hsPct") is not None]

    seen: dict[str, dict[str, Any]] = {}
    for m in matches:
        for mate in m["teammates"]:
            pid = mate.get("puuid")
            if not pid:
                continue
            e = seen.setdefault(
                pid,
                {
                    "puuid": pid,
                    "name": mate.get("name"),
                    "sharedMatches": 0,
                    "wins": 0,
                    "agents": set(),
                },
            )
            e["sharedMatches"] += 1
            e["wins"] += m["result"] == "Victory"
            e["name"] = mate.get("name") or e["name"]
            if mate.get("agent"):
                e["agents"].add(mate["agent"])
    co_players = sorted(
        (
            {
                "puuid": e["puuid"],
                "name": e["name"],
                "sharedMatches": e["sharedMatches"],
                "winRate": round(100 * e["wins"] / e["sharedMatches"]),
                "agents": sorted(e["agents"]),
            }
            for e in seen.values()
            if e["sharedMatches"] >= 2
        ),
        key=lambda x: x["sharedMatches"],
        reverse=True,
    )[:6]

    guns: dict[str, int] = {}
    heads: dict[str, int] = {}
    hits: dict[str, int] = {}
    for row in matches:
        for gun in (row or {}).get("gunKills") or []:
            name = str(gun.get("name") or "")
            if name:
                guns[name] = guns.get(name, 0) + int(gun.get("kills") or 0)
                heads[name] = heads.get(name, 0) + int(gun.get("heads") or 0)
                hits[name] = hits.get(name, 0) + int(gun.get("hits") or 0)
    total_gun_kills = sum(guns.values())

    forced = lost_pistols = won_pistols = 0
    bonus: dict[str, int] = {}
    for row in matches:
        habit = (row or {}).get("buys") or {}
        forced += int(habit.get("forced") or 0)
        lost_pistols += int(habit.get("lostPistols") or 0)
        won_pistols += int(habit.get("wonPistols") or 0)
        for name, rounds in (habit.get("bonus") or {}).items():
            bonus[str(name)] = bonus.get(str(name), 0) + int(rounds or 0)
    top_guns = [
        {
            "name": name,
            "kills": kills,
            "share": round(100 * kills / total_gun_kills) if total_gun_kills else 0,
            "hsPct": round(100 * heads[name] / hits[name]) if hits[name] else None,
        }
        for name, kills in sorted(guns.items(), key=lambda kv: (-kv[1], kv[0]))[:TOP_GUNS]
        if kills
    ]

    return {
        "averages": {
            "games": n,
            "wins": wins,
            "winRate": round(100 * wins / n),
            "kills": round(k / n, 1),
            "deaths": round(d / n, 1),
            "assists": round(a / n, 1),
            "kd": round(k / d, 2) if d else float(k),
            "hsPct": round(sum(hs) / len(hs)) if hs else None,
        },
        "coPlayers": co_players,
        "topGuns": top_guns,
        "forceHabit": {
            "forced": forced,
            "chances": lost_pistols,
            "pct": round(100 * forced / lost_pistols) if lost_pistols else None,
        },
        "bonusBuys": [
            {
                "name": name,
                "rounds": n,
                "share": round(100 * n / won_pistols) if won_pistols else 0,
            }
            for name, n in sorted(bonus.items(), key=lambda kv: (-kv[1], kv[0]))[:3]
        ],
        "bonusRounds": won_pistols,
    }


def _self_check() -> None:
    # A career is read from 5v5 modes when there are enough of them, and an
    # arena player still gets one rather than an empty panel.
    mixed = [
        {"MatchID": "a", "QueueID": "abilitydraftarena"},
        {"MatchID": "b", "QueueID": "competitive"},
        {"MatchID": "c", "QueueID": "deathmatch"},
        {"MatchID": "d", "QueueID": "unrated"},
        {"MatchID": "e", "QueueID": "swiftplay"},
    ]
    check(career_mids(mixed, 8) == ["b", "d", "e"])
    check(career_mids(mixed[:3], 8) == ["b"])

    run = rating_run(
        [
            {
                "MatchID": "old",
                "MapID": "/Game/Maps/Ascent/Ascent",
                "MatchStartTime": 1,
                "TierAfterUpdate": 12,
                "RankedRatingAfterUpdate": 40,
            },
            {"MatchID": "placement", "MapID": "x", "MatchStartTime": 0, "TierAfterUpdate": 0},
            {"MatchID": "dodge", "MapID": "", "MatchStartTime": 3, "TierAfterUpdate": 13},
            {
                "MatchID": "new",
                "MapID": "/Game/Maps/Ascent/Ascent",
                "MatchStartTime": 2,
                "TierBeforeUpdate": 12,
                "RankedRatingBeforeUpdate": 85,
                "TierAfterUpdate": 13,
                "RankedRatingAfterUpdate": 5,
            },
        ]
    )
    check([r["matchId"] for r in run] == ["new", "old"], run)
    check((run[0]["rrMoved"], run[0]["rankBefore"]) == (20, "Gold 1"), run[0])
    check("rankBefore" not in run[1], "a rank before that Riot never sent")

    bought = [
        {
            "result": result,
            "kills": kills,
            "deaths": 10,
            "assists": 2,
            "hsPct": 20,
            "teammates": [],
            "buys": {"bonus": {"Spectre": 1}},
        }
        for result, kills in (("Victory", 10), ("Defeat", 20))
    ]
    # Four won pistols, and a gun bought after three of them.
    pistols = [{**bought[0], "buys": {"bonus": {"Spectre": 3}, "wonPistols": 4}}]
    check(career_summary(pistols)["bonusBuys"][0]["share"] == 75, career_summary(pistols))
    averages = career_summary(bought)["averages"]
    check((averages["games"], averages["kills"], averages["winRate"]) == (2, 15.0, 50), averages)

    mate = {"puuid": "m", "name": "Mate#1"}
    duo = [{**row, "teammates": [mate]} for row in bought + bought[:1]]
    check(career_summary(duo)["coPlayers"][0]["winRate"] == 67, career_summary(duo)["coPlayers"])

    shot = [
        {
            **bought[0],
            "gunKills": [
                {"name": "Vandal", "kills": 3, "heads": 6, "hits": 20},
                {"name": "Headhunter", "kills": 1, "heads": 1, "hits": 1},
                {"name": "Jett Abilities", "kills": 2, "heads": 0, "hits": 0},
            ],
        },
        {**bought[1], "gunKills": [{"name": "Vandal", "kills": 1, "heads": 4, "hits": 20}]},
    ]
    top = {g["name"]: g for g in career_summary(shot)["topGuns"]}
    check(list(top) == ["Vandal", "Jett Abilities", "Headhunter"], top)
    check((top["Vandal"]["share"], top["Vandal"]["hsPct"]) == (57, 25), top)
    check(top["Jett Abilities"]["hsPct"] is None, top)

    print("career self-check OK (5v5 only, rating line, bonus buys, duo wins, guns)")


if __name__ == "__main__":
    _self_check()
