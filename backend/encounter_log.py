# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Everyone you have played with or against, and how those games went."""

from __future__ import annotations

import json
import sqlite3
import threading
import time
import uuid
import zlib
from pathlib import Path
from typing import Any

from career import STANDARD_QUEUES
from common import data_path, read_json
from common.check import check, present

_PATH = data_path("encounters.db")
# Where the log lived before it moved into SQLite. Read once, then removed.
_OLD = data_path("encounters.json")
# Riot's three words for how a match ended, and the counter each one feeds.
# A timeline entry stores the word in lowercase, though backfilled entries
# already on disk may say win or loss, so anything reading them takes both.
_OUTCOMES = {"victory": "wins", "defeat": "losses", "draw": "draws"}
_PROFILE_FIELDS = (
    "name",
    "rank",
    "peakRank",
    "rankTier",
    "peakTier",
    "rankIcon",
    "rankColor",
    "kd",
    "winRate",
    "level",
)

_ROSTER_LIMIT = 200


def _counts(mode: Any) -> bool:
    """Return whether a game in this mode counts toward who you have met.

    Only matchmade 5v5 games do. A custom, a deathmatch or a skirmish says
    nothing about who you keep running into.
    """
    return str(mode or "").lower() in STANDARD_QUEUES


_ROSTER_MIN = 4
# Everybody is kept until the log passes this, then whoever was seen longest
# ago goes first. A player met once takes about 420 bytes on disk.
_CAP = 50 * 1024 * 1024
_TIMELINE = 40
_LOCK = threading.RLock()
_DB: dict[str, sqlite3.Connection] = {}


def _open() -> sqlite3.Connection:
    conn = sqlite3.connect(_PATH, check_same_thread=False)
    conn.executescript(
        "CREATE TABLE IF NOT EXISTS owners (id INTEGER PRIMARY KEY, puuid TEXT UNIQUE NOT NULL);"
        "CREATE TABLE IF NOT EXISTS players ("
        " owner INTEGER NOT NULL, puuid NOT NULL, seen INTEGER NOT NULL,"
        " mates INTEGER NOT NULL, entry BLOB NOT NULL, PRIMARY KEY (owner, puuid));"
        "CREATE INDEX IF NOT EXISTS players_seen ON players (seen);"
        "CREATE TABLE IF NOT EXISTS rosters (owner TEXT PRIMARY KEY, list TEXT NOT NULL);"
    )
    return conn


def _db() -> sqlite3.Connection:
    conn = _DB.get(_PATH)
    if conn is not None:
        return conn
    Path(_PATH).parent.mkdir(parents=True, exist_ok=True)
    try:
        conn = _open()
    except sqlite3.DatabaseError:
        # A broken file is set aside instead of deleted, like the JSON stores.
        Path(_PATH).replace(f"{_PATH}.unreadable-{int(time.time())}")
        conn = _open()
    _DB.clear()
    _DB[_PATH] = conn
    _bring_over(conn)
    return conn


def _bring_over(conn: sqlite3.Connection) -> None:
    raw = read_json(_OLD, None)
    if not isinstance(raw, dict) or not isinstance(raw.get("accounts"), dict):
        return
    with conn:
        for owner, account in raw["accounts"].items():
            if not isinstance(account, dict):
                continue
            for entry in (account.get("players") or {}).values():
                if isinstance(entry, dict) and entry.get("puuid"):
                    _put(str(owner), entry)
            if isinstance(account.get("rosters"), list):
                _set_rosters(str(owner), account["rosters"])
    Path(_OLD).unlink(missing_ok=True)


def _key(puuid: str) -> bytes | str:
    """Return a Riot ID as its 16 bytes, which halves the key, or as it is if it isn't one."""
    try:
        parsed = uuid.UUID(puuid)
    except ValueError:
        return puuid
    return parsed.bytes if str(parsed) == puuid else puuid


def _unkey(key: bytes | str) -> str:
    return str(uuid.UUID(bytes=key)) if isinstance(key, bytes) else key


def _owner(owner: str) -> int:
    conn = _db()
    conn.execute("INSERT OR IGNORE INTO owners (puuid) VALUES (?)", (owner,))
    return int(conn.execute("SELECT id FROM owners WHERE puuid = ?", (owner,)).fetchone()[0])


def _get(owner: str, puuid: str) -> dict[str, Any] | None:
    row = (
        _db()
        .execute(
            "SELECT entry FROM players WHERE owner = ? AND puuid = ?", (_owner(owner), _key(puuid))
        )
        .fetchone()
    )
    return _decode(row[0], puuid) if row else None


def _decode(blob: bytes, puuid: str) -> dict[str, Any] | None:
    try:
        entry = json.loads(zlib.decompress(blob))
    except (ValueError, zlib.error):
        return None
    return {"puuid": puuid, **entry} if isinstance(entry, dict) else None


def _put(owner: str, entry: dict[str, Any]) -> None:
    # The key already holds the ID, so the entry is kept without it.
    kept = {k: v for k, v in entry.items() if k != "puuid"}
    _db().execute(
        "INSERT OR REPLACE INTO players VALUES (?, ?, ?, ?, ?)",
        (
            _owner(owner),
            _key(str(entry["puuid"])),
            int(entry.get("lastSeen") or 0),
            int(entry.get("withCount") or 0),
            zlib.compress(json.dumps(kept, ensure_ascii=False, separators=(",", ":")).encode()),
        ),
    )


def _rosters(owner: str) -> list[dict[str, Any]]:
    row = _db().execute("SELECT list FROM rosters WHERE owner = ?", (owner,)).fetchone()
    try:
        found = json.loads(row[0]) if row else []
    except ValueError:
        return []
    return [r for r in found if isinstance(r, dict)] if isinstance(found, list) else []


def _set_rosters(owner: str, rosters: list[dict[str, Any]]) -> None:
    _db().execute(
        "INSERT OR REPLACE INTO rosters VALUES (?, ?)",
        (owner, json.dumps(rosters[-_ROSTER_LIMIT:], separators=(",", ":"))),
    )


def _used() -> int:
    conn = _db()
    pages = conn.execute("PRAGMA page_count").fetchone()[0]
    free = conn.execute("PRAGMA freelist_count").fetchone()[0]
    return int((pages - free) * conn.execute("PRAGMA page_size").fetchone()[0])


def _trim() -> None:
    """Drop the players seen longest ago, a twentieth at a time, until under the cap."""
    while _used() > _CAP:
        conn = _db()
        count = conn.execute("SELECT COUNT(*) FROM players").fetchone()[0]
        if not count:
            return
        with conn:
            conn.execute(
                "DELETE FROM players WHERE rowid IN"
                " (SELECT rowid FROM players ORDER BY seen LIMIT ?)",
                (max(1, count // 20),),
            )


def size() -> int:
    """Return how many bytes the log takes on disk."""
    with _LOCK:
        _db()
        return Path(_PATH).stat().st_size


def clear() -> None:
    """Forget everybody you have met, for every account on this PC."""
    with _LOCK:
        conn = _db()
        with conn:
            conn.execute("DELETE FROM players")
            conn.execute("DELETE FROM rosters")
            conn.execute("DELETE FROM owners")
        conn.execute("VACUUM")


def _blank_entry(puuid: str) -> dict[str, Any]:
    return {
        "puuid": puuid,
        "name": None,
        "withCount": 0,
        "againstCount": 0,
        "winsWith": 0,
        "lossesWith": 0,
        "winsAgainst": 0,
        "lossesAgainst": 0,
        "lastSeen": 0,
        "agents": [],
    }


def _moment(entry: dict[str, Any], match_id: str, **fields: Any) -> None:
    """Add what is known about one shared game to the entry's timeline."""
    known = {k: v for k, v in fields.items() if v is not None}
    timeline = [t for t in entry.get("timeline") or [] if isinstance(t, dict)]
    same = next((t for t in timeline if t.get("matchId") == match_id), None)
    if same is None:
        timeline.append({"matchId": match_id, "at": int(time.time()), **known})
    else:
        same.update(known)
    entry["timeline"] = sorted(timeline, key=lambda t: t.get("at") or 0)[-_TIMELINE:]


def _record_roster(owner: str, match_id: str, board: dict[str, Any], now: int) -> bool:
    rosters = _rosters(owner)
    if any(r.get("matchId") == match_id for r in rosters):
        return False
    teams = {
        p["puuid"]: p["team"]
        for p in board.get("players") or []
        if isinstance(p, dict) and p.get("puuid") and p.get("team")
    }
    if len(teams) < _ROSTER_MIN:
        return False
    if len(set(teams.values())) < 2:
        return False
    _set_rosters(owner, [*rosters, {"matchId": match_id, "at": now, "teams": teams}])
    return True


def rosters_for(owner: str | None) -> list[dict[str, Any]]:
    """Return the stored lobbies, newest last."""
    if not owner:
        return []
    with _LOCK:
        return _rosters(str(owner))


_REGULAR_OVER = 3
_MONTH = 30 * 86400


def regulars(owner: str | None, now: float | None = None) -> set[str]:
    """Return who `owner` keeps meeting: over three lobbies in a month, the last within one."""
    if not owner:
        return set()
    now = time.time() if now is None else now
    met: dict[str, list[float]] = {}
    with _LOCK:
        for roster in _rosters(str(owner)):
            for puuid in roster.get("teams") or {}:
                met.setdefault(puuid, []).append(float(roster.get("at") or 0))
    met.pop(str(owner), None)
    return {
        puuid
        for puuid, times in met.items()
        if now - max(times) <= _MONTH
        and any(
            later - first <= _MONTH
            for first, later in zip(sorted(times), sorted(times)[_REGULAR_OVER:], strict=False)
        )
    }


_SAVED = {"at": 0}
_SEEN_EVERY = 60


def _others(board: Any) -> tuple[str, str, Any, list[dict[str, Any]]] | None:
    if not isinstance(board, dict) or board.get("source") != "local":
        return None
    owner, match_id, listed = board.get("selfPuuid"), board.get("matchId"), board.get("players")
    if not owner or not match_id or not isinstance(listed, list):
        return None
    others = [p for p in listed if isinstance(p, dict) and p.get("puuid") and not p.get("isSelf")]
    return owner, match_id, board.get("selfTeam"), others


def _side(player: dict[str, Any], ours: Any) -> str:
    return "With" if ours is not None and player.get("team") == ours else "Against"


def _bump(entry: dict[str, Any], key: str) -> None:
    entry[key] = int(entry.get(key) or 0) + 1


def _ids(entry: dict[str, Any], key: str, older: str) -> list[str]:
    ids = entry.setdefault(key, [])
    if entry.get(older) and entry[older] not in ids:
        ids.append(entry[older])
    return ids


def record_board(board: dict[str, Any] | None) -> None:
    """Log everyone on a live board as a teammate or an opponent of its owner."""
    seen = _others(board)
    if seen is None or board is None or not _counts(board.get("mode")):
        return
    owner, match_id, ours, players = seen
    now = int(time.time())
    with _LOCK:
        changed = []
        counted = False
        for player in players:
            entry = _get(owner, player["puuid"]) or _blank_entry(player["puuid"])
            played = _ids(entry, "matchIds", "lastMatchId")
            if match_id != "lobby" and match_id not in played:
                side = _side(player, ours)
                _bump(entry, f"{side.lower()}Count")
                entry["matchIds"] = [*played, match_id][-80:]
                entry["lastMatchId"] = match_id
                _moment(
                    entry,
                    match_id,
                    at=now,
                    side=side.lower(),
                    agent=player.get("agent"),
                    map=board.get("map"),
                    mode=board.get("mode"),
                )
                counted = True
            entry.update({k: player[k] for k in _PROFILE_FIELDS if player.get(k) is not None})
            entry["lastSeen"] = now
            agent = player.get("agent")
            if agent and agent != "Unknown" and agent not in entry.setdefault("agents", []):
                entry["agents"] = [*entry["agents"], agent][-8:]
            changed.append(entry)
        if counted or now - _SAVED["at"] >= _SEEN_EVERY:
            with _db():
                for entry in changed:
                    _put(owner, entry)
                _record_roster(owner, match_id, board, now)
            _SAVED["at"] = now
            _trim()


def record_result(board: dict[str, Any] | None, result: str | None) -> None:
    """Record how a lobby ended for everyone in it, from Riot's Victory, Defeat or Draw."""
    outcome = (result or "").strip().lower()
    counted = isinstance(board, dict) and _counts(board.get("mode"))
    seen = _others(board) if outcome in _OUTCOMES and counted else None
    if seen is None:
        return
    owner, match_id, ours, players = seen
    with _LOCK, _db():
        for player in players:
            entry = _get(owner, player["puuid"])
            if not entry:
                continue
            settled = _ids(entry, "resultMatchIds", "lastResultMatchId")
            if match_id in settled:
                continue
            side = _side(player, ours)
            _bump(entry, _OUTCOMES[outcome] + side)
            entry["resultMatchIds"] = [*settled, match_id][-80:]
            entry["lastResultMatchId"] = match_id
            _moment(entry, match_id, side=side.lower(), result=outcome, agent=player.get("agent"))
            _put(owner, entry)


def record_games(owner: str | None, games: list[dict[str, Any]] | None) -> int:
    """Log everybody in past games, with the map and each player's score."""
    if not owner or not isinstance(games, list):
        return 0
    changed = 0
    with _LOCK, _db():
        for game in games:
            match_id = str(game.get("matchId") or "") if isinstance(game, dict) else ""
            if not match_id or not _counts(game.get("mode")):
                continue
            ours = game.get("yourTeam")
            outcome = str(game.get("result") or "").lower()
            seen_at = int((game.get("startedAt") or 0) / 1000) or int(time.time())
            for player in game.get("players") or []:
                puuid = player.get("puuid") if isinstance(player, dict) else None
                if not puuid or puuid == owner:
                    continue
                entry = _get(owner, puuid) or _blank_entry(puuid)
                side = "With" if ours is not None and player.get("team") == ours else "Against"
                _moment(
                    entry,
                    match_id,
                    at=seen_at,
                    side=side.lower(),
                    result=outcome if outcome in _OUTCOMES else None,
                    agent=player.get("agent"),
                    map=game.get("map"),
                    mode=game.get("mode"),
                    kills=player.get("kills"),
                    deaths=player.get("deaths"),
                    assists=player.get("assists"),
                )
                match_ids = entry.setdefault("matchIds", [])
                if match_id not in match_ids:
                    _bump(entry, f"{side.lower()}Count")
                    entry["matchIds"] = [*match_ids, match_id][-80:]
                    settled = entry.setdefault("resultMatchIds", [])
                    if outcome in _OUTCOMES and match_id not in settled:
                        _bump(entry, f"{_OUTCOMES[outcome]}{side}")
                        entry["resultMatchIds"] = [*settled, match_id][-80:]
                    changed += 1
                if "#" in str(player.get("name") or ""):
                    entry["name"] = player["name"]
                agent = player.get("agent")
                if agent and agent not in entry.setdefault("agents", []):
                    entry["agents"] = [*entry["agents"], agent][-8:]
                entry["lastSeen"] = max(int(entry.get("lastSeen") or 0), seen_at)
                _put(owner, entry)
    _trim()
    return changed


def teammates(owner: str | None) -> list[dict[str, Any]]:
    """Return the accounts most often on your side, for a career's Played With."""
    if not owner:
        return []

    def rate(entry: dict[str, Any]) -> int | None:
        wins = int(entry.get("winsWith") or 0)
        done = wins + int(entry.get("lossesWith") or 0) + int(entry.get("drawsWith") or 0)
        return round(100 * wins / done) if done else None

    with _LOCK:
        found = (
            _db()
            .execute(
                "SELECT puuid, entry FROM players WHERE owner = ? AND mates >= 2"
                " ORDER BY mates DESC LIMIT 20",
                (_owner(str(owner)),),
            )
            .fetchall()
        )
    entries = [e for e in (_decode(row[1], _unkey(row[0])) for row in found) if e]
    rows: list[dict[str, Any]] = [
        {
            "puuid": entry.get("puuid"),
            "name": entry.get("name"),
            "sharedMatches": int(entry.get("withCount") or 0),
            "winRate": rate(entry),
            "agents": [],
        }
        for entry in entries
        if entry.get("name")
    ]
    return rows[:5]


def get_one(owner: str | None, puuid: str | None) -> dict[str, Any] | None:
    """Return what is logged about one player, for `owner`."""
    if not owner or not puuid:
        return None
    with _LOCK:
        return _get(str(owner), str(puuid))


def met_elsewhere(owner: str | None, match_id: str, puuids: list[str]) -> dict[str, int]:
    """Return how many games besides `match_id` each player shared with `owner`."""
    if not owner:
        return {}
    out: dict[str, int] = {}
    with _LOCK:
        for puuid in puuids:
            entry = _get(str(owner), puuid) if puuid != owner else None
            if not entry:
                continue
            total = int(entry.get("withCount") or 0) + int(entry.get("againstCount") or 0)
            out[puuid] = max(0, total - (match_id in (entry.get("matchIds") or [])))
    return out


def encounter_for(
    owner: str | None, puuid: str | None, skip: str | None = None
) -> dict[str, Any] | None:
    """Return a player's counts and results, and the last game met besides `skip`."""
    entry = get_one(owner, puuid)
    if not entry:
        return None
    keys = (
        "withCount",
        "againstCount",
        "winsWith",
        "lossesWith",
        "drawsWith",
        "winsAgainst",
        "lossesAgainst",
        "drawsAgainst",
    )
    out: dict[str, Any] = {key: int(entry.get(key) or 0) for key in keys}
    earlier = [
        t
        for t in entry.get("timeline") or []
        if isinstance(t, dict) and t.get("matchId") != skip and t.get("at")
    ]
    out["last"] = earlier[-1] if earlier else None
    return out


def _self_check() -> None:
    import tempfile
    from unittest import mock

    with tempfile.TemporaryDirectory() as tmp:
        mock.patch(f"{__name__}._PATH", str(Path(tmp) / "encounters.db")).start()
        mock.patch(f"{__name__}._OLD", str(Path(tmp) / "encounters.json")).start()
        mock.patch(f"{__name__}._DB", {}).start()
        try:
            _checks(tmp)
        finally:
            for conn in _DB.values():
                conn.close()
            mock.patch.stopall()


def _checks(tmp: str) -> None:
    from unittest import mock

    old = {
        "version": 2,
        "accounts": {
            "a": {
                "players": {"x": {**_blank_entry("x"), "withCount": 2, "name": "X#1"}},
                "rosters": [{"matchId": "r", "at": 1, "teams": {"a": "Blue", "x": "Red"}}],
            }
        },
    }
    Path(_OLD).write_text(json.dumps(old), encoding="utf-8")
    check(present(get_one("a", "x"))["name"] == "X#1", "the old log comes over")
    riot = "536028fa-5103-5489-80a0-c274e1c5d3aa"
    check(isinstance(_key(riot), bytes) and _unkey(_key(riot)) == riot, "an ID packs and unpacks")
    check(_key(riot.upper()) == riot.upper(), "an ID in another form is kept as it is")
    check(not Path(_OLD).exists(), "and the old file goes")
    check(rosters_for("a")[0]["matchId"] == "r")

    me, mate, foe = "self-1", "mate-1", "foe-1"

    def board(match_id: str, mate_team: str) -> dict[str, Any]:
        return {
            "source": "local",
            "selfPuuid": me,
            "matchId": match_id,
            "selfTeam": "Blue",
            "map": "Haven",
            "mode": "Competitive",
            "players": [
                {"puuid": me, "isSelf": True, "team": "Blue"},
                {"puuid": mate, "team": mate_team, "name": "Mate"},
                {"puuid": foe, "team": "Red", "name": "Foe"},
            ],
        }

    first = board("m1", "Blue")
    record_board(first)
    record_board(first)
    record_board(first)

    seen = present(encounter_for(me, mate))
    check(seen["withCount"] == 1, seen)
    check(seen["againstCount"] == 0, seen)
    alone = present(encounter_for(me, mate, skip="m1"))
    check(alone["last"] is None, "this game is not a last time")

    record_result(first, "Victory")
    record_result(first, "Victory")
    after_win = present(encounter_for(me, mate))
    check(after_win["winsWith"] == 1, after_win)
    last = present(after_win["last"])
    check((last["map"], last["side"], last["result"]) == ("Haven", "with", "victory"), last)
    check(last["mode"] == "Competitive", last)
    for mode in ("Custom", "Deathmatch", "Skirmish 2v2", None):
        other = {**board(f"x-{mode}", "Blue"), "mode": mode}
        record_board(other)
        record_result(other, "Victory")
        game_of = {**other, "players": [{"puuid": mate, "team": "Red"}], "yourTeam": "Blue"}
        record_games(me, [game_of])
    check(present(encounter_for(me, mate))["withCount"] == 1, "only matchmade games count")

    foe_seen = present(encounter_for(me, foe))
    check(foe_seen["againstCount"] == 1, foe_seen)
    check(foe_seen["winsAgainst"] == 1, foe_seen)
    check(foe_seen["withCount"] == 0, foe_seen)

    drawn = board("m3", "Blue")
    record_board(drawn)
    record_result(drawn, "Draw")
    after_draw = present(encounter_for(me, mate))
    check(after_draw["drawsWith"] == 1, after_draw)
    check(after_draw["winsWith"] == 1, after_draw)

    record_board(board("m4", "Red"))
    swapped = present(encounter_for(me, mate))
    check(swapped["withCount"] == 2, swapped)
    check(swapped["againstCount"] == 1, swapped)

    ended = {
        "matchId": "m4",
        "yourTeam": "Blue",
        "result": "Defeat",
        "map": "Haven",
        "mode": "Competitive",
        "players": [{"puuid": mate, "team": "Red", "kills": 21, "deaths": 14, "assists": 3}],
    }
    check(record_games(me, [ended]) == 0, "a game seen live is not counted twice")
    scored = present(present(encounter_for(me, mate))["last"])
    check((scored["kills"], scored["deaths"], scored["assists"]) == (21, 14, 3), scored)
    check(scored["side"] == "against", scored)

    game = {
        "matchId": "hist-1",
        "mode": "Swiftplay",
        "yourTeam": "Blue",
        "result": "Victory",
        "startedAt": 1_790_000_000_000,
        "players": [
            {"puuid": "owner-h", "team": "Blue", "name": "Me#1"},
            {"puuid": "mate-h", "team": "Blue", "name": "Mate#1", "agent": "Sova"},
            {"puuid": "foe-h", "team": "Red", "name": "Foe#1", "agent": "Jett"},
        ],
    }
    check(record_games("owner-h", [game]) == 2)
    check(record_games("owner-h", [game]) == 0)
    check(met_elsewhere("owner-h", str(game["matchId"]), ["owner-h"]) == {}, "not yourself")
    some = "mate-h"
    check(met_elsewhere("owner-h", str(game["matchId"]), [some]) == {some: 0}, "this one game")
    check(met_elsewhere("owner-h", "another", [some]) == {some: 1}, "met once elsewhere")
    mate_h, foe_h = present(get_one("owner-h", "mate-h")), present(get_one("owner-h", "foe-h"))
    check((mate_h["withCount"], mate_h["winsWith"], mate_h["name"]) == (1, 1, "Mate#1"), mate_h)
    check((foe_h["againstCount"], foe_h["winsAgainst"], foe_h["agents"]) == (1, 1, ["Jett"]), foe_h)
    check(get_one("owner-h", "owner-h") is None)

    day = 86400

    def lobbies(owner: str, who: str, days: list[int]) -> None:
        with _db():
            _set_rosters(
                owner,
                [
                    {"matchId": f"r{at}", "at": at * day, "teams": {owner: "Blue", who: "Red"}}
                    for at in days
                ],
            )

    lobbies("owner-r", "often", [1, 9, 20, 29])
    check(regulars("owner-r", now=40 * day) == {"often"})
    check(regulars("owner-r", now=58 * day) == {"often"}, "a month from the last time")
    check(regulars("owner-r", now=60 * day) == set(), "kept past a month")
    lobbies("owner-r", "thrice", [1, 9, 20])
    check(regulars("owner-r", now=21 * day) == set(), "three is not more than three")
    lobbies("owner-r", "rarely", [1, 20, 40, 60])
    check(regulars("owner-r", now=61 * day) == set(), "four over two months")
    check(regulars(None) == set())

    with mock.patch(f"{__name__}._CAP", 64 * 1024):
        crowd = [
            {
                "matchId": f"c{n}",
                "mode": "Unrated",
                "startedAt": (n + 1) * 1000,
                "players": [{"puuid": f"p{n}"}],
            }
            for n in range(400)
        ]
        record_games("crowd", crowd)
        check(_used() <= 64 * 1024, _used())
        check(get_one("crowd", "p399") is not None, "the newest stay")
        check(get_one("crowd", "p0") is None, "the oldest go first")

    clear()
    check(get_one(me, mate) is None and rosters_for("a") == [], "cleared")
    check(size() > 0 and Path(tmp).exists())
    print("encounter_log self-check OK (one count per lobby, sides kept apart, cap, last met)")


if __name__ == "__main__":
    _self_check()
