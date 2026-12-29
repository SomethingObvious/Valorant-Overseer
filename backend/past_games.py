# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Your last few matches with their scoreboards, for the History screen."""

from __future__ import annotations

import contextlib
import logging
import os
import re
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from itertools import batched, count, groupby
from pathlib import Path
from typing import TYPE_CHECKING, Any

import atlas
import encounter_log
import history
import overseerlog
import peers
import requests
import valapi
from agents import resolve_agent
from board import ONE_ROUND_MODES
from common.check import check, present
from common.jsonstore import data_path, file_time, read_json, write_atomic
from identity import fallback_name, riot_names
from kept_matches import kept_detail, slim
from lookups import RETRY_SECS, is_throttled, said_no
from match_details import played
from match_tally import hs_pct, mode_label, shots_by_player
from ranks import rank_from_mmr
from riot_budget import BUDGET
from rounds import round_stats, rounds_played
from vconstants import map_name_from_path, rank_from_tier

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator

LOG = overseerlog.get_logger("past_games")

# The most the window may ask for. Every match not on disk yet is a request
# to Riot, and forty is two pages of history.
MOST = 40
# Riot's match history answers twenty at a time.
_PAGE = 20
_DIR = Path(data_path("games"))
_YOU = data_path("you.json")
_ID = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
_POOL = ThreadPoolExecutor(max_workers=6, thread_name_prefix="past-games")
_PEAKS_LOCK = threading.Lock()


# Raised whenever a figure on the scoreboard is counted another way, so the
# ones saved before get counted again.
_RULES = 6
_CAST_KEYS = ("grenadeCasts", "ability1Casts", "ability2Casts", "ultimateCasts")
_CAST_SLOTS = (("C", "casts_c"), ("Q", "casts_q"), ("E", "casts_e"), ("X", "casts_x"))


class _UnsentError(Exception):
    """Riot didn't send what was asked for, so asking again later works."""


def _listed(auth: Any, puuid: str, count: int) -> tuple[list[tuple[str, Any]], bool]:
    # Each match's ID and when it began, with whether the list was cut short.
    ids: list[tuple[str, Any]] = []
    for start in range(0, count, _PAGE):
        end = min(count, start + _PAGE)
        page = auth.pd_get(
            f"/match-history/v1/history/{puuid}?startIndex={start}&endIndex={end}",
            retries=2,
            urgent=True,
        )
        if is_throttled(page):
            if not ids:
                msg = "Riot is limiting requests"
                raise _UnsentError(msg)
            return ids, True
        entries = page.get("History") if isinstance(page, dict) else None
        if not isinstance(entries, list):
            msg = f"Riot's match history didn't come back: {str(page)[:200]}"
            raise TypeError(msg)
        rows = [e for e in entries if isinstance(e, dict) and e.get("MatchID")]
        found = [(e["MatchID"], e.get("GameStartTime")) for e in rows]
        ids.extend(found)
        if len(found) < end - start:
            break
    return ids[:count], False


def _agent(agent_id: Any) -> str | None:
    return (resolve_agent(str(agent_id or "")) or {}).get("name")


def _casts(raw: Any) -> list[int] | None:
    if not isinstance(raw, dict):
        return None
    parsed = [
        int(v)
        if isinstance(v := raw.get(k), (int, float)) and not isinstance(v, bool) and v >= 0
        else None
        for k in _CAST_KEYS
    ]
    return [v or 0 for v in parsed] if any(v is not None for v in parsed) else None


def scoreboard(md: dict[str, Any]) -> dict[str, Any] | None:
    """One match's end-of-game scoreboard, the same whoever asks for it."""
    info = md.get("matchInfo") or {}
    raw = [p for p in md.get("players") or [] if isinstance(p, dict) and p.get("subject")]
    if not raw or not info.get("matchId"):
        return None
    teams = [t for t in md.get("teams") or [] if isinstance(t, dict) and t.get("teamId")]
    rounds = rounds_played(md)
    # These modes are one long round, so a figure per round says nothing, and
    # the score of a side is its points.
    queue = str(info.get("queueID") or info.get("queueId") or "")
    one_round = queue.lower() in ONE_ROUND_MODES
    extra = {} if one_round else round_stats(md, rounds)
    raw.sort(key=lambda p: -int((p.get("stats") or {}).get("score") or 0))
    shots = shots_by_player(md)
    players = []
    for p in raw:
        sub = p["subject"]
        st = p.get("stats") or {}
        more = extra.get(sub) or {}
        players.append(
            {
                "puuid": sub,
                "name": f"{p['gameName']}#{p.get('tagLine') or ''}"
                if p.get("gameName")
                else fallback_name(sub),
                "team": p.get("teamId"),
                "agent": _agent(p.get("characterId")),
                "agentId": p.get("characterId"),
                "kills": int(st.get("kills") or 0),
                "deaths": int(st.get("deaths") or 0),
                "assists": int(st.get("assists") or 0),
                "acs": None if one_round else round(int(st.get("score") or 0) / rounds),
                "adr": more.get("adr"),
                "hsPct": hs_pct(shots.get(sub, (0, 0))),
                "kast": more.get("kastPct"),
                "firstBloods": more.get("firstBloods"),
                "casts": None if queue.lower() == "deathmatch" else _casts(st.get("abilityCasts")),
                "tier": int(p.get("competitiveTier") or 0),
                "level": int(p.get("accountLevel") or 0) or None,
            }
        )
    return {
        "matchId": info["matchId"],
        "map": map_name_from_path(info.get("mapId") or ""),
        "mode": mode_label(queue),
        "gameMode": info.get("gameMode"),
        "startedAt": info.get("gameStartMillis"),
        "lengthMs": info.get("gameLengthMillis"),
        "rounds": rounds,
        "teams": [
            {
                "id": t["teamId"],
                "roundsWon": int((one_round and t.get("numPoints")) or t.get("roundsWon") or 0),
                "won": bool(t.get("won")),
            }
            for t in teams
        ],
        "players": players,
        "rules": _RULES,
    }


def _ability_names(line: dict[str, Any], agent: str | None) -> dict[str, Any]:
    if not isinstance(line.get("casts"), list) or not agent:
        return {}
    names = valapi.ability_names(agent)
    return {"abilityNames": [names.get(k, "") for k in "CQEX"]} if names else {}


def _abilities(me: dict[str, Any] | None, rounds: int, mode: Any) -> list[dict[str, Any]] | None:
    if not me or not isinstance(casts := me.get("casts"), list) or len(casts) != 4:
        return None
    agent = str(me.get("agent") or "") or None
    names = valapi.ability_names(agent)
    tier = me.get("tier") if mode == "Competitive" else None
    peer_cell = (
        peers.cell(peers.norms()["tendencies"], agent, peers.band(tier)) if agent and tier else {}
    )
    per_round = rounds > 1 and me.get("acs") is not None
    out: list[dict[str, Any]] = []
    for used, (key, read) in zip(casts, _CAST_SLOTS, strict=True):
        name = names.get(key)
        stat = peer_cell.get(read)
        out.append(
            {
                "key": key,
                "name": name,
                "icon": atlas.ability_icon(agent, key, name),
                "casts": int(used),
                "perRound": round(int(used) / rounds, 2) if per_round else None,
                "peers": round(float(stat[0]), 2) if stat else None,
            }
        )
    return out


def view(board: dict[str, Any], puuid: str, rated: dict[str, dict[str, Any]]) -> dict[str, Any]:
    """Return a scoreboard as `puuid` saw it: their side, the score from it, and their RR."""
    game = dict(board)
    # An agent or a map newer than valorant-api's list when it was saved is
    # kept as an ID or a codename, which the list may have a name for by now.
    if board.get("map"):
        game["map"] = map_name_from_path(str(board["map"]))
    game["players"] = [
        {
            **p,
            **_ranked(p),
            "agent": agent,
            **_ability_names(p, agent),
            "isSubject": p.get("puuid") == puuid,
        }
        for p in board["players"]
        for agent in (p.get("agent") or _agent(p.get("agentId")),)
    ]
    me = next((p for p in game["players"] if p["isSubject"]), None)
    abilities = _abilities(me, int(board.get("rounds") or 0), game.get("mode"))
    if abilities is not None:
        game["abilities"] = abilities
    mine = me.get("team") if me else None
    teams = board.get("teams") or []
    ours = next((t for t in teams if t["id"] == mine), None)
    theirs = next((t for t in teams if t["id"] != mine), None)
    if len(teams) == 2 and ours and theirs:
        game["score"] = [ours["roundsWon"], theirs["roundsWon"]]
        game["result"] = "Victory" if ours["won"] else "Defeat" if theirs["won"] else "Draw"
    game["yourTeam"] = mine
    rating = rated.get(board["matchId"]) or {}
    game["rrDelta"] = rating.get("delta")
    if rating.get("tier") is not None:
        game["rrAfter"] = rating.get("rr")
        game["tierAfter"] = rating["tier"]
        game["rankAfter"] = rank_from_tier(rating["tier"])["name"]
        game["tierBefore"] = rating.get("tierBefore")
    return game


def _ranked(line: dict[str, Any]) -> dict[str, Any]:
    out: dict[str, Any] = {}
    if line.get("tier"):
        out["rank"] = rank_from_tier(line["tier"])["name"]
    if line.get("peak"):
        out["peakRank"] = rank_from_tier(line["peak"])["name"]
    return out


_NAMES_FAILED = {"at": -RETRY_SECS}
# Which request each player goes in, when the last one with them got no answer.
_APART: dict[str, int] = {}
_REQUESTS = count(1)
# Enough for every player of the most games the window asks for.
_NAME_REQUESTS = 4


def _filled(boards: list[dict[str, Any]], auth: Any = None) -> None:
    """Fill in what older saved scoreboards lack, asking Riot only with `auth`."""
    _yours(boards)
    for board in boards:
        # An ADR of 0 for everybody was saved when Riot listed no damage.
        if not any(p.get("adr") for p in board["players"]):
            for line in board["players"]:
                line["adr"] = None
        _add_ranks(board)
    if auth is not None:
        _add_names(auth, boards)


def _add_ranks(board: dict[str, Any]) -> None:
    """Add the ranks, levels, and agent IDs from the match's details on disk."""
    if all("tier" in p and (p.get("agent") or "agentId" in p) for p in board["players"]):
        return
    md = kept_detail(str(board["matchId"])) or {}
    by = {p.get("subject"): p for p in md.get("players") or [] if isinstance(p, dict)}
    changed = False
    for line in board["players"]:
        riot = by.get(line.get("puuid"))
        if riot is None:
            continue
        if "tier" not in line:
            line["tier"] = int(riot.get("competitiveTier") or 0)
            line["level"] = int(riot.get("accountLevel") or 0) or None
            changed = True
        if not line.get("agent") and "agentId" not in line:
            line["agentId"] = riot.get("characterId")
            changed = True
    if changed:
        _write(board)


def _unnamed(line: dict[str, Any]) -> bool:
    puuid = line.get("puuid")
    return bool(puuid) and line.get("name") == fallback_name(str(puuid))


def _batches(asked: list[str]) -> list[list[str]]:
    """Split the names to ask for into hundreds, which is what Riot answers at a time."""

    def apart(puuid: str) -> int:
        return _APART.get(puuid, 0)

    batches = [
        list(some)
        for _, together in groupby(sorted(asked, key=apart), key=apart)
        for some in batched(together, 100)
    ]
    return batches[:_NAME_REQUESTS]


def _add_names(auth: Any, boards: list[dict[str, Any]]) -> None:
    """Add the Riot IDs that Riot's name service has, which are asked for together."""
    asked = list(
        dict.fromkeys(str(p["puuid"]) for board in boards for p in board["players"] if _unnamed(p))
    )
    found: dict[str, str] = {}
    # Each request waits its whole time limit while the service is out.
    resting = time.monotonic() - _NAMES_FAILED["at"] < RETRY_SECS
    for some in [] if resting else _batches(asked):
        names = riot_names(auth, some)
        if names is None:
            _NAMES_FAILED["at"] = time.monotonic()
            # One ID can be what Riot refuses. Its half fails again and is
            # halved again, until it is alone and everybody else has a name.
            half = len(some) // 2
            for part in (some[:half], some[half:]):
                _APART.update(dict.fromkeys(part, next(_REQUESTS)))
            break
        for puuid in some:
            _APART.pop(puuid, None)
        found.update(names)
    for board in boards:
        named = [p for p in board["players"] if _unnamed(p) and found.get(p["puuid"])]
        for line in named:
            line["name"] = found[line["puuid"]]
        if named:
            _write(board)


# Rank lookups share a small budget with agent select, so History takes only
# what is spare and leaves enough for the next lobby. A peak is kept in its
# game once asked, so the rest fill in over the next few opens.
_PEAKS_LEAVE = 10
_PEAKS_MOST = 14


def _peaks(auth: Any, boards: list[dict[str, Any]]) -> None:
    if BUDGET.held_secs("/mmr/") > 0:
        return
    room = min(_PEAKS_MOST, BUDGET.ranks_spare() - _PEAKS_LEAVE)
    wanted: list[str] = []
    for board in boards:
        for line in board["players"]:
            puuid = line.get("puuid")
            if puuid and "peak" not in line and puuid not in wanted:
                wanted.append(str(puuid))
    wanted = wanted[: max(0, room)]
    if not wanted:
        return
    found = dict(zip(wanted, _POOL.map(lambda p: _peak_of(auth, p), wanted), strict=True))
    for board in boards:
        asked = False
        for line in board["players"]:
            peak = found.get(line.get("puuid"))
            if peak is not None and "peak" not in line:
                line["peak"] = peak
                asked = True
        if asked:
            _write(board)


def _peak_of(auth: Any, puuid: str) -> int | None:
    try:
        # In the background, since the games are ready and a hold can last a minute.
        mmr = auth.pd_get(f"/mmr/v1/players/{puuid}", background=True)
    except requests.RequestException as e:
        LOG.warning("peak lookup for %s failed: %r", puuid[:8], e)
        return None
    if not isinstance(mmr, dict) or "QueueSkills" not in mmr:
        return None
    return int(rank_from_mmr(mmr, "", None)["peak"])


def _count_met(puuid: str, games: list[dict[str, Any]]) -> None:
    try:
        for game in games:
            met = encounter_log.met_elsewhere(
                puuid, str(game.get("matchId")), [str(p.get("puuid")) for p in game["players"]]
            )
            for line in game["players"]:
                line["met"] = met.get(str(line.get("puuid")), 0)
    except Exception as e:
        LOG.warning("counting who the history's players met failed: %r", e)


def _you() -> dict[str, Any]:
    try:
        you = read_json(_YOU, None)
    except OSError as e:
        LOG.warning("%s is in use, so the history goes without your name: %r", _YOU, e)
        return {}
    me = you.get("player") if isinstance(you, dict) else None
    return me if isinstance(me, dict) else {}


def _yours(boards: list[dict[str, Any]]) -> None:
    me = _you()
    if "#" not in str(me.get("name") or ""):
        return
    puuid = str(me.get("puuid") or "")
    for board in boards:
        for line in board["players"]:
            if line.get("puuid") == puuid and line.get("name") == fallback_name(puuid):
                line["name"] = me["name"]
                _write(board)


def _write(board: dict[str, Any]) -> None:
    path = _DIR / f"{board['matchId']}.json"
    write_atomic(str(path), board, prefix=".game-")
    _date(path, board)


def _met(board: dict[str, Any], seen: list[Any] | None) -> bool:
    live = {p.get("puuid"): p for p in seen or [] if isinstance(p, dict)}
    changed = False
    for line in board["players"]:
        them = live.get(line.get("puuid"))
        if not them:
            continue
        name = str(them.get("name") or "")
        if "#" in name and not them.get("nameHidden") and line.get("name") != name:
            line["name"] = name
            changed = True
        peak = them.get("peakRankTier")
        if isinstance(peak, int) and peak and line.get("peak") != peak:
            line["peak"] = peak
            changed = True
    return changed


_USUAL = 20
_USUAL_LEAST = 3
_USUAL_READ = 150


def usual(game: dict[str, Any], boards: list[dict[str, Any]], puuid: str) -> dict[str, Any] | None:
    """Return your averages over the 20 games of `game`'s mode before it, or None under 3."""

    def started(board: dict[str, Any]) -> float:
        at = board.get("startedAt")
        return at if isinstance(at, (int, float)) and not isinstance(at, bool) else 0

    def alike(board: dict[str, Any]) -> bool:
        if board.get("mode") != game.get("mode"):
            return False
        # A custom game can be any mode, and one deathmatch is one long round.
        played_as = board.get("gameMode")
        return game.get("mode") != "Custom" or bool(played_as and played_as == game.get("gameMode"))

    began = started(game)
    earlier = sorted(
        (b for b in boards if alike(b) and 0 < started(b) < began),
        key=started,
        reverse=True,
    )
    lines = [
        p
        for b in earlier
        if isinstance(players := b.get("players"), list)
        for p in players
        if isinstance(p, dict) and p.get("puuid") == puuid
    ][:_USUAL]
    if len(lines) < _USUAL_LEAST:
        return None

    def numbers(key: str) -> list[float]:
        return [
            n
            for line in lines
            if isinstance(n := line.get(key), (int, float)) and not isinstance(n, bool)
        ]

    def mean(key: str) -> float | None:
        had = numbers(key)
        return round(sum(had) / len(had), 1) if had else None

    kills = sum(numbers("kills"))
    deaths = sum(numbers("deaths"))
    return {
        "games": len(lines),
        "kd": round(kills / max(deaths, 1), 2),
        **{key: mean(key) for key in ("acs", "adr", "hsPct", "kast")},
    }


def _newest(count: int, puuid: str | None, *, recount: bool = True) -> list[dict[str, Any]]:
    # Return the newest `count` saved games, only those `puuid` was in when it's given.
    files = sorted(_DIR.glob("*.json"), key=file_time, reverse=True)
    found: list[dict[str, Any]] = []
    for f in files:
        if len(found) >= count:
            break
        try:
            b = read_json(str(f), None)
        except OSError as e:
            LOG.warning("left out %s, which another program has open: %r", f, e)
            continue
        if not isinstance(b, dict) or not b.get("players") or not b.get("matchId"):
            continue
        if recount:
            b = _recounted(b, kept_detail)
        if puuid is None or any(p.get("puuid") == puuid for p in b["players"]):
            found.append(b)
    return found


def keep(auth: Any, match_id: str, seen: list[Any] | None = None, owner: str | None = None) -> None:
    """Save a match's scoreboard as it ends, so History has it with VALORANT closed.

    `seen` is the live board's players, whose names and peaks Riot's match
    details don't carry. With `owner`, everyone's map and score goes into who
    they have met.
    """
    if _ID.match(match_id):
        board = _safely(auth, match_id)
        if board and _met(board, seen):
            _write(board)
        if board and owner:
            try:
                encounter_log.record_games(owner, [view(board, owner, {})])
            except Exception as e:
                LOG.warning("logging match %s's players failed: %r", match_id, e)


def _safely(auth: Any, match_id: str, unsent: list[str] | None = None) -> dict[str, Any] | None:
    try:
        return _board(auth, match_id)
    except (_UnsentError, requests.RequestException) as e:
        LOG.warning("match %s didn't load: %r", match_id, e)
    except Exception:
        LOG.exception("match %s couldn't be read", match_id)
    if unsent is not None:
        unsent.append(match_id)
    return None


def _board(auth: Any, match_id: str) -> dict[str, Any] | None:
    path = _DIR / f"{match_id}.json"
    kept = read_json(str(path), None)
    if isinstance(kept, dict) and kept.get("players"):
        _date(path, kept)
        # In the background, so a page of old games never uses up the
        # requests the next lobby needs. What doesn't come waits for next time.
        details = f"/match-details/v1/matches/{match_id}"
        return _recounted(
            kept, lambda mid: kept_detail(mid) or auth.pd_get(details, background=True)
        )
    md = played(auth, match_id, retries=2)
    if not isinstance(md, dict) or "players" not in md:
        if said_no(md):
            return None
        raise _UnsentError(str(md)[:200])
    board = scoreboard(md)
    if board:
        # Never pruned, at about 3 KB a match, so a year of play is a few MB.
        _write(board)
    return board


def _recounted(kept: dict[str, Any], read: Callable[[str], Any]) -> dict[str, Any]:
    """Return a saved scoreboard counted by today's rules, or as it is without its details."""
    if kept.get("rules") == _RULES:
        return kept
    try:
        md = read(str(kept["matchId"]))
        fresh = scoreboard(md) if isinstance(md, dict) else None
        if not fresh:
            # Riot explicitly said this match is gone, so stop re-asking on every open.
            if said_no(md):
                kept["rules"] = _RULES
                _write(kept)
            return kept
        # The names and the peaks were looked up after the game.
        had = {p.get("puuid"): p for p in kept["players"]}
        for line in fresh["players"]:
            was = had.get(line["puuid"]) or {}
            if "#" in str(was.get("name") or ""):
                line["name"] = was["name"]
            if "peak" in was:
                line["peak"] = was["peak"]
    except Exception as e:
        LOG.warning("counting saved match %s again failed: %r", kept.get("matchId"), e)
        return kept
    _write(fresh)
    return fresh


def _date(path: Path, board: dict[str, Any]) -> None:
    try:
        began = float(board.get("startedAt") or 0) / 1000
        if began > 0:
            os.utime(path, (began, began))
    except (OSError, TypeError, ValueError, OverflowError) as e:
        LOG.warning("couldn't date %s by its game: %r", path.name, e)


def _just_played(began: Any) -> bool:
    # Riot can list a match before it has the details, and may say that there
    # is no such match until then.
    return isinstance(began, (int, float)) and abs(time.time() - began / 1000) < 2 * 3600


def _refresh_rr(auth: Any) -> None:
    try:
        history.refresh(auth)
    except Exception as e:
        LOG.warning("rr refresh for the history screen failed: %r", e)


def _fill_peaks(auth: Any, boards: list[dict[str, Any]]) -> None:
    if not _PEAKS_LOCK.acquire(blocking=False):
        return
    try:
        _peaks(auth, boards)
    except Exception as e:
        LOG.warning("filling in the history's peaks failed: %r", e)
    finally:
        _PEAKS_LOCK.release()


def recent(auth: Any, puuid: str, count: int, *, wait_peaks: bool = True) -> dict[str, Any]:
    """Your newest `count` matches, newest first. `partial` says some of `asked` didn't come."""
    count = max(1, min(MOST, count))
    # Overlap RR backfill with match listing and detail fetches.
    rr_task = _POOL.submit(_refresh_rr, auth)
    listed, throttled = _listed(auth, puuid, count)
    listed = [(i, began) for i, began in listed if _ID.match(i)]
    unsent: list[str] = []
    boards = list(_POOL.map(lambda row: _safely(auth, row[0], unsent), listed))
    coming = any(
        board is None and _just_played(began)
        for (_, began), board in zip(listed, boards, strict=True)
    )
    found = [b for b in boards if b]
    if unsent and not found:
        msg = "none of the games came"
        raise _UnsentError(msg)
    try:
        _filled(found, auth)
    except Exception as e:
        LOG.warning("filling in the history's names and ranks failed: %r", e)
    if wait_peaks:
        try:
            _peaks(auth, found)
        except Exception as e:
            LOG.warning("filling in the history's peaks failed: %r", e)
    rr_task.result()
    rated = history.outcomes(puuid)
    games = [view(b, puuid, rated) for b in found]
    if not wait_peaks:
        copies = [{**b, "players": [dict(p) for p in b["players"]]} for b in found]
        threading.Thread(
            target=_fill_peaks, args=(auth, copies), daemon=True, name="past-games-peaks"
        ).start()
    kept = _newest(_USUAL_READ, puuid, recount=False)
    for game in games:
        game["usual"] = usual(game, kept, puuid)
    try:
        encounter_log.record_games(puuid, games)
    except Exception as e:
        LOG.warning("logging the history's players failed: %r", e)
    _count_met(puuid, games)
    # With the list itself cut short, how many there are isn't known.
    out: dict[str, Any] = {
        "puuid": puuid,
        "games": games,
        "asked": count if throttled else len(listed),
    }
    if throttled or unsent or coming:
        out["partial"] = True
    return out


def saved(puuid: str | None, count: int) -> dict[str, Any] | None:
    """Your newest `count` games from the disk cache, for when Riot can't be asked."""
    count = max(1, min(MOST, count))
    puuid = puuid or str(_you().get("puuid") or "") or None
    boards = _newest(max(count * 3, _USUAL_READ), puuid, recount=False)
    if not puuid:
        seen: dict[str, int] = {}
        for board in boards:
            for player in board["players"]:
                seen[player.get("puuid")] = seen.get(player.get("puuid"), 0) + 1
        puuid = max(seen, key=lambda p: seen[p]) if seen else None
    mine = [b for b in boards if any(p.get("puuid") == puuid for p in b["players"])]
    if not puuid or not mine:
        return None
    mine.sort(key=lambda b: b.get("startedAt") or 0, reverse=True)
    mine = [_recounted(b, kept_detail) for b in mine[:count]]
    try:
        _filled(mine)
    except Exception as e:
        LOG.warning("filling in the saved games' ranks failed: %r", e)
    rated = history.outcomes(puuid)
    newest = mine[0]
    ended = ((newest.get("startedAt") or 0) + (newest.get("lengthMs") or 0)) / 1000
    games = [view(b, puuid, rated) for b in mine]
    _count_met(puuid, games)
    for game in games:
        game["usual"] = usual(game, boards, puuid)
    return {"puuid": puuid, "games": games, "asked": count, "savedAt": ended or None}


@contextlib.contextmanager
def _folder(met: Any) -> Iterator[Path]:
    """Keep saved games in a folder of their own, with `met` in the place of who was met."""
    import tempfile
    from unittest import mock

    with (
        tempfile.TemporaryDirectory() as tmp,
        mock.patch.object(history, "refresh"),
        mock.patch.object(history, "outcomes", return_value={}),
        mock.patch.object(encounter_log, "record_games"),
        mock.patch.object(BUDGET, "ranks_spare", return_value=24),
        mock.patch.object(BUDGET, "held_secs", return_value=0.0),
        mock.patch.object(encounter_log, "met_elsewhere", side_effect=met),
        mock.patch(f"{__name__}._DIR", Path(tmp)),
        mock.patch(f"{__name__}._YOU", str(Path(tmp) / "you.json")),
    ):
        yield Path(tmp)


def _match_of(match_id: str, *, blue_won: bool) -> dict[str, Any]:
    def player(sub: str, team: str, kills: int) -> dict[str, Any]:
        return {
            "subject": sub,
            "teamId": team,
            "gameName": "Me" if sub == "me" else "",
            "tagLine": "1",
            "characterId": "",
            "stats": {
                "kills": kills,
                "deaths": 2,
                "assists": 1,
                "score": kills * 200,
                "abilityCasts": {
                    "grenadeCasts": 1,
                    "ability1Casts": 2,
                    "ability2Casts": 3,
                    "ultimateCasts": 0,
                },
            },
        }

    hit = {"receiver": "them", "damage": 150, "headshots": 1, "bodyshots": 3, "legshots": 0}
    return {
        "matchInfo": {
            "matchId": match_id,
            "mapId": "",
            "queueID": "competitive",
            "gameStartMillis": 1_700_000_000_000 + int(match_id[-1]) * 1000,
        },
        "players": [player("me", "Blue", 4), player("them", "Red", 2)],
        "teams": [
            {"teamId": "Blue", "roundsWon": 2 if blue_won else 1, "won": blue_won},
            {"teamId": "Red", "roundsWon": 1 if blue_won else 2, "won": not blue_won},
        ],
        "roundResults": [{"playerStats": [{"subject": "me", "damage": [hit]}, {"subject": "them"}]}]
        * 2,
    }


def _check_scoreboard() -> None:
    board = present(scoreboard(_match_of("00000000-0000-0000-0000-000000000001", blue_won=True)))
    me = next(p for p in board["players"] if p["puuid"] == "me")
    check((me["name"], me["acs"], me["hsPct"], me["adr"]) == ("Me#1", 400, 25, 150), me)
    check(me["casts"] == [1, 2, 3, 0], me)
    check(_casts({"grenadeCasts": -1, "ability1Casts": -1}) is None, "negative casts are absent")
    check(_casts({"grenadeCasts": True, "ability1Casts": False}) is None, "bool casts are absent")
    dm = _match_of("00000000-0000-0000-0000-000000000007", blue_won=True)
    dm["matchInfo"]["queueID"] = "deathmatch"
    dm_board = present(scoreboard(dm))
    check(all(p["casts"] is None for p in dm_board["players"]), "deathmatch disables abilities")

    points = _match_of("00000000-0000-0000-0000-000000000005", blue_won=True)
    points["matchInfo"]["queueID"] = "hurm"
    points["players"].reverse()
    points["teams"][0]["numPoints"], points["teams"][1]["numPoints"] = 100, 87
    brawl = view(present(scoreboard(points)), "me", {})
    top = brawl["players"][0]
    check(brawl["score"] == [100, 87] and top["puuid"] == "me", brawl)
    check([top[k] for k in ("acs", "adr", "kast", "firstBloods")] == [None] * 4, top)
    for queue in ("skirmish2v2", "abilitydraftarena"):
        points["matchInfo"]["queueID"] = queue
        top = present(scoreboard(points))["players"][0]
        figures = [top[k] for k in ("acs", "adr", "kast", "firstBloods")]
        check(None not in figures, (queue, figures))

    torn = _match_of("00000000-0000-0000-0000-000000000006", blue_won=True)
    torn["roundResults"][0]["playerStats"].insert(0, None)
    check(bool(scoreboard(slim(torn))), "an empty row in a round")

    # Afk all game, or in no kill's snapshot, makes every round uneven.
    away = _match_of("00000000-0000-0000-0000-000000000004", blue_won=True)
    for rnd in away["roundResults"]:
        rnd["playerStats"] = [
            {**ps, "wasAfk": ps["subject"] == "them"} for ps in rnd["playerStats"]
        ]
    lopsided = present(scoreboard(away))["players"]
    check(next(p for p in lopsided if p["puuid"] == "me")["hsPct"] == 25, lopsided)


def _check_view() -> None:
    board = present(scoreboard(_match_of("00000000-0000-0000-0000-000000000001", blue_won=True)))
    rated = {"00000000-0000-0000-0000-000000000001": {"delta": -15, "tier": 13, "rr": 90}}
    rated["00000000-0000-0000-0000-000000000001"]["tierBefore"] = 14
    seen = view(board, "them", rated)
    check((seen["score"], seen["result"], seen["rrDelta"]) == ([1, 2], "Defeat", -15), seen)
    check(
        [(a["key"], a["casts"], a["perRound"]) for a in seen["abilities"]]
        == [("C", 1, 0.5), ("Q", 2, 1.0), ("E", 3, 1.5), ("X", 0, 0.0)],
        seen["abilities"],
    )
    no_casts = {
        **board,
        "players": [{k: v for k, v in p.items() if k != "casts"} for p in board["players"]],
    }
    check("abilities" not in view(no_casts, "them", {}), "absent casts omit abilities")
    ranked_board = {
        **board,
        "players": [{**p, "agent": "Brimstone", "tier": 16} for p in board["players"]],
    }
    ranked_seen = view(ranked_board, "me", {})
    check(all(a["peers"] is not None for a in ranked_seen["abilities"]), ranked_seen["abilities"])
    swift = view({**ranked_board, "mode": "Swiftplay"}, "me", {})
    check(all(a["peers"] is None for a in swift["abilities"]), "non-comp omits peer averages")
    check(all(a["peers"] is None for a in seen["abilities"]), "tier 0 placement omits peers")
    check((seen["rankAfter"], seen["tierBefore"], seen["rrAfter"]) == ("Gold 2", 14, 90), seen)
    check(all("rank" not in p for p in seen["players"]), "no rank where Riot gave tier 0")
    live = [{"puuid": "them", "name": "Them#NA1", "peakRankTier": 18}]
    named = {**board, "players": [dict(p) for p in board["players"]]}
    check(_met(named, live), "the live board's names and peaks are taken")
    them = next(p for p in named["players"] if p["puuid"] == "them")
    check((them["name"], them["peak"]) == ("Them#NA1", 18), them)
    hidden = [{"puuid": "them", "name": "Jett", "nameHidden": True}]
    check(not _met(named, hidden), "a hidden name is never written over a real one")


_IDS = [f"00000000-0000-0000-0000-00000000000{n}" for n in (1, 2)] + ["../../evil"]


class _Riot:
    """A Riot with one game that loads and one that is held back."""

    def __init__(self) -> None:
        """Start with both games long over."""
        self.calls: list[str] = []
        self.began: float = 1_700_000_000_000

    def pd_get(self, path: str, **_options: bool) -> dict[str, Any]:
        """Answer for the match history and the two games."""
        self.calls.append(path)
        if path.startswith("/match-history"):
            return {"History": [{"MatchID": i, "GameStartTime": self.began} for i in _IDS]}
        if path.startswith("/mmr/"):
            acts = {"act": {"WinsByTier": {"16": 1}}}
            return {"QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": acts}}}
        if path.endswith("0002"):
            return {"status": 429}
        return _match_of(path.rsplit("/", 1)[-1], blue_won=False)

    def pd_put(self, _path: str, who: list[str], **_options: bool) -> list[dict[str, str]]:
        """Answer with a name for everybody."""
        return [{"Subject": puuid, "GameName": puuid, "TagLine": "NA1"} for puuid in who]

    def answering(self, second: Any) -> Any:
        """Return this Riot with another answer for the second game."""
        from types import SimpleNamespace

        def answer(path: str, **k: bool) -> Any:
            if not path.endswith("0002"):
                return self.pd_get(path, **k)
            if isinstance(second, Exception):
                raise second
            return second

        return SimpleNamespace(pd_get=answer, pd_put=self.pd_put)


def _check_recent(tmp: Path) -> None:
    auth = _Riot()
    first = recent(auth, "me", 10)
    check([g["matchId"] for g in first["games"]] == [_IDS[0]] and first["partial"], first)
    them = next(p for p in first["games"][0]["players"] if p["puuid"] == "them")
    check((them["name"], them.get("peakRank")) == ("them#NA1", "Platinum 2"), them)
    check(first["asked"] == 2 and "met" not in first["games"][0]["players"][0], first)
    check(not any("evil" in c for c in auth.calls), auth.calls)
    auth.calls.clear()
    again = recent(auth, "me", 10)
    details = [c for c in auth.calls if c.startswith("/match-details")]
    check(details == [f"/match-details/v1/matches/{_IDS[1]}"], details)
    check(again["games"][0]["result"] == "Defeat")
    dated = (Path(tmp) / f"{_IDS[0]}.json").stat().st_mtime
    check(dated == 1_700_000_001, dated)

    gone = auth.answering({"httpStatus": 404})
    check("partial" not in recent(gone, "me", 10), "a missing game isn't one held back")
    auth.began = time.time() * 1000 - 3_000_000
    check(recent(gone, "me", 10).get("partial"), "a game from just now went unsaid")
    auth.began = 1_700_000_000_000
    for failed in (requests.Timeout("slow"), {"httpStatus": 503}, {}):
        check(recent(auth.answering(failed), "me", 10).get("partial"), f"{failed!r} went unsaid")


def _check_recounted(tmp: Path) -> None:
    from types import SimpleNamespace
    from unittest import mock

    auth = _Riot()
    recent(auth, "me", 10)
    saved_as = Path(tmp) / f"{_IDS[0]}.json"
    older = {**read_json(str(saved_as), {}), "rules": 1}
    older["players"] = [{**p, "acs": 1, "peak": 21, "name": "Found#1"} for p in older["players"]]
    write_atomic(str(saved_as), older, prefix=".game-")
    limits = SimpleNamespace(pd_get=lambda _path, **_: {"status": 429})
    check(present(_board(limits, _IDS[0]))["players"][0]["acs"] == 1, "the saved one was lost")
    with mock.patch(f"{__name__}.kept_detail", return_value=_match_of(_IDS[0], blue_won=False)):
        (counted,) = _newest(5, "me")
    check(counted == read_json(str(saved_as), None) and counted["rules"] == _RULES, counted)
    mine_now = next(p for p in counted["players"] if p["puuid"] == "me")
    check((mine_now["acs"], mine_now["peak"], mine_now["name"]) == (400, 21, "Found#1"))
    write_atomic(str(saved_as), older, prefix=".game-")
    gone = SimpleNamespace(pd_get=lambda _path, **_: {"httpStatus": 404})
    check(present(_board(gone, _IDS[0]))["rules"] == _RULES, "404 stops re-asking forever")
    write_atomic(str(saved_as), older, prefix=".game-")
    check(present(_board(auth, _IDS[0]))["rules"] == _RULES, "Riot has it still")

    def held(path: str, default: Any) -> Any:
        if path == str(saved_as):
            raise OSError(path)
        return read_json(path, default)

    with mock.patch(f"{__name__}.read_json", side_effect=held):
        check(_newest(5, "me") == [], "one held file stopped every saved game")
        unsent: list[str] = []
        before = saved_as.read_bytes()
        check(_safely(auth, _IDS[0], unsent) is None and unsent, "a held game went unsaid")
        check(saved_as.read_bytes() == before, "a game that can't be read was saved over")


def _check_refused(tmp: Path) -> None:
    from types import SimpleNamespace
    from unittest import mock

    pd_get = _Riot().pd_get
    for refused in ("/match-history", "/match-details"):
        limited = SimpleNamespace(
            pd_get=lambda path, refused=refused, **k: (
                {"status": 429} if path.startswith(refused) else pd_get(path, **k)
            )
        )
        (Path(tmp) / f"{_IDS[0]}.json").unlink(missing_ok=True)
        asked_of = mock.patch(
            f"{__name__}.played",
            side_effect=lambda riot, i, **_: riot.pd_get(f"/match-details/v1/matches/{i}"),
        )
        with asked_of:
            try:
                recent(limited, "me", 10)
            except _UnsentError:
                continue
        raise AssertionError(refused)


def _check_saved(tmp: Path) -> None:
    from unittest import mock

    check(saved("me", 5) is None, "nothing saved yet")
    mine_unnamed: dict[str, Any] = {
        "matchId": "w",
        "players": [{"puuid": "me", "name": fallback_name("me")}],
    }
    _filled([mine_unnamed])
    check(mine_unnamed["players"][0]["name"] == fallback_name("me"), "no you.json yet")
    write_atomic(_YOU, {"player": {"puuid": "me", "name": "Me#NA1"}}, prefix=".you-")
    _filled([mine_unnamed])
    check(mine_unnamed["players"][0]["name"] == "Me#NA1", "your own name, offline")
    (Path(tmp) / "w.json").unlink()

    def game(mid: str, at: int, *who: str) -> None:
        board = {
            "matchId": mid,
            "startedAt": at,
            "lengthMs": 1000,
            "teams": [],
            "players": [{"puuid": p, "team": "Blue"} for p in who],
        }
        write_atomic(str(Path(tmp) / f"{mid}.json"), board, prefix=".game-")

    game("old", 1000, "me", "a")
    game("new", 5000, "me", "b")
    game("theirs", 9000, "c")
    mine = saved("me", 5)
    check(mine is not None and [g["matchId"] for g in mine["games"]] == ["new", "old"], mine)
    check(mine is not None and mine["savedAt"] == 6.0, mine)
    check(saved("someone else", 5) is None, "not another account's")
    with mock.patch(f"{__name__}._USUAL_READ", 1):
        check([b["matchId"] for b in _newest(1, "me")] == ["new"], "their newer game hid yours")
    game("duo", 6000, "a", "me")
    game("alone", 7000, "a")
    whose = present(saved(None, 5))["games"][0]["players"]
    check([p["puuid"] for p in whose if p["isSubject"]] == ["me"], "your duo was taken for you")
    Path(_YOU).unlink()
    check(present(saved(None, 5))["games"][0]["matchId"] == "alone", "the best guess is left")


def _check_new_names() -> None:
    from unittest import mock

    fresh = _match_of("00000000-0000-0000-0000-000000000003", blue_won=True)
    fresh["players"][0]["characterId"] = "0000aaaa-1111-2222-3333-444455556666"
    fresh["matchInfo"]["mapId"] = "/Game/Maps/Newcode/Newcode"
    with mock.patch("valapi.get", return_value=[]):
        early = present(scoreboard(fresh))
    check((early["map"], early["players"][0]["agent"]) == ("Newcode", None), early)
    listed = {"mapUrl": "/Game/Maps/Newcode/Newcode", "displayName": "New Map"}
    with (
        mock.patch("valapi.get", return_value=[listed]),
        mock.patch(f"{__name__}.resolve_agent", return_value={"name": "Newcomer"}),
    ):
        named_since = view(early, "me", {})
    check(named_since["map"] == "New Map", named_since)
    check(named_since["players"][0]["agent"] == "Newcomer", named_since)


def _check_names() -> None:
    from types import SimpleNamespace
    from unittest import mock

    unnamed: dict[str, Any] = {
        "matchId": "x",
        "players": [{"puuid": "zz", "name": fallback_name("zz")}],
    }
    elsewhere = {**unnamed, "matchId": "x2", "players": [dict(unnamed["players"][0])]}
    asked: list[list[str]] = []

    def pd_put(_path: str, who: list[str], **_options: bool) -> list[dict[str, str]]:
        asked.append(who)
        return [{"Subject": "zz", "GameName": "Zed", "TagLine": "EUW"}]

    _NAMES_FAILED["at"] = -RETRY_SECS
    nameless = [{"Subject": "zz", "GameName": "", "TagLine": ""}]
    _filled([unnamed], SimpleNamespace(pd_put=lambda *_, **__: nameless))
    check(unnamed["players"][0]["name"] == fallback_name("zz"), "a blank name was filled in")

    _filled([unnamed, elsewhere], SimpleNamespace(pd_put=pd_put))
    check(unnamed["players"][0]["name"] == "Zed#EUW", unnamed)
    check(elsewhere["players"][0]["name"] == "Zed#EUW", "only one of their games was named")
    _filled([unnamed], SimpleNamespace(pd_put=pd_put))
    check(asked == [["zz"]], "a name once found is never asked for again")
    many = [{"puuid": f"q{n}", "name": fallback_name(f"q{n}")} for n in range(150)]
    crowded: dict[str, Any] = {"matchId": "q", "players": many}
    with mock.patch(f"{__name__}.riot_names", return_value=None) as service:
        _filled([crowded], SimpleNamespace())
        _filled([crowded], SimpleNamespace())
    check(service.call_count == 1, "a name service that is out was asked again")

    def loads(times: int, answer: Callable[[Any, list[str]], dict[str, str] | None]) -> list[int]:
        """Open History this often, and return how many requests each one sent."""
        sent = []
        for _ in range(times):
            _NAMES_FAILED["at"] = -RETRY_SECS
            with mock.patch(f"{__name__}.riot_names", side_effect=answer) as service:
                _filled([crowded], SimpleNamespace())
            sent.append(service.call_count)
        return sent

    def refuses(_auth: Any, who: list[str]) -> dict[str, str] | None:
        return None if "q7" in who else {puuid: f"{puuid}#1" for puuid in who}

    _APART.clear()
    sent = loads(10, refuses)
    left = [p["puuid"] for p in many if p["name"] == fallback_name(p["puuid"])]
    check(left == ["q7"], f"one refused ID kept others unnamed: {left}")
    check(max(sent) <= 3 and sent[-1] == 1, sent)

    many.clear()
    for game in range(5):
        new = [f"b{game}{n}" for n in range(4)]
        many += [{"puuid": puuid, "name": fallback_name(puuid)} for puuid in new]
        loads(1, lambda *_: None)
    sent = loads(5, lambda *_: {})
    check(max(sent) <= _NAME_REQUESTS, f"an outage left a crowd of requests: {sent}")
    check(loads(1, lambda *_: {}) == [1], "an answered player kept a request of their own")
    _NAMES_FAILED["at"] = -RETRY_SECS
    with mock.patch(f"{__name__}.read_json", side_effect=OSError("held")):
        check(_you() == {}, "a held you.json stopped the saved games")


def _check_peaks() -> None:
    from types import SimpleNamespace
    from unittest import mock

    acts = {"act": {"WinsByTier": {"12": 3, "16": 1}}}
    ranked: dict[str, Any] = {"QueueSkills": {"competitive": {"SeasonalInfoBySeasonID": acts}}}
    looked: list[str] = []

    def rank_get(path: str, *, background: bool) -> dict[str, Any]:
        check(background, "a peak lookup could wait out a hold")
        looked.append(path)
        return ranked if "/zz" in path else {"QueueSkills": {}}

    peakless: dict[str, Any] = {"matchId": "y", "players": [{"puuid": "zz"}, {"puuid": "yy"}]}
    with (
        mock.patch.object(BUDGET, "ranks_spare", return_value=24),
        mock.patch.object(BUDGET, "held_secs", return_value=0.0),
    ):
        _peaks(SimpleNamespace(pd_get=rank_get), [peakless])
        check([p.get("peak") for p in peakless["players"]] == [16, 0], peakless)
        _peaks(SimpleNamespace(pd_get=rank_get), [peakless])
        check(len(looked) == 2, "a peak once asked is never asked for again")
    with mock.patch.object(BUDGET, "ranks_spare", return_value=_PEAKS_LEAVE):
        _peaks(SimpleNamespace(pd_get=rank_get), [{"matchId": "z", "players": [{"puuid": "x"}]}])
        check(len(looked) == 2, "the next lobby's lookups are left alone")


def _check_usual() -> None:
    def past(at: int, mode: str, kills: int, acs: int) -> dict[str, Any]:
        line = {"puuid": "me", "kills": kills, "deaths": 10, "acs": acs, "adr": None}
        return {"matchId": str(at), "startedAt": at, "mode": mode, "players": [line]}

    games = [past(n, "Competitive", 10 + n, 200 + 10 * n) for n in range(1, 6)]
    games.append(past(3, "Swiftplay", 40, 900))
    against = present(usual(games[3], games, "me"))
    check((against["games"], against["kd"], against["acs"]) == (3, 1.2, 220.0), against)
    check(against["adr"] is None, "a figure nobody has is left out")
    check(usual(games[2], games, "me") is None, "two games aren't an average")
    broken: list[dict[str, Any]] = [
        {"startedAt": "yesterday", "mode": "Competitive", "players": [{"puuid": "me"}]},
        {"startedAt": 2, "mode": "Competitive", "players": None},
        {"startedAt": 2, "mode": "Competitive", "players": ["me", 7]},
    ]
    check(usual(games[3], games + broken, "me") == against, "broken saved games are passed over")
    customs = [
        {**past(n, "Custom", 10, acs), "gameMode": "Deathmatch"}
        for n, acs in enumerate((4400, 4400, 4400), 1)
    ]
    unsaid = [past(n, "Custom", 10, 300) for n in range(4, 8)]
    bomb = [{**past(n, "Custom", 10, 220), "gameMode": "Bomb"} for n in range(8, 12)]
    of_bomb = present(usual(bomb[3], customs + unsaid + bomb, "me"))
    check((of_bomb["games"], of_bomb["acs"]) == (3, 220.0), of_bomb)
    check(usual(unsaid[3], customs + unsaid + bomb, "me") is None, "a custom of no known mode")


def _check_no_damage() -> None:
    old: dict[str, Any] = {
        "matchId": "o",
        "players": [{"puuid": "x", "tier": 0, "agent": "Jett", "adr": 0}],
    }
    _filled([old])
    check(old["players"][0]["adr"] is None, "no damage listed is not zero damage")


def _self_check() -> None:
    from unittest import mock

    mock.patch("valapi.get", return_value=None).start()
    _check_scoreboard()
    _check_view()
    _check_usual()
    for wants_folder in (_check_recent, _check_recounted, _check_refused):
        with _folder(OSError("damaged")) as tmp:
            wants_folder(tmp)
    with _folder(lambda *_: {}) as tmp:
        _check_saved(tmp)
        _check_new_names()
        _check_names()
        _check_peaks()
        _check_no_damage()
    mock.patch.stopall()
    print("past_games self-check OK (scoreboard, your side, disk cache, throttling, saved)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
