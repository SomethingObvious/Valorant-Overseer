# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Everyone you have played with or against, and how those games went."""

from __future__ import annotations

import contextlib
import json
import logging
import sqlite3
import threading
import time
import uuid
import zlib
from functools import partial
from pathlib import Path
from typing import Any

import overseerlog
from agents import resolve_agent
from career import STANDARD_QUEUES
from common import data_path, patiently, read_json
from common.check import check, present
from vconstants import map_name_from_path

LOG = overseerlog.get_logger("backend")

_PATH = data_path("encounters.db")
_OLD = data_path("encounters.json")
# Riot's three words for how a match ended, and the counter each one feeds.
# A timeline entry stores the word in lowercase, though backfilled entries
# already on disk may say win or loss, so anything reading them takes both.
_OUTCOMES = {"victory": "wins", "defeat": "losses", "draw": "draws"}
_PROFILE_FIELDS = (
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
# What a read that failed comes as, from a bad drive or a program in the way.
_UNREAD = (sqlite3.SQLITE_IOERR_READ, sqlite3.SQLITE_IOERR_SHORT_READ)
_WAITS = (0.2, 0.4, 0.8, 1.6)


_SCHEMA = (
    "CREATE TABLE IF NOT EXISTS owners"
    " (id INTEGER PRIMARY KEY, puuid TEXT UNIQUE NOT NULL);"
    "CREATE TABLE IF NOT EXISTS players ("
    " owner INTEGER NOT NULL, puuid NOT NULL, seen INTEGER NOT NULL,"
    " mates INTEGER NOT NULL, entry BLOB NOT NULL, PRIMARY KEY (owner, puuid));"
    "CREATE INDEX IF NOT EXISTS players_seen ON players (seen);"
    "CREATE TABLE IF NOT EXISTS rosters (owner TEXT PRIMARY KEY, list TEXT NOT NULL);"
    "CREATE TABLE IF NOT EXISTS cleared (at INTEGER NOT NULL);"
)


def _open(path: str) -> sqlite3.Connection:
    conn = sqlite3.connect(path, check_same_thread=False)
    try:
        conn.executescript(_SCHEMA)
        if not _sound(conn):
            _mend(conn)
    except (sqlite3.Error, UnicodeDecodeError):
        # Windows won't move a file that is still open.
        conn.close()
        raise
    return conn


def _sound(conn: sqlite3.Connection) -> bool:
    try:
        found = conn.execute("PRAGMA integrity_check(1)").fetchone()[0]
    except sqlite3.Error as e:
        if not _is_damage(e):
            raise
        found = repr(e)
    if found != "ok":
        LOG.warning("%s has a damaged spot: %s", _PATH, found)
    return bool(found == "ok")


def _mend(conn: sqlite3.Connection) -> None:
    """Keep a damaged log that still takes games, and raise for one that doesn't."""
    # These leave out the free pages and build the indexes again, and each
    # changes nothing when a page it needs can't be read.
    for sql in ("VACUUM", "REINDEX owners", "REINDEX players", "REINDEX rosters"):
        with contextlib.suppress(sqlite3.Error):
            conn.execute(sql)
    # Nobody is in these two, so one that is lost starts again by itself.
    for table, rewrite in (
        ("rosters", "INSERT OR REPLACE INTO rosters SELECT owner, list || ' ' FROM rosters"),
        ("cleared", "INSERT INTO cleared SELECT at FROM cleared"),
    ):
        if not _works(conn, rewrite):
            LOG.warning("the %s in %s can't be used, so they start again", table, _PATH)
            conn.execute(f"ALTER TABLE {table} RENAME TO {table}_{time.time_ns()}")
            conn.executescript(_SCHEMA)
    if not _works(
        conn,
        "INSERT OR IGNORE INTO owners (puuid) SELECT puuid FROM owners",
        "INSERT INTO players SELECT id, :somebody, unixepoch(), 0, x'' FROM owners",
    ):
        msg = "nobody can be looked up or saved"
        raise sqlite3.DatabaseError(msg)


def _works(conn: sqlite3.Connection, *statements: str) -> bool:
    """Whether the log takes these, each of which is undone."""
    # Somebody new each time, since one bad page costs only the people on it,
    # and with a wait, since another program can hold a page for a moment.
    for wait in (*_WAITS, 0):
        try:
            for sql in statements:
                conn.execute(sql, {"somebody": uuid.uuid4().bytes})
        except sqlite3.Error as e:
            # A damaged row can read as NULL, which no column here takes.
            if not _is_damage(e) and not isinstance(e, sqlite3.IntegrityError):
                raise
            LOG.warning("%s didn't take a trial: %r", _PATH, e)
            time.sleep(wait)
        else:
            return True
        finally:
            conn.rollback()
    return False


def _is_damage(e: Exception) -> bool:
    """Whether the file itself is broken, and not locked, read-only or on a full drive."""
    # The plain error is what a file format sqlite doesn't know comes as. An
    # error without a code is ours, or a damaged definition that isn't text.
    code = int(getattr(e, "sqlite_errorcode", sqlite3.SQLITE_CORRUPT))
    return code in _UNREAD or (
        code & 0xFF in (sqlite3.SQLITE_CORRUPT, sqlite3.SQLITE_NOTADB, sqlite3.SQLITE_ERROR)
    )


def _open_patiently(path: str) -> sqlite3.Connection:
    # A read can fail for a moment in a file with nothing wrong in it.
    for wait in _WAITS:
        try:
            return _open(path)
        except sqlite3.Error as e:
            if getattr(e, "sqlite_errorcode", None) not in _UNREAD:
                raise
            LOG.warning("%s couldn't be read, trying again: %r", path, e)
            time.sleep(wait)
    return _open(path)


def _db() -> sqlite3.Connection:
    conn = _DB.get(_PATH)
    if conn is not None:
        return conn
    Path(_PATH).parent.mkdir(parents=True, exist_ok=True)
    try:
        conn = _open_patiently(_PATH)
    except (sqlite3.Error, UnicodeDecodeError) as e:
        if not _is_damage(e):
            raise
        # A broken file is set aside instead of deleted, like the JSON stores.
        kept = f"{_PATH}.unreadable-{int(time.time())}"
        patiently(lambda: Path(_PATH).rename(kept))
        LOG.warning("%s was damaged and is now %s, so a new one starts: %r", _PATH, kept, e)
        conn = _open(_PATH)
    _DB.clear()
    _DB[_PATH] = conn
    try:
        _bring_over(conn)
    except (OSError, sqlite3.Error, ValueError) as e:
        LOG.warning("%s didn't come over, so the next launch tries again: %r", _OLD, e)
    return conn


def _bring_over(conn: sqlite3.Connection) -> None:
    """Import the JSON file older versions keep, which is only ever renamed."""
    # The database's user_version counts the files that are in it. With more of
    # those than renamed ones, this one is in and couldn't be renamed.
    done = conn.execute("PRAGMA user_version").fetchone()[0]
    renamed = len(list(Path(_OLD).parent.glob(f"{Path(_OLD).name}.imported*")))
    if done > renamed and Path(_OLD).exists():
        _shelve(renamed)
        return
    raw = read_json(_OLD, None)
    if raw is None:
        return
    accounts = raw.get("accounts") if isinstance(raw, dict) else None
    if not isinstance(accounts, dict):
        LOG.warning("left %s where it is, which isn't a log of who you've met", _OLD)
        return
    cleared = _cleared_at()

    def merged(entry: dict[str, Any], mine: dict[str, Any] | None) -> dict[str, Any]:
        # With one file in already, this one is from an older version used since.
        # Without, either can have the whole count, and the other's timeline
        # only goes back so far.
        more = mine and _games(mine) > _games(entry)
        return _joined(mine, entry) if mine and (done or more) else _joined(entry, mine)

    came = []
    with conn:
        for owner, account in accounts.items():
            if not isinstance(account, dict):
                continue
            players, lobbies = account.get("players"), account.get("rosters")
            for entry in players.values() if isinstance(players, dict) else ():
                if not isinstance(entry, dict) or not entry.get("puuid"):
                    continue
                puuid = str(entry["puuid"])
                try:
                    if cleared and _last_seen(entry) <= cleared:
                        continue
                    _put(owner, merged(entry, _get(owner, puuid)))
                except (AttributeError, TypeError, ValueError, OverflowError) as e:
                    LOG.warning("left out %s from %s: %r", puuid[:8], _OLD, e)
                else:
                    came.append((owner, puuid))
            if isinstance(lobbies, list):
                both = [*lobbies, *_rosters(owner)]
                by = {str(r.get("matchId")): r for r in both if isinstance(r, dict)}
                kept = [r for r in by.values() if _roster_at(r) > cleared or not cleared]
                _set_rosters(owner, sorted(kept, key=_roster_at))
    with conn:
        lost = sum(_get(owner, puuid) is None for owner, puuid in came)
        if lost:
            LOG.warning("%d players from %s didn't read back, so it stays", lost, _OLD)
            return
        conn.execute(f"PRAGMA user_version = {renamed + 1}")
    _shelve(renamed)


def _shelve(renamed: int) -> None:
    kept_as = f"{_OLD}.imported" + (f"-{int(time.time())}" if renamed else "")
    try:
        patiently(lambda: Path(_OLD).rename(kept_as))
    except OSError as e:
        LOG.warning("%s is in the log now, but couldn't be renamed: %r", _OLD, e)


def _last_seen(entry: dict[str, Any]) -> int:
    return int(entry.get("lastSeen") or 0)


def _games(entry: dict[str, Any]) -> int:
    return int(entry.get("withCount") or 0) + int(entry.get("againstCount") or 0)


def _roster_at(roster: dict[str, Any]) -> float:
    at = roster.get("at")
    return at if isinstance(at, (int, float)) else 0


def _joined(old: dict[str, Any], new: dict[str, Any] | None) -> dict[str, Any]:
    """Return the older entry with the games added that only the newer one has."""
    if new is None:
        return old
    counts = {f"{word}{side}" for word in _OUTCOMES.values() for side in ("With", "Against")}
    counts |= {"name", "withCount", "againstCount"}
    later = _last_seen(new) > _last_seen(old)
    known = {k: v for k, v in new.items() if v is not None and k not in counts}
    out = {**old, **known} if later else {**known, **old}
    _known_as(out, new.get("name"), newest=later)
    met = {t.get("matchId"): t for t in new.get("timeline") or []}
    for key, last in (("matchIds", "lastMatchId"), ("resultMatchIds", "lastResultMatchId")):
        had = list(_ids(dict(old), key, last))
        fresh = [i for i in _ids(new, key, last) if i not in had]
        out[key] = [*had, *fresh][-80:]
        for game in (met.get(i) or {} for i in fresh):
            side, word = game.get("side"), _OUTCOMES.get(str(game.get("result")))
            if side and key == "matchIds":
                _bump(out, f"{side}Count")
            elif side and word:
                _bump(out, f"{word}{side.capitalize()}")
    seen = {t.get("matchId"): t for t in old.get("timeline") or []}
    games = [{**seen.get(i, {}), **game} for i, game in met.items()]
    games += [t for i, t in seen.items() if i not in met]
    out["timeline"] = sorted(games, key=lambda t: t.get("at") or 0)[-_TIMELINE:]
    out["agents"] = list(dict.fromkeys([*(old.get("agents") or []), *(new.get("agents") or [])]))
    out["agents"] = out["agents"][-8:]
    out["lastSeen"] = max(int(old.get("lastSeen") or 0), int(new.get("lastSeen") or 0))
    return out


def _cleared_at() -> int:
    return int(_db().execute("SELECT MAX(at) FROM cleared").fetchone()[0] or 0)


def _cleared(now: int) -> int:
    conn, at = _db(), _cleared_at()
    # A second row is a game that ended after the PC's clock said it was.
    if at <= now or conn.execute("SELECT COUNT(*) FROM cleared").fetchone()[0] > 1:
        return at
    # The clock ran ahead when the log was cleared, and games played until it
    # catches up would never count.
    with conn:
        conn.execute("UPDATE cleared SET at = ?", (now,))
    return now


def _key(puuid: str) -> bytes | str:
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
    # Only a read, since a failed one inside a transaction fails all that follow.
    sql = "SELECT entry FROM players JOIN owners ON id = owner WHERE owners.puuid = ?"
    row = _db().execute(f"{sql} AND players.puuid = ?", (owner, _key(puuid))).fetchone()
    return _decode(row[0], puuid) if row else None


def _entries(owner: str, puuids: list[str]) -> dict[str, dict[str, Any] | None]:
    """Return each player's entry, or None for somebody new, without those that can't be read."""
    out = {}
    for puuid in dict.fromkeys(puuids):
        try:
            out[puuid] = _get(owner, puuid)
        except sqlite3.Error as e:
            if not _is_damage(e):
                raise
            LOG.warning("%s is on a damaged spot of %s: %r", puuid[:8], _PATH, e)
    return out


def _decode(blob: bytes, puuid: str) -> dict[str, Any] | None:
    try:
        entry = json.loads(zlib.decompress(blob))
    except (TypeError, ValueError, zlib.error):
        return None
    return {"puuid": puuid, **entry} if isinstance(entry, dict) else None


def _put(owner: str, entry: dict[str, Any]) -> None:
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


def _save(owner: str, entries: list[dict[str, Any]]) -> None:
    try:
        with _db():
            for entry in entries:
                _put(owner, entry)
    except sqlite3.Error as e:
        if not _is_damage(e):
            raise
        if len(entries) == 1:
            LOG.warning("%s wasn't saved: %r", entries[0]["puuid"][:8], e)
            return
        # One bad spot undoes everybody, so each goes in alone.
        for entry in entries:
            _save(owner, [entry])


def _rosters(owner: str) -> list[dict[str, Any]]:
    # As bytes, since sqlite3 refuses text with one wrong byte in it.
    sql = "SELECT CAST(list AS BLOB) FROM rosters WHERE owner = ?"
    row = _db().execute(sql, (owner,)).fetchone()
    try:
        found = json.loads(row[0].decode("utf-8", "replace")) if row else []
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


def _newest_after(now: int) -> int:
    """Return when the newest game by Riot's clock began, or 0 when that isn't after `now`."""
    # Somebody seen live has this PC's time, and only Riot's record of a game has a score.
    rows = _db().execute("SELECT entry FROM players WHERE seen > ?", (now,))
    entries = [entry for row in rows if (entry := _decode(row[0], ""))]
    times = [
        int(game["at"])
        for entry in entries
        for game in entry.get("timeline") or []
        if game.get("kills") is not None and game.get("at")
    ]
    return max((at for at in times if at > now), default=0)


def clear() -> None:
    """Forget everybody you have met, for every account on this PC."""
    with _LOCK:
        now = last = int(time.time())
        try:
            last = max(_newest_after(now), _cleared(now))
        except Exception as e:
            LOG.warning("clearing %s without reading it: %r", _PATH, e)
            # The times are in an index, which a damaged game doesn't touch.
            with contextlib.suppress(sqlite3.Error, ValueError, OSError):
                seen = _db().execute("SELECT MAX(seen) FROM players").fetchone()[0]
                last = max(int(seen or 0), _cleared(now))
        # Riot's times are ahead of a slow clock. Without a limit, one night of
        # a clock set years ahead would keep every later game out.
        times = [now, last] if now < last <= now + 86400 else [now]
        for conn in _DB.values():
            conn.close()
        _DB.clear()
        # A new file takes the old one's place, since deleting the people from
        # a damaged one can fail.
        held: Exception | None = None
        fresh = Path(f"{_PATH}.new")
        try:
            patiently(partial(fresh.unlink, missing_ok=True))
            with contextlib.closing(_open(str(fresh))) as conn, conn:
                conn.executemany("INSERT INTO cleared VALUES (?)", [(at,) for at in times])
            # SQLite would play an old journal back into the new file.
            patiently(partial(Path(f"{_PATH}-journal").unlink, missing_ok=True))
            patiently(lambda: fresh.replace(_PATH))
        except (sqlite3.Error, OSError) as e:
            held = e
        # The copies set aside have the same people in them.
        for store in (Path(_PATH), Path(_OLD)):
            for left in [Path(_OLD), *store.parent.glob(f"{store.name}.*")]:
                try:
                    patiently(partial(left.unlink, missing_ok=True))
                except OSError as e:
                    held = e
        if held is not None:
            raise held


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


def _agent_on(player: dict[str, Any]) -> str | None:
    # The board's word for an agent valorant-api doesn't list yet.
    agent = player.get("agent")
    return None if agent == "Unknown" else agent


def _bump(entry: dict[str, Any], key: str) -> None:
    entry[key] = int(entry.get(key) or 0) + 1


def _ids(entry: dict[str, Any], key: str, older: str) -> list[str]:
    ids = entry.setdefault(key, [])
    if entry.get(older) and entry[older] not in ids:
        ids.append(entry[older])
    return ids


def _known_as(entry: dict[str, Any], name: Any, *, newest: bool = True) -> None:
    # Keep a Riot ID, or the board's stand-in for one only while there's nothing better.
    had = str(entry.get("name") or "")
    if name and (not had or ("#" in str(name) and (newest or "#" not in had))):
        entry["name"] = name


def record_board(board: dict[str, Any] | None) -> None:
    """Log everyone on a live board as a teammate or an opponent of its owner."""
    seen = _others(board)
    if seen is None or board is None or not _counts(board.get("mode")):
        return
    # Somebody can still dodge, and then nobody here was played with.
    if board.get("state") == "PREGAME":
        return
    owner, match_id, ours, players = seen
    now = int(time.time())
    with _LOCK:
        changed = []
        counted = False
        entries = _entries(owner, [p["puuid"] for p in players])
        for player in players:
            if player["puuid"] not in entries:
                continue
            entry = entries[player["puuid"]] or _blank_entry(player["puuid"])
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
                    agent=_agent_on(player),
                    map=board.get("map"),
                    mode=board.get("mode"),
                )
                counted = True
            entry.update({k: player[k] for k in _PROFILE_FIELDS if player.get(k) is not None})
            _known_as(entry, player.get("name"))
            entry["lastSeen"] = now
            agent = _agent_on(player)
            if agent and agent not in entry.setdefault("agents", []):
                entry["agents"] = [*entry["agents"], agent][-8:]
            changed.append(entry)
        if counted or not 0 <= now - _SAVED["at"] < _SEEN_EVERY:
            _save(owner, changed)
            _SAVED["at"] = now
            try:
                with _db():
                    _record_roster(owner, match_id, board, now)
            except sqlite3.Error as e:
                LOG.warning("the lobby of %s wasn't kept: %r", match_id, e)
            _trim()


def record_result(board: dict[str, Any] | None, result: str | None) -> None:
    """Record how a lobby ended for everyone in it, from Riot's Victory, Defeat or Draw."""
    outcome = (result or "").strip().lower()
    counted = isinstance(board, dict) and _counts(board.get("mode"))
    seen = _others(board) if outcome in _OUTCOMES and counted else None
    if seen is None:
        return
    owner, match_id, ours, players = seen
    with _LOCK:
        entries = _entries(owner, [p["puuid"] for p in players])
        changed = []
        for player in players:
            entry = entries.get(player["puuid"])
            if not entry:
                continue
            settled = _ids(entry, "resultMatchIds", "lastResultMatchId")
            if match_id in settled:
                continue
            side = _side(player, ours)
            _bump(entry, _OUTCOMES[outcome] + side)
            entry["resultMatchIds"] = [*settled, match_id][-80:]
            entry["lastResultMatchId"] = match_id
            _moment(entry, match_id, side=side.lower(), result=outcome, agent=_agent_on(player))
            changed.append(entry)
        _save(owner, changed)


def record_games(owner: str | None, games: list[dict[str, Any]] | None) -> int:
    """Log everybody in past games, with the map and each player's score."""
    if not owner or not isinstance(games, list):
        return 0
    # Riot's own time stands in for this PC's clock when that is behind.
    starts = [int((g.get("startedAt") or 0) / 1000) for g in games if isinstance(g, dict)]
    with _LOCK:
        changed = _add_games(owner, games, starts)
        _trim()
    return changed


def _add_games(owner: str, games: list[dict[str, Any]], starts: list[int]) -> int:
    changed = 0
    cleared = _cleared(max([int(time.time()), *starts]))
    listed = [p for g in games if isinstance(g, dict) for p in g.get("players") or []]
    entries = _entries(
        owner, [p["puuid"] for p in listed if isinstance(p, dict) and p.get("puuid")]
    )
    met: dict[str, dict[str, Any]] = {}
    for game in games:
        match_id = str(game.get("matchId") or "") if isinstance(game, dict) else ""
        if not match_id or not _counts(game.get("mode")):
            continue
        ours = game.get("yourTeam")
        outcome = str(game.get("result") or "").lower()
        seen_at = int((game.get("startedAt") or 0) / 1000) or int(time.time())
        if seen_at <= cleared:
            continue
        for player in game.get("players") or []:
            puuid = player.get("puuid") if isinstance(player, dict) else None
            if not puuid or puuid == owner or puuid not in entries:
                continue
            entry = met.setdefault(puuid, entries[puuid] or _blank_entry(puuid))
            side = "With" if ours is not None and player.get("team") == ours else "Against"
            _moment(
                entry,
                match_id,
                at=seen_at,
                side=side.lower(),
                result=outcome if outcome in _OUTCOMES else None,
                agent=player.get("agent"),
                agentId=None if player.get("agent") else player.get("agentId"),
                map=game.get("map"),
                mode=game.get("mode"),
                kills=player.get("kills"),
                deaths=player.get("deaths"),
                assists=player.get("assists"),
            )
            match_ids = _ids(entry, "matchIds", "lastMatchId")
            if match_id not in match_ids:
                _bump(entry, f"{side.lower()}Count")
                entry["matchIds"] = [*match_ids, match_id][-80:]
                changed += 1
            # The live board counts a game before it has a result.
            settled = _ids(entry, "resultMatchIds", "lastResultMatchId")
            if outcome in _OUTCOMES and match_id not in settled:
                _bump(entry, f"{_OUTCOMES[outcome]}{side}")
                entry["resultMatchIds"] = [*settled, match_id][-80:]
            if "#" in str(player.get("name") or ""):
                newest = seen_at >= int(entry.get("lastSeen") or 0)
                _known_as(entry, player["name"], newest=newest)
            agent = player.get("agent")
            if agent and agent not in entry.setdefault("agents", []):
                entry["agents"] = [*entry["agents"], agent][-8:]
            entry["lastSeen"] = max(int(entry.get("lastSeen") or 0), seen_at)
    _save(owner, list(met.values()))
    return changed


def teammates(owner: str | None) -> list[dict[str, Any]]:
    """Return the accounts most often on your side, for a career's Played With."""
    if not owner:
        return []

    def rate(entry: dict[str, Any]) -> int | None:
        wins = int(entry.get("winsWith") or 0)
        done = wins + int(entry.get("lossesWith") or 0) + int(entry.get("drawsWith") or 0)
        return round(100 * wins / done) if done else None

    listed = "FROM players JOIN owners ON id = owner WHERE owners.puuid = ?"
    best = f"SELECT players.puuid, entry {listed} AND mates >= 2 ORDER BY mates DESC LIMIT 20"
    with _LOCK:
        try:
            found = _db().execute(best, (str(owner),)).fetchall()
            entries = [e for e in (_decode(row[1], _unkey(row[0])) for row in found) if e]
        except sqlite3.Error as e:
            if not _is_damage(e):
                raise
            # The IDs come from the index, so only those on a bad page are lost.
            rows_of = _db().execute(f"SELECT players.puuid {listed}", (str(owner),)).fetchall()
            met = _entries(str(owner), [_unkey(row[0]) for row in rows_of]).values()
            often = [e for e in met if e and int(e.get("withCount") or 0) >= 2]
            entries = sorted(often, key=lambda e: -int(e["withCount"]))[:20]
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
        entry = _entries(str(owner), [str(puuid)]).get(str(puuid))
    # An agent or a map newer than valorant-api's list when it was logged is
    # kept as an ID or a codename, which the list may have a name for by now.
    for met in (entry or {}).get("timeline") or []:
        if not isinstance(met, dict):
            continue
        if met.get("map"):
            met["map"] = map_name_from_path(str(met["map"]))
        if met.get("agentId") and (agent := resolve_agent(str(met["agentId"]))):
            met["agent"] = agent["name"]
    return entry


def met_elsewhere(owner: str | None, match_id: str, puuids: list[str]) -> dict[str, int]:
    """Return how many games besides `match_id` each player shared with `owner`."""
    if not owner:
        return {}
    out: dict[str, int] = {}
    with _LOCK:
        for puuid, entry in _entries(str(owner), [p for p in puuids if p != owner]).items():
            if not entry:
                continue
            out[puuid] = max(0, _games(entry) - (match_id in (entry.get("matchIds") or [])))
    return out


def encounter_for(
    owner: str | None, puuid: str | None, skip: str | None = None
) -> dict[str, Any] | None:
    """Return a player's counts and the last game met, both without the game `skip`."""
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
    timeline = [t for t in entry.get("timeline") or [] if isinstance(t, dict)]
    if skip in (entry.get("matchIds") or []):
        this = next((t for t in timeline if t.get("matchId") == skip), {})
        side = f"{this.get('side')}Count"
        if side in out:
            out[side] = max(0, out[side] - 1)
    earlier = [t for t in timeline if t.get("matchId") != skip and t.get("at")]
    out["last"] = earlier[-1] if earlier else None
    return out


_ME, _MATE, _FOE = "self-1", "mate-1", "foe-1"


def _old_log() -> dict[str, Any]:
    return {
        "version": 2,
        "accounts": {
            "a": {
                "players": {"x": {**_blank_entry("x"), "withCount": 2, "name": "X#1"}},
                "rosters": [{"matchId": "r", "at": 1, "teams": {"a": "Blue", "x": "Red"}}],
            }
        },
    }


def _check_old_log() -> None:
    old = _old_log()
    Path(_OLD).write_text(json.dumps(old), encoding="utf-8")
    check(present(get_one("a", "x"))["name"] == "X#1", "the old log comes over")
    riot = "536028fa-5103-5489-80a0-c274e1c5d3aa"
    check(isinstance(_key(riot), bytes) and _unkey(_key(riot)) == riot, "an ID packs and unpacks")
    check(_key(riot.upper()) == riot.upper(), "an ID in another form is kept as it is")
    imported = Path(f"{_OLD}.imported")
    check(json.loads(imported.read_text(encoding="utf-8")) == old and not Path(_OLD).exists())
    check(rosters_for("a")[0]["matchId"] == "r")


def _lobby(match_id: str, mate_team: str) -> dict[str, Any]:
    return {
        "source": "local",
        "selfPuuid": _ME,
        "matchId": match_id,
        "selfTeam": "Blue",
        "map": "Haven",
        "mode": "Competitive",
        "players": [
            {"puuid": _ME, "isSelf": True, "team": "Blue"},
            {"puuid": _MATE, "team": mate_team, "name": "Mate"},
            {"puuid": _FOE, "team": "Red", "name": "Foe"},
        ],
    }


def _check_counts() -> None:
    first = _lobby("m1", "Blue")
    record_board(first)
    record_board(first)
    record_board(first)

    seen = present(encounter_for(_ME, _MATE))
    check(seen["withCount"] == 1, seen)
    check(seen["againstCount"] == 0, seen)
    alone = present(encounter_for(_ME, _MATE, skip="m1"))
    check(alone["last"] is None, "this game is not a last time")
    check(alone["withCount"] == 0, "nor a time met")
    lobby = present(encounter_for(_ME, _MATE, skip="lobby"))
    check(lobby["withCount"] == 1, "a game that wasn't logged took one off")

    record_result(first, "Victory")
    record_result(first, "Victory")
    after_win = present(encounter_for(_ME, _MATE))
    check(after_win["winsWith"] == 1, after_win)
    last = present(after_win["last"])
    check((last["map"], last["side"], last["result"]) == ("Haven", "with", "victory"), last)
    check(last["mode"] == "Competitive", last)
    for mode in ("Custom", "Deathmatch", "Skirmish 2v2", None):
        other = {**_lobby(f"x-{mode}", "Blue"), "mode": mode}
        record_board(other)
        record_result(other, "Victory")
        game_of = {**other, "players": [{"puuid": _MATE, "team": "Red"}], "yourTeam": "Blue"}
        record_games(_ME, [game_of])
    check(present(encounter_for(_ME, _MATE))["withCount"] == 1, "only matchmade games count")

    foe_seen = present(encounter_for(_ME, _FOE))
    check(foe_seen["againstCount"] == 1, foe_seen)
    check(foe_seen["winsAgainst"] == 1, foe_seen)
    check(foe_seen["withCount"] == 0, foe_seen)

    drawn = _lobby("m3", "Blue")
    record_board(drawn)
    record_result(drawn, "Draw")
    after_draw = present(encounter_for(_ME, _MATE))
    check(after_draw["drawsWith"] == 1, after_draw)
    check(after_draw["winsWith"] == 1, after_draw)

    record_board(_lobby("m4", "Red"))
    swapped = present(encounter_for(_ME, _MATE))
    check(swapped["withCount"] == 2, swapped)
    check(swapped["againstCount"] == 1, swapped)

    ended = {
        "matchId": "m4",
        "yourTeam": "Blue",
        "result": "Defeat",
        "map": "Haven",
        "mode": "Competitive",
        "players": [{"puuid": _MATE, "team": "Red", "kills": 21, "deaths": 14, "assists": 3}],
    }
    check(record_games(_ME, [ended]) == 0, "a game seen live is not counted twice")
    scored = present(present(encounter_for(_ME, _MATE))["last"])
    check((scored["kills"], scored["deaths"], scored["assists"]) == (21, 14, 3), scored)
    check(scored["side"] == "against", scored)


def _past_game() -> dict[str, Any]:
    return {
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


def _check_past_games() -> None:
    game = _past_game()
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


def _check_regulars() -> None:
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


def _check_cap() -> None:
    from unittest import mock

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


def _check_dodged_and_late() -> None:
    lobby = {**_lobby("m9", "Blue"), "state": "PREGAME"}
    before = present(encounter_for(_ME, _MATE))
    record_board(lobby)
    check(encounter_for(_ME, _MATE) == before, "a lobby that can still be dodged was counted")

    cut_short = _lobby("m5", "Blue")
    record_board(cut_short)
    late = {**cut_short, "yourTeam": "Blue", "result": "Victory", "startedAt": 1_000}
    check(record_games(_ME, [late]) == 0)
    check(record_games(_ME, [late]) == 0)
    after = present(encounter_for(_ME, _MATE))
    check(after["winsWith"] == before["winsWith"] + 1, "the result came in after a restart")


def _check_names() -> None:
    def name_of(shown: str, at: int | None = None) -> str:
        player = {"puuid": "n", "team": "Red", "name": shown}
        if at is None:
            _SAVED["at"] = 0
            record_board({**_lobby("n-live", "Red"), "players": [player]})
        else:
            game_at = {"matchId": f"n{at}", "mode": "Unrated", "startedAt": at * 1000}
            record_games(_ME, [{**game_at, "players": [player]}])
        return str(present(get_one(_ME, "n"))["name"])

    check(name_of("Player 3") == "Player 3" and name_of("Old#1", 50) == "Old#1")
    check(name_of("New#1") == "New#1" and name_of("Jett") == "New#1", "a stand-in replaced a name")
    check(name_of("Old#1", 60) == "New#1", "an older game brought back an old name")


def _check_new_agent() -> None:
    from unittest import mock

    new_agent = "0000aaaa-1111-2222-3333-444455556666"
    unlisted = {"puuid": "u", "team": "Red", "agent": None, "agentId": new_agent}
    patch_day = {"matchId": "p1", "mode": "Unrated", "map": "Newcode", "players": [unlisted]}
    record_games(_ME, [patch_day])
    with (
        mock.patch(f"{__name__}.resolve_agent", return_value={"name": "Newcomer"}),
        mock.patch(f"{__name__}.map_name_from_path", return_value="New Map"),
    ):
        since = present(present(encounter_for(_ME, "u"))["last"])
    check((since["agent"], since["map"]) == ("Newcomer", "New Map"), since)


def _reopen() -> None:
    _DB.pop(_PATH).close()
    _db()


def _check_clear(tmp: Path) -> None:
    game = _past_game()
    clear()
    check(get_one(_ME, _MATE) is None and rosters_for("a") == [], "cleared")
    check(size() > 0 and tmp.exists())
    check(record_games("owner-h", [game]) == 0, "an older game came back after a clear")
    tomorrow = (time.time() + 86400) * 1000
    check(record_games("owner-h", [{**game, "matchId": "later", "startedAt": tomorrow}]) == 2)

    Path(_OLD).write_text(json.dumps(_old_log()), encoding="utf-8")
    _reopen()
    check(get_one("a", "x") is None, "a cleared log came back")


def _check_two_logs() -> None:
    """Bring the old log over late, with people in both."""
    from unittest import mock

    # Two sessions go by before the old log can be read. m0 was in it, and is
    # in the new one again from History.
    friend = {**_blank_entry("x"), "withCount": 200, "winsWith": 110, "name": "Old#1"}
    friend.update(matchIds=["m0"], resultMatchIds=["m0"], lastSeen=30, agents=["Sova"])
    friend["timeline"] = [{"matchId": "m0", "at": 9, "side": "with", "result": "victory"}]
    lobbies_before = [{"matchId": f"r{n}", "teams": {"a": "Blue"}} for n in range(150)]
    players = {
        "x": friend,
        "y": {**_blank_entry("y"), "withCount": 3},
        "z": {"puuid": "z", "lastSeen": "?"},
        "w": {**_blank_entry("w"), "timeline": 5},
        # Met more often in the log than here.
        "v": {
            **_blank_entry("v"),
            "withCount": 1,
            "matchIds": ["once"],
            "timeline": [{"matchId": "once", "at": 40, "side": "with"}],
        },
    }
    account = {"players": players, "rosters": lobbies_before}
    mixed = json.dumps({"accounts": {"a": account, "b": {"players": []}}})
    _DB.pop(_PATH).close()
    Path(_PATH).unlink()
    Path(_OLD).write_text(mixed, encoding="utf-8")
    mates = [{"puuid": p, "team": "Blue", "name": "New#1", "agent": "Jett"} for p in ("x", "w")]
    shared = {"mode": "Unrated", "yourTeam": "Blue", "startedAt": 20_000, "players": mates}
    faults = (PermissionError("held"), sqlite3.OperationalError("disk full"))
    for n, fault in enumerate(faults):
        with mock.patch(f"{__name__}._put", side_effect=fault):
            for conn in _DB.values():
                conn.close()
            _DB.clear()
            _db()
        for match_id, result in (("m0", "Victory"), (f"new{n}", "Defeat")):
            record_games("a", [{**shared, "matchId": match_id, "result": result}])
        often = {**shared, "players": [{"puuid": "v", "team": "Blue"}]}
        record_games("a", [{**often, "matchId": f"often{n}"} for n in range(60)])
        with _db():
            _set_rosters("a", [{"matchId": "r149"}, {"matchId": "newest"}])
        check(Path(_OLD).read_text(encoding="utf-8") == mixed, "an old log was moved unread")
    for _ in range(2):
        # The second time the import is over, though its file couldn't be renamed.
        with (
            mock.patch("pathlib.Path.rename", side_effect=PermissionError("held")),
            mock.patch("common.jsonstore.time.sleep"),
        ):
            _reopen()
        met = present(get_one("a", "x"))
        check((met["withCount"], met["winsWith"], met["lossesWith"]) == (202, 110, 2), met)
        check(met["matchIds"] == met["resultMatchIds"] == ["m0", "new0", "new1"], met)
        check(met["name"] == "Old#1" and met["agents"] == ["Sova", "Jett"], met)
        check([t["matchId"] for t in met["timeline"]] == ["m0", "new0", "new1"], met)
        check(met["lastSeen"] == 30 and present(get_one("a", "y"))["withCount"] == 3)
        check(present(get_one("a", "v"))["withCount"] == 61, "the log's own count was cut")
        check(present(get_one("a", "w"))["withCount"] == 3, "a bad entry cost the newer one")
        ids = [r["matchId"] for r in rosters_for("a")]
        check(ids == [*(f"r{n}" for n in range(150)), "newest"], ids)
        check(Path(_OLD).read_text(encoding="utf-8") == mixed)
    # More games than an entry has the IDs of.
    record_games("a", [{**shared, "matchId": f"later{n}", "result": "Draw"} for n in range(90)])
    _reopen()
    check(present(get_one("a", "x"))["withCount"] == 292, "the old log came over twice")


def _check_week_in_old_version(tmp: Path) -> None:
    # A week in 2.7.0, which starts a new file, after that one was renamed.
    check(not Path(_OLD).exists(), "a rename that failed wasn't tried again")
    next(tmp.glob("*.imported-*")).rename(f"{_OLD}.imported-1")
    week = {**_blank_entry("x"), "withCount": 1, "winsWith": 1, "name": "Newest#1"}
    week.update(matchIds=["week"], resultMatchIds=["week"], lastSeen=99)
    week["timeline"] = [{"matchId": "week", "at": 99, "side": "with", "result": "victory"}]
    lobby_since = [{"matchId": "week", "at": 99, "teams": {"a": "Blue"}}]
    since_file = {"accounts": {"a": {"players": {"x": week}, "rosters": lobby_since}}}
    Path(_OLD).write_text(json.dumps(since_file), encoding="utf-8")
    for _ in range(2):
        _reopen()
        met = present(get_one("a", "x"))
        check((met["withCount"], met["winsWith"], met["name"]) == (293, 111, "Newest#1"), met)
        check(rosters_for("a")[-1]["matchId"] == "week")
        check(not Path(_OLD).exists() and len(list(tmp.glob("*.imported*"))) == 3)


def _check_locked() -> None:
    from unittest import mock

    _DB.pop(_PATH).close()
    whole = Path(_PATH).read_bytes()
    locked = sqlite3.OperationalError("locked")
    locked.sqlite_errorcode = sqlite3.SQLITE_BUSY
    with mock.patch(f"{__name__}._open", side_effect=locked):
        try:
            get_one(_ME, _MATE)
        except sqlite3.OperationalError:
            pass
        else:
            msg = "a locked log was replaced"
            raise AssertionError(msg)
    check(Path(_PATH).read_bytes() == whole and get_one("a", "x") is not None)
    _DB.pop(_PATH).close()


def _check_damaged(tmp: Path) -> None:
    """Damage a log of 300 players in each place that failed every later read."""
    import msvcrt
    from unittest import mock

    Path(_PATH).unlink()
    crowd = [{"puuid": f"p{n}", "team": "Red"} for n in range(300)]
    game = {"matchId": "m", "mode": "Unrated", "startedAt": 9000, "players": crowd}
    record_games("o", [game])
    with _db() as conn:
        _set_rosters("o", [{"matchId": "one"}, {"matchId": "L" * 20000}, {"matchId": "two"}])
        conn.execute("INSERT INTO cleared VALUES (5)")
        conn.execute("DELETE FROM players WHERE puuid >= 'p80'")
        conn.execute("CREATE TABLE gone AS SELECT * FROM players")
    with _db() as conn:
        conn.execute("DROP TABLE gone")
    _DB.pop(_PATH).close()
    whole = Path(_PATH).read_bytes()
    size_of = int.from_bytes(whole[16:18], "big")
    with contextlib.closing(sqlite3.connect(_PATH)) as conn:
        root = {
            n: (at - 1) * size_of
            for n, at in conn.execute("SELECT name, rootpage FROM sqlite_master")
        }
        # The definition says that the index is on another column than it is.
        conn.execute("PRAGMA writable_schema = ON")
        conn.execute("UPDATE sqlite_master SET sql = replace(sql, '(seen)', '(mates)')")
        conn.commit()
    astray = Path(_PATH).read_bytes()

    def spoiled(at: int, wrong: bytes) -> bytes:
        return whole[:at] + wrong + whole[at + len(wrong) :]

    page = b"\xff" * size_of
    # The list of lobbies is longer than a page here, and the rows that left
    # the log have left pages free.
    long_list = whole.rindex(b"L" * (size_of // 2)) // size_of * size_of
    free = (int.from_bytes(whole[32:36], "big") - 1) * size_of
    check(free > 0, "the log has no free page to damage")
    lost = {
        "owners": spoiled(root["owners"], page),
        "people": spoiled(root["players"], page),
        "definition": whole.replace(b"CREATE TABLE players", b"CREATE \xffABLE players"),
        "format": whole[:47] + b"\x09" + whole[48:],
        "other": b"not a database" * 100,
    }
    kept = {
        "cleared": spoiled(root["cleared"], page),
        "lobbies": spoiled(root["rosters"], page),
        "long lobbies": spoiled(long_list, page),
        "free page": spoiled(free, page),
        "index": astray,
        # The time of the clear, in a row whose header is empty, reads as NULL.
        "empty row": whole.replace(b"\x03\x01\x02\x01\x05", b"\x03\x01\x00\x01\x05"),
    }
    check(kept["empty row"] != whole, "the log has no row to empty")
    live = {
        "source": "local",
        "selfPuuid": "o",
        "mode": "Unrated",
        "players": [{"puuid": f"p{n}", "team": "Red" if n % 2 else "Blue"} for n in range(9)],
    }
    for name, damage in {**lost, **kept}.items():
        Path(_PATH).write_bytes(damage)
        with mock.patch(f"{__name__}.time.sleep"):
            check((get_one("o", "p7") is not None) == (name in kept), f"{name}: p7")
        check(name not in ("index", "free page") or _sound(_db()), f"{name}: not mended")
        check(record_games("o", [{**game, "matchId": "next"}]) == 300, f"{name}: no games go in")
        record_board({**live, "matchId": name})
        check(rosters_for("o")[-1]["matchId"] == name, f"{name}: no lobby goes in")
        aside = list(tmp.glob("encounters.db.unreadable-*"))
        check(len(aside) == (name in lost), f"{name}: {aside}")
        for path in aside:
            path.unlink()
        _DB.pop(_PATH).close()

    # One bad page of people costs those on it, and clearing still works.
    table_leaf = 13
    middle = next(
        at
        for at in range(size_of, len(whole), size_of)
        if whole[at] == table_leaf and b"p150" in whole[at : at + size_of]
    )
    Path(_PATH).write_bytes(spoiled(middle, page))
    with mock.patch(f"{__name__}.time.sleep"):
        read = 0
        for n in range(300):
            read += get_one("o", f"p{n}") is not None
        lobby = {**live, "matchId": "beside", "players": crowd[140:160]}
        record_board(lobby)
        added = record_games("o", [{**game, "matchId": "next"}])
    check(rosters_for("o")[-1]["matchId"] == "two", "a lobby of one team was kept")
    fresh = {**live, "matchId": "fresh", "players": [*live["players"], {"puuid": "p150"}]}
    record_board(fresh)
    check(rosters_for("o")[-1]["matchId"] == "fresh" and 100 < added < 300, added)
    check(100 < read < 299 and not list(tmp.glob("encounters.db.unreadable-*")), read)
    named = [{**p, "name": f"{p['puuid']}#1"} for p in crowd[:3]]
    for match_id in ("twice", "thrice"):
        record_games("o", [{**game, "matchId": match_id, "yourTeam": "Red", "players": named}])
    check(len(teammates("o")) == 3, "one bad page cost everybody you play with")
    copy = tmp / "encounters.db.unreadable-1"
    copy.write_text("names", encoding="utf-8")
    clear()
    check(get_one("o", "p7") is None and not copy.exists(), "a damaged log wasn't cleared")
    check(_cleared_at() > 0)
    _DB.pop(_PATH).close()

    # Lobbies that can't be read cost the people in the lobby nothing.
    Path(_PATH).write_bytes(whole)
    with mock.patch(f"{__name__}._rosters", side_effect=sqlite3.OperationalError("disk I/O")):
        record_board({**live, "matchId": "unread"})
    check("unread" in present(get_one("o", "p7"))["matchIds"], "the lobby list cost the people")
    _DB.pop(_PATH).close()

    Path(_PATH).write_bytes(whole.replace(b'"one"', b'"\xffne"'))
    check([r["matchId"] for r in rosters_for("o")][2:] == ["two"], "a wrong byte cost the lobbies")
    _DB.pop(_PATH).close()

    # A page that Windows won't let be read, like a bad sector.
    Path(_PATH).write_bytes(whole)
    with Path(_PATH).open("rb+") as held:
        held.seek(len(whole) // size_of // 2 * size_of)
        msvcrt.locking(held.fileno(), msvcrt.LK_NBLCK, 512)
        check(_db() is not None and not list(tmp.glob("encounters.db.unreadable-*")))
        held.seek(len(whole) // size_of // 2 * size_of)
        msvcrt.locking(held.fileno(), msvcrt.LK_UNLCK, 512)
    check(get_one("o", "p7") is not None, "a spot that didn't read cost the whole log")
    _DB.pop(_PATH).close()

    # The first page can't be read for a moment.
    Path(_PATH).write_bytes(whole)
    with Path(_PATH).open("rb+") as held:
        msvcrt.locking(held.fileno(), msvcrt.LK_NBLCK, 512)

        def let_go(_: float) -> None:
            held.seek(0)
            msvcrt.locking(held.fileno(), msvcrt.LK_UNLCK, 512)

        with mock.patch(f"{__name__}.time.sleep", side_effect=let_go) as waited:
            check(get_one("o", "p7") is not None, "one failed read cost the whole log")
        check(waited.call_count == 1 and not list(tmp.glob("encounters.db.unreadable-*")))

    left = [tmp / f"encounters.{name}" for name in ("db.unreadable-1", "json.imported", "json")]
    for path in left:
        path.write_text("names", encoding="utf-8")
    ahead = time.time() + 86400
    with mock.patch(f"{__name__}.time.time", return_value=ahead):
        clear()
    check(not any(path.exists() for path in left), "a cleared log left everybody's names")
    check(Path(_PATH).exists() and get_one("o", "p7") is None)
    still_there = {"accounts": {"o": {"players": {"p7": _blank_entry("p7")}}}}
    Path(_OLD).write_text(json.dumps(still_there), encoding="utf-8")
    _DB.pop(_PATH).close()
    check(get_one("o", "p7") is None, "a log that couldn't be deleted came back after a clear")
    today = int(time.time())
    slow = [{**game, "matchId": "before", "startedAt": (today - 60) * 1000}]
    with _db() as conn:
        conn.execute("UPDATE cleared SET at = ?", (today,))
    with mock.patch(f"{__name__}.time.time", return_value=today - 9000):
        check(record_games("o", slow) == 0, "a slow clock brought cleared people back")
    with _db() as conn:
        conn.execute("UPDATE cleared SET at = ?", (int(ahead),))
    check(_cleared(today) == today, "a clock that ran ahead held up the count")

    # Riot's times are two hours ahead of a slow clock, at the clear and after.
    scored = [{**p, "kills": 1} for p in crowd]
    evening = [{**game, "matchId": "evening", "startedAt": today * 1000, "players": scored}]
    with _db() as conn:
        conn.execute("DELETE FROM cleared")
    check(record_games("o", evening) == 300)
    with mock.patch(f"{__name__}.time.time", return_value=today - 7200):
        clear()
        clear()
        check(record_games("o", slow) == 0, "a clear under a slow clock didn't last")
    check(record_games("o", evening) == 0)

    with _db() as conn:
        conn.execute("DELETE FROM cleared")
    record_games("o", evening)
    broken = zlib.compress(json.dumps({"timeline": 5}).encode())
    with _db() as conn:
        conn.execute(
            "UPDATE players SET entry = ? WHERE puuid = (SELECT MIN(puuid) FROM players)", (broken,)
        )
    with mock.patch(f"{__name__}.time.time", return_value=today - 7200):
        clear()
        check(record_games("o", slow) == 0, "one broken entry undid a clear under a slow clock")

    # This PC's clock ran five hours ahead for one evening, and is right again.
    with mock.patch(f"{__name__}.time.time", return_value=today + 5 * 3600):
        record_board({**live, "matchId": "ahead"})
        record_games("o", [{**evening[0], "matchId": "ahead", "startedAt": (today + 1) * 1000}])
    with mock.patch(f"{__name__}.time.time", return_value=today + 60):
        clear()
    after = [{**evening[0], "matchId": "after", "startedAt": (today + 3600) * 1000}]
    check(record_games("o", after) == 300, "games after a clear waited for a clock that was wrong")


def _self_check() -> None:
    import tempfile
    from unittest import mock

    with tempfile.TemporaryDirectory() as tmp:
        mock.patch(f"{__name__}._PATH", str(Path(tmp) / "encounters.db")).start()
        mock.patch(f"{__name__}._OLD", str(Path(tmp) / "encounters.json")).start()
        mock.patch(f"{__name__}._DB", {}).start()
        try:
            _check_old_log()
            _check_counts()
            _check_past_games()
            _check_regulars()
            _check_cap()
            _check_dodged_and_late()
            _check_names()
            _check_new_agent()
            _check_clear(Path(tmp))
            _check_two_logs()
            _check_week_in_old_version(Path(tmp))
            _check_locked()
            _check_damaged(Path(tmp))
        finally:
            for conn in _DB.values():
                conn.close()
            mock.patch.stopall()
    print("encounter_log self-check OK (one count per lobby, sides kept apart, cap, last met)")


if __name__ == "__main__":
    # What the checks make fail stays out of the logs in .overseer.
    logging.disable()
    _self_check()
