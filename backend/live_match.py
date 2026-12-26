# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""The live board: who is in your match, their ranks, history, and parties."""

from __future__ import annotations

import time
from typing import Any

import board_cache
import lobby
import match_details
import match_rows
import player_stats
import ranks
import row_fill
import valapi
from acts import act_episode, prev_season_id, season_id
from agents import resolve_agent
from board import ONE_ROUND_MODES, assemble_player, finalize, rank_figures
from common import console_logger
from common.check import check, present
from common.riot import encode_private
from identity import (
    NAME_RETRY_SECS,
    fallback_name,
    level_from_history,
    resolve_identity,
    reveal_names,
)
from kept_matches import prune
from lookups import PLAYER_POOL, due
from match_lists import LISTED
from parties import match_parties
from read_depth import DEPTH, GAMES_READ, KEEP, TOLD
from riot_budget import BUDGET
from riot_chat import chat_presences
from vconstants import STATES, map_name_from_path
from your_client import IN_MATCH, PARTY, SEEN, YourClient, heard_lately

# Riot's folder for each mode a custom match can be in, as its queue. A custom
# match has no queue of its own, and the modes left out have rounds.
_CUSTOM_MODES = {
    "bomb": "custom",
    "deathmatch": "deathmatch",
    "gungame": "ggteam",
    "hurm": "hurm",
    "snowballfight": "snowball",
}

_log = console_logger("reveal")


def set_depth(games: int, days: int = 30, keep: int = 14) -> None:
    """Read `games` games for each row from now on, the nearest choice the window offers."""
    before = dict(DEPTH)
    KEEP["days"] = max(0, keep)
    TOLD.set()
    DEPTH.update(games=min(GAMES_READ, key=lambda g: abs(g - games)), days=max(0, days))
    if DEPTH["days"] != before["days"]:
        player_stats.forget()
        # Which queue a list was read from depends on the days too.
        LISTED.clear()
        match_rows.read_all_again()
        lobby.read_all_again()
    if before != DEPTH:
        board_cache.drop_lobby()
    # Last, since it looks at up to 400 files, and a match restored meanwhile
    # is compared with the settings.
    prune()


def forget_lists() -> None:
    """Ask Riot again for the lobby, its match lists, and its ranks, on the next board."""
    board_cache.drop_lobby()
    LISTED.clear()
    ranks.RANKS.clear()


def _note_state(state: str, me: str = "") -> None:
    was = SEEN["state"]
    # Straight into the next agent select when no board was built in between.
    ended = was == "INGAME" and state != "INGAME"
    dodged = was == "PREGAME" and state == "MENUS"
    if ended:
        # It stands in for a board that can't be built, and that match is over.
        board_cache.LAST["board"] = None
        LISTED.clear()
        last, meta = next(iter(match_rows.META.items()), ("", {}))
        SEEN.update(
            left=time.time(), last=last, queue=meta.get("queue", ""), who=meta.get("who", ())
        )
    if dodged:
        ranks.dodged(SEEN["me"])
    if ended or dodged:
        match_rows.ENDED.update(match_rows.META)
        match_details.trim_read()
    if state in IN_MATCH and (ended or was not in IN_MATCH):
        SEEN["matched"] = time.time()
    if state != "INGAME":
        SEEN["score"] = None
    SEEN.update(state=state, me=me)
    # Room is held back for the players still to come. That is your team once
    # a match is found, then the enemies, who can load in half a minute after
    # it when everybody locks in fast. Once the match is on, everybody is
    # here, and its board holds room for those not read yet.
    if state != "INGAME":
        BUDGET.keep_for_first_reads(5)


def build_scoreboard(you: YourClient) -> dict[str, Any]:
    """Return the board: the lobby in menus, or every player in agent select or a match."""
    presences = chat_presences(you.auth)
    state = you.game_state(presences)
    _note_state(state, you.puuid)
    if state == "MENUS":
        return _menus_board(you, presences)
    current = _current_match(you, state)
    if not current:
        return board_cache.held() or _empty_board(state)
    listed, match_id, map_id, queue, custom = current
    puuids = [p["Subject"] for p in listed]
    if state == "PREGAME":
        BUDGET.keep_for_first_reads(max(5, len(puuids)))
    meta = match_rows.meta_for(match_id)
    meta.update(queue=queue.lower(), who=puuids)
    names = _match_names(you.auth, meta, puuids)
    weapons = _match_weapons(you.auth, meta, state, match_id)
    parties, told = match_parties(you, listed, presences, meta, custom=custom)
    acts = (season_id(you.auth), prev_season_id(you.auth))
    found = list(
        PLAYER_POOL.map(lambda p: _player_entry(you.auth, p, match_id, acts, names), listed)
    )
    owed = [puuid for puuid, got in zip(puuids, found, strict=True) if match_rows.kd_owed(got[0])]
    if state == "INGAME":
        BUDGET.keep_for_first_reads(sum(match_rows.short_of_five(got[0]) for got in found))
    if owed:
        row_fill.spawn(you.auth, match_id, owed)
    players = [
        _match_row(
            you,
            p,
            got,
            state=state,
            number=number,
            party=parties.get(p["Subject"]),
            weapons=weapons.get(p["Subject"].lower(), []),
        )
        for number, (p, got) in enumerate(zip(listed, found, strict=True), 1)
    ]
    team_of = {p["Subject"]: p.get("TeamID") for p in listed}
    board = finalize(
        players,
        state=state,
        source="local",
        self_team=next((p["TeamID"] for p in listed if p["Subject"] == you.puuid), "Blue"),
        map_name=map_name_from_path(map_id),
        queue=queue,
        match_id=match_id,
        score=_score(you, presences, team_of, queue) if state == "INGAME" else None,
    )
    board["custom"] = custom
    board["riotRequests"] = you.auth.req_count
    board["partyTold"] = sorted(told)
    board["reading"] = match_rows.reading_of(match_id, puuids)
    match_rows.save(match_id, puuids)
    board_cache.LAST.update(board=board, at=time.time())
    return board


def _menus_board(you: YourClient, presences: list[Any]) -> dict[str, Any]:
    board_cache.LAST["board"] = None
    # No presences at all is chat being down, and not a closed game.
    is_open = you.valorant_open(presences) or (not presences and heard_lately())
    queue = you.queue_status() if is_open else {}
    board = dict(lobby.build(you, presences, queue.get("map")))
    if not is_open:
        # Signed in to the Riot client with VALORANT closed or still
        # starting. Your own row needs only the client's tokens, so it
        # shows now, and the party fills in once the game is up.
        return {**board, "stateLabel": "Signed In", "waiting": "game"}
    board["queue"] = queue
    if not board.get("players"):
        board["waiting"] = "game"
    return board


def _empty_board(state: str) -> dict[str, Any]:
    board: dict[str, Any] = {
        "state": state,
        "stateLabel": STATES.get(state, state),
        "source": "local",
        "players": [],
        "teams": {},
    }
    if state in IN_MATCH:
        # In a match Riot's servers don't have the players of yet.
        board.update(state="MENUS", stateLabel=STATES["MENUS"], waiting="match")
    return board


def _current_match(
    you: YourClient, state: str
) -> tuple[list[dict[str, Any]], str, str, str, bool] | None:
    # The players, the match, the map, the queue, and whether it's a custom match.
    if state not in IN_MATCH:
        return None
    where = "core-game" if state == "INGAME" else "pregame"
    mid = you.auth.glz_get(f"/{where}/v1/players/{you.puuid}").get("MatchID")
    if not mid:
        return None
    match = you.auth.glz_get(f"/{where}/v1/matches/{mid}")
    found = _players_of(match, state)
    return None if found is None else (found[0], mid, match.get("MapID", ""), *found[1:])


def _players_of(match: dict[str, Any], state: str) -> tuple[list[dict[str, Any]], str, bool] | None:
    # The players, the queue, and whether it's a custom match.
    if state == "INGAME":
        players = match.get("Players") or []
        queue = (match.get("MatchmakingData") or {}).get("QueueID") or ""
    else:
        ally = match.get("AllyTeam") or {}
        side = ally.get("TeamID", "Blue")
        players = [{**p, "TeamID": side} for p in ally.get("Players") or []]
        queue = match.get("QueueID") or ""
    # Riot's error answers have no players, and every match has some.
    if not players:
        return None
    if queue:
        return players, queue, False
    folders = str(match.get("ModeID") or match.get("Mode") or "").lower().split("/")
    return players, next((q for m, q in _CUSTOM_MODES.items() if m in folders), ""), True


def _match_names(auth: Any, meta: dict[str, Any], puuids: list[str]) -> dict[str, str]:
    names = meta.get("names") or {}
    missing = [p for p in puuids if not names.get(p)]
    asked = meta.setdefault("names_asked", set())
    # The enemies are listed only once the match starts, and one teammate
    # without a name doesn't hold them back.
    if not asked.issuperset(missing) or (missing and due(meta.get("name_retry_at", 0.0))):
        asked.update(missing)
        names = meta["names"] = names | reveal_names(auth, missing)
        if not all(names.get(p) for p in puuids):
            meta["name_retry_at"] = time.time() + NAME_RETRY_SECS
    return names


def _match_weapons(auth: Any, meta: dict[str, Any], state: str, match_id: str) -> dict[str, Any]:
    have: dict[str, Any] = meta.get("loadouts") or {}
    if meta.get("loadouts_for") == state and (
        all(have.get(p.lower()) for p in meta["who"]) or not due(meta.get("loadouts_retry_at", 0.0))
    ):
        return have
    # Without the weapon list every loadout comes out empty.
    got = {p: w for p, w in _loadouts(auth, state, match_id).items() if w}
    # Somebody still loading in may not be in the first answer.
    meta["loadouts_retry_at"] = time.time() + NAME_RETRY_SECS
    if got:
        have = meta["loadouts"] = {**have, **got}
        meta["loadouts_for"] = state
    return have


def _loadouts(auth: Any, state: str, match_id: str) -> dict[str, Any]:
    where = "core-game" if state == "INGAME" else "pregame"
    weapons: dict[str, list[Any]] = {}
    try:
        answer = auth.glz_get(f"/{where}/v1/matches/{match_id}/loadouts")
        for entry in answer.get("Loadouts") or []:
            inner = (entry.get("Loadout", entry) if state == "INGAME" else entry) or {}
            who = (entry.get("Subject") or inner.get("Subject") or "").lower()
            items = inner.get("Items") or (inner.get("Loadout") or {}).get("Items") or {}
            if who and items:
                weapons[who] = valapi.loadout_weapons(items)
    except Exception as e:
        _log(f"loadouts failed for match {match_id[:8]}: {type(e).__name__}: {e}")
    return weapons


def _player_entry(
    auth: Any,
    p: dict[str, Any],
    match_id: str,
    acts: tuple[str | None, str | None],
    names: dict[str, str],
) -> tuple[dict[str, Any], str, int, bool]:
    puuid = p["Subject"]
    entry = match_rows.row(match_id, puuid)
    if entry is None:
        entry = _new_entry(auth, puuid, acts)
        match_rows.put_row(match_id, puuid, entry)
    else:
        _ask_rank_again(auth, puuid, entry, acts)
        match_rows.read_unnamed(entry)
    name, level, hidden = resolve_identity(puuid, names, p.get("PlayerIdentity") or {})
    if (level or 0) <= 0:
        level = level_from_history(auth, puuid) or level
    return entry, name, level, hidden


def _new_entry(auth: Any, puuid: str, acts: tuple[str | None, str | None]) -> dict[str, Any]:
    rank = ranks.rank_info(auth, puuid, *acts)
    entry = {
        "rk": rank,
        "prev": rank.get("prev", 0),
        "kd": None,
        "hs": None,
        "rr_earned": None,
        "kd_done": False,
    }
    # Without the act Riot wasn't asked, so the next board does.
    if not rank.get("ok") and acts[0]:
        entry["rank_at"] = time.time()
    return entry


def _ask_rank_again(
    auth: Any, puuid: str, entry: dict[str, Any], acts: tuple[str | None, str | None]
) -> None:
    asked = time.time() - entry.get("rank_at", 0.0)
    if entry["rk"].get("ok") or 0 <= asked <= 10.0:
        return
    rank = ranks.rank_info(auth, puuid, *acts)
    # A tier from their games doesn't replace a whole rank, which
    # is the only kind with a peak.
    tier_only = rank["tier"] is not None and entry["rk"].get("peak") is None
    if rank["peak"] is not None or tier_only:
        entry["rk"], entry["prev"] = rank, rank.get("prev", 0)
    if not rank.get("ok") and acts[0]:
        entry["rank_at"] = time.time()


def _match_row(
    you: YourClient,
    p: dict[str, Any],
    found: tuple[dict[str, Any], str, int, bool],
    *,
    state: str,
    number: int,
    party: dict[str, Any] | None,
    weapons: list[Any],
) -> dict[str, Any]:
    puuid = p["Subject"]
    ident = p.get("PlayerIdentity") or {}
    entry, name, level, hidden = found
    unnamed = name == fallback_name(puuid)
    if unnamed:
        agent = (resolve_agent(p.get("CharacterID") or "") or {}).get("name")
        name = agent if state != "PREGAME" and agent else f"Player {number}"
    rank = entry["rk"]
    return assemble_player(
        puuid=puuid,
        name=name,
        name_hidden=unnamed and bool(ident.get("Incognito", False)),
        team=p.get("TeamID", "Blue"),
        is_self=puuid == you.puuid,
        agent_id=_agent_picked(p, state),
        selection=p.get("CharacterSelectionState") if state == "PREGAME" else None,
        **rank_figures(rank),
        prev_tier=entry["prev"],
        kd=entry["kd"],
        hs=entry["hs"],
        level=level,
        level_hidden=hidden,
        party=party,
        skin=next((w["skin"] for w in weapons if w["weapon"] == "Vandal" and w.get("skin")), None),
        weapons=weapons,
        peak_act=act_episode(you.auth, rank.get("peak_season")),
        rr_earned=entry.get("rr_earned"),
        rr_actual=entry.get("rr_actual"),
        intel=entry.get("intel"),
        stopped=entry.get("deep_stopped"),
        no_games=bool(entry.get("kd_done")) and entry["kd"] is None,
        player_card=valapi.player_card(ident.get("PlayerCardID")),
        title=valapi.title_text(ident.get("PlayerTitleID")),
    )


def _agent_picked(p: dict[str, Any], state: str) -> str:
    # In agent select Riot sends an agent they only hover over the same way.
    locked = p.get("CharacterSelectionState") == "locked"
    return str(p.get("CharacterID") or "") if state != "PREGAME" or locked else ""


def _score(
    you: YourClient, presences: list[Any], team_of: dict[str, Any], queue: str
) -> dict[str, Any] | None:
    score = you.match_score(presences)
    if not score:
        return None
    score = _from_your_side(score, team_of.get(you.puuid), team_of.get(PARTY["owner"]))
    if queue.lower() in ONE_ROUND_MODES:
        score["round"] = None
    return score


def _from_your_side(score: dict[str, Any], me: Any, owner: Any) -> dict[str, Any]:
    # The score is counted from the party owner's side, who can be on the
    # other team in a custom match. An owner who only watches is on neither,
    # and when you do, Blue is drawn as your side.
    if {"Red" if me == "Red" else "Blue", owner} == {"Red", "Blue"}:
        return {**score, "ally": score["enemy"], "enemy": score["ally"]}
    return score


def _presence(puuid: str, *, valid: bool = True, **private: Any) -> dict[str, Any]:
    encoded = encode_private({"isValid": valid, **private})
    return {"puuid": puuid, "product": "valorant", "private": encoded}


def _playing(ally: int = 0, enemy: int = 0) -> dict[str, Any]:
    return {
        "sessionLoopState": "INGAME",
        "partyOwnerMatchScoreAllyTeam": ally,
        "partyOwnerMatchScoreEnemyTeam": enemy,
    }


def _bare() -> tuple[YourClient, Any]:
    from unittest import mock

    auth = mock.Mock(puuid="me", shard="na", req_count=0)
    auth.pd_get.return_value = {"errorCode": "RATE_LIMITED", "status": 429}
    auth.pd_put.return_value = []
    return YourClient(auth), auth


def _built(you: YourClient, chat: list[Any], season: str | None = "s1") -> dict[str, Any]:
    from unittest import mock

    import your_client

    your_client.GLZ_STATE["at"] = 0.0
    with (
        mock.patch(f"{__name__}.chat_presences", return_value=chat),
        mock.patch("riot_chat.own_private", return_value=None),
        mock.patch.object(row_fill, "spawn"),
        mock.patch(f"{__name__}.season_id", return_value=season),
        mock.patch(f"{__name__}.prev_season_id", return_value=None),
        mock.patch("lobby.season_id", return_value=season),
        mock.patch("lobby.prev_season_id", return_value=None),
        mock.patch("lobby.act_episode", return_value=None),
    ):
        return build_scoreboard(you)


def _check_setting() -> None:
    from unittest import mock

    row = {"deep": 20, "kd": 1.5, "kd_done": True}
    none = {"kd": None, "kd_done": True}
    match_rows.put_row("m", "p", row)
    match_rows.put_row("m", "none", none)
    set_depth(20)
    check(row["deep"] == 20, row)
    set_depth(20, days=7)
    check((row["kd"], row["deep"]) == (1.5, 0), "the figures went before the new ones came")
    check(not none["kd_done"], "nobody asked again about a row with no games")
    set_depth(20)
    # The window sends its settings after any change, to Games or not.
    for games, dropped in ((20, False), (5, True)):
        board_cache.LOBBY["board"] = {}
        set_depth(games)
        check((board_cache.LOBBY["board"] is None) == dropped, games)
    stored: list[Any] = []
    with mock.patch(f"{__name__}.prune", side_effect=lambda: stored.append({**DEPTH})):
        set_depth(10, days=7)
    check(stored == [{"games": 10, "days": 7}], "files were looked at before Within was stored")
    for games, keep, stored_as in ((4, 14, (5, 14)), (20, 0, (20, 0)), (20, -1, (20, 0))):
        TOLD.clear()
        set_depth(games, keep=keep)
        check((DEPTH["games"], KEEP["days"]) == stored_as and TOLD.is_set(), (games, keep))
    set_depth(20)


def _check_states() -> None:
    LISTED["kept"] = (["m1"], "competitive", time.time())
    for state in ("PREGAME", "INGAME", "INGAME"):
        _note_state(state)
    check("kept" in LISTED)
    _note_state("MENUS")
    check("kept" not in LISTED, LISTED)
    # You sign out right after a dodge, and another account's rank is read.
    with _patched_dodges() as dodges:
        _note_state("PREGAME", "me")
        _note_state("MENUS", "other")
        check(dodges == ["me"], dodges)
    SEEN.update(left=0.0, last="", queue="", who=())


def _patched_dodges() -> Any:
    import contextlib
    from unittest import mock

    @contextlib.contextmanager
    def patched() -> Any:
        found: list[str] = []
        with mock.patch.object(ranks, "dodged", side_effect=found.append):
            yield found

    return patched()


def _check_answers() -> None:
    from unittest import mock

    for state in ("INGAME", "PREGAME"):
        check(_players_of({"errorCode": "RATE_LIMITED", "status": 429}, state) is None, state)
    bomb = {"Players": [{"Subject": "me"}], "ModeID": "/Game/GameModes/Bomb/BombGameMode.B_C"}
    check(_players_of(bomb, "INGAME") == ([{"Subject": "me"}], "custom", True))
    hover = {"CharacterID": "jett", "CharacterSelectionState": "selected"}
    check(not _agent_picked(hover, "PREGAME") and _agent_picked(hover, "INGAME") == "jett")
    check(_agent_picked({**hover, "CharacterSelectionState": "locked"}, "PREGAME") == "jett")
    check(_from_your_side({"ally": 7, "enemy": 3}, "Neutral", "Red") == {"ally": 3, "enemy": 7})
    empty = mock.Mock()
    empty.glz_get.return_value = {"Loadouts": None}
    check(_loadouts(empty, "INGAME", "m") == {}, "null loadouts")


class _Match:
    # A match server and a party service, whose answers a check can change.
    def __init__(self, players: list[dict[str, Any]], match_id: str) -> None:
        self.match: dict[str, Any] = {
            "MatchmakingData": {"QueueID": "competitive"},
            "Players": players,
        }
        self.here: dict[str, Any] = {"MatchID": match_id}
        self.party: list[dict[str, Any]] = []

    def answer(self, path: str) -> dict[str, Any]:
        if "/parties/" in path:
            return {"Members": self.party}
        return self.match if "/matches/" in path else self.here


def _check_match() -> None:
    from unittest import mock

    you, auth = _bare()
    ids = ["me", "mate", "foe", "caster"]
    teams = ["Red", "Red", "Blue", "Neutral"]
    riot = _Match([{"Subject": s, "TeamID": t} for s, t in zip(ids, teams, strict=True)], "board-1")
    riot.match["ModeID"] = "/Game/GameModes/HURM/HURMGameMode.HURMGameMode_C"
    auth.glz_get.side_effect = riot.answer

    def owned_by(owner: str) -> None:
        riot.party = [{"Subject": s, "IsOwner": s == owner} for s in ids]

    def chat(**party: Any) -> list[dict[str, Any]]:
        in_party = {"partyId": "pp", "partySize": 3, **party}
        return [_presence("me", partyPresenceData=in_party, matchPresenceData=_playing(7, 3))]

    owned_by("mate")
    first = _built(you, chat())
    row = next(p for p in first["players"] if p["puuid"] == "mate")
    check(first["score"] == {"ally": 7, "enemy": 3, "round": 11}, first["score"])
    check(row["party"]["size"] == 4 and first["winProb"] is None, (row["party"], first["winProb"]))
    check(first["teamStats"]["Red"]["avgRank"] is None, "ranks nobody has read average Unranked")

    # Chat drops, and nothing about the match is taken back.
    quiet = _built(you, [])
    kept = next(p for p in quiet["players"] if p["puuid"] == "mate")
    check(quiet["score"] == first["score"] and kept["party"] == row["party"], quiet["score"])

    # A custom match is one party on both teams, and its score is the owner's.
    riot.match["MatchmakingData"] = {}
    owned_by("foe")
    everybody = chat(partyVersion=2)
    everybody.append({**everybody[0], "puuid": "foe"})
    custom = _built(you, everybody)
    check(all(p["party"] is None for p in custom["players"]), "a custom lobby read as a party")
    check(custom["score"] == {"ally": 3, "enemy": 7, "round": None}, custom["score"])
    riot.match["MatchmakingData"] = {"QueueID": "skirmish2v2"}
    check(_built(you, everybody)["score"]["round"] == 11, "a mode with rounds lost its round")
    riot.match["MatchmakingData"] = {}
    owned_by("caster")
    watched = _built(you, chat(partyVersion=3))
    check(watched["score"]["ally"] == 7, "an owner who only watches turned the score round")
    # A new party's owner isn't known while its lookup fails.
    owned_by("foe")
    _built(you, chat(partyVersion=4))
    with mock.patch.object(
        auth, "glz_get", side_effect=lambda p: {} if "/part" in p else riot.answer(p)
    ):
        moved = _built(you, chat(partyId="other"))
    check(moved["score"]["ally"] == 7, "the last party's owner turned the score round")

    _note_state("MENUS")
    check(SEEN["last"] == "board-1" and list(SEEN["who"]) == ids, SEEN)


def _check_chat_down() -> None:
    from unittest import mock

    you, auth = _bare()
    everyone = ["me", "ex", "f1", "f2"]
    riot = _Match([{"Subject": s, "TeamID": "Red"} for s in everyone], "chat-1")
    riot.party = [{"Subject": "me", "IsOwner": True}]
    auth.glz_get.side_effect = riot.answer

    def in_party(puuid: str, party: str, size: int) -> dict[str, Any]:
        said = {"partyId": party, "partySize": size}
        return _presence(puuid, partyPresenceData=said, matchPresenceData=_playing())

    def rows(
        chat: list[Any], season: str | None = "s1"
    ) -> tuple[dict[str, Any], dict[str, dict[str, Any]]]:
        made = _built(you, chat, season)
        return made, {p["puuid"]: p for p in made["players"]}

    def last_game(*players: dict[str, Any]) -> None:
        details = {"matchInfo": {"seasonId": "s1"}, "players": list(players)}
        match_details.DETAILS.put("lg", details)

    def ranks_asked(puuid: str = "") -> bool:
        return any(f"/mmr/v1/players/{puuid}" in str(c) for c in auth.pd_get.call_args_list)

    old = [{"subject": s, "partyId": "old", "competitiveTier": 12} for s in ("me", "ex")]
    last_game(*old)
    SEEN.update(state="INGAME", score=None)
    LISTED["me"] = (["lg"], "competitive", time.time())
    alone = in_party("me", "mp", 1)
    friends = [in_party(f, "ff", 2) for f in ("f1", "f2")]

    # The first board comes before the act list, and the next one asks for ranks.
    rows([alone, *friends], season=None)
    check(not ranks_asked(), "no act to read")
    for chat in ([alone, *friends], []):
        made, by = rows(chat)
        check(made["partyTold"] == ["f1", "f2", "me"], (chat, made["partyTold"]))
        check(by["me"]["party"] is None, "a party from an earlier game, though you're alone")
        check(by["f1"]["party"]["size"] == 2, (chat, by))
    check(ranks_asked("f1"), "a rank waited")

    # Two friends still in the party of their last game, with two who may have
    # left it since.
    last_game(*({"subject": s, "partyId": "ff"} for s in everyone))
    PARTY.update(id="", members=[])
    match_rows.META["chat-1"].pop("parties")
    made, by = rows(friends)
    check(present(by["f1"]["party"])["size"] == 2 and by["me"]["party"] is None, by)
    match_rows.META["chat-1"].pop("parties")
    # Somebody joined your party during the match.
    last_game(*old)
    riot.party.append({"Subject": "late"})
    made, by = rows([in_party("me", "mp", 2)])
    riot.party.pop()
    check(made["partyTold"] == ["me"] and by["me"]["party"] is None, made["partyTold"])

    # A rank on show isn't swapped for the tier alone, and a row without games
    # has nothing left to read.
    full = {"tier": 12, "rr": 63, "lb": 0, "peak": 15, "wr": 50, "games": 9, "prev": 0}
    mine = present(match_rows.row("chat-1", "me"))
    mine.update(rk={**full, "ok": False}, rank_at=0.0, kd_done=True)
    _, by = rows([alone])
    check((by["me"]["rr"], by["me"]["readsReady"]) == (63, True), by["me"])
    check(not by["f1"]["readsReady"], "a row still to be read")

    riot.match["MatchmakingData"] = {}
    made, by = rows([_presence("me", valid=False), *friends])
    check(made["custom"] and all(p["party"] is None for p in by.values()), by)

    # Straight from a match into agent select, with no board in between.
    check(board_cache.LAST["board"] is not None)
    _note_state("PREGAME")
    check(board_cache.LAST["board"] is None, "a match that ended stood in for agent select")
    check(SEEN["last"] == "chat-1" and "me" not in LISTED and "chat-1" in match_rows.ENDED)
    check(SEEN["matched"] >= SEEN["left"] > 0, SEEN)

    # Chat goes down in the menus, first without a match and then with one.
    SEEN["state"] = "MENUS"
    board_cache.LOBBY.update(key=None, board=None)
    riot.here = {"httpStatus": 404}
    you.own_party([alone])
    with mock.patch("your_client.game_running", return_value=True) as is_open:
        made, _ = rows([])
        check(made["state"] == "MENUS" and "waiting" not in made, "chat being down closed the game")
        is_open.return_value = False
        check(rows([])[0].get("waiting") == "game", "the Riot Client alone passed for VALORANT")
    riot.here = {"MatchID": "chat-2"}
    check(rows([])[0]["state"] == "INGAME", "a match found while chat was down never showed")


def _check_asked_again() -> None:
    from unittest import mock

    you, auth = _bare()
    everyone = ["me", "ex", "f1", "f2"]
    riot = _Match([{"Subject": s, "TeamID": "Red"} for s in everyone], "names-1")
    riot.party = [{"Subject": "me", "IsOwner": True}]
    auth.glz_get.side_effect = riot.answer
    in_party = {"partyId": "mp", "partySize": 1}
    chat = [_presence("me", partyPresenceData=in_party, matchPresenceData=_playing())]
    _built(you, chat)

    # A teammate without a name doesn't hold back players nobody asked about.
    auth.pd_put.reset_mock()
    meta = match_rows.META["names-1"]
    meta.update(names={"me": "Me#1", "ex": "Ex#1"}, names_asked={"f1"})
    meta["name_retry_at"] = time.time() + 60
    _built(you, chat)
    check(auth.pd_put.called, "the enemies' names waited for a teammate's")
    auth.pd_put.reset_mock()
    _built(you, chat)
    check(not auth.pd_put.called, "asked again before the wait was over")

    # The first loadouts miss somebody who is still loading in.
    gun = [{"weapon": "Vandal"}]
    answers = [{"me": gun}, dict.fromkeys(("ex", "f1", "f2"), gun)]
    with mock.patch(f"{__name__}._loadouts", side_effect=answers) as sent:
        for ago, seen in ((0, 1), (0, 1), (60, 4), (60, 4)):
            meta["loadouts_retry_at"] = meta.get("loadouts_retry_at", 0.0) - ago
            armed = sum(bool(p["weapons"]) for p in _built(you, chat)["players"])
            check(armed == seen, (ago, seen, armed))
        check(sent.call_count == 2, sent.call_args_list)


def _check_room_held() -> None:
    # Deeper reads leave room for the enemies until each has five games.
    you, auth = _bare()
    listed = [{"Subject": s, "TeamID": "Blue" if s == "me" else "Red"} for s in ("me", "x", "y")]
    match = _Match(listed, "room")
    auth.glz_get.side_effect = match.answer
    chat = [_presence("me", matchPresenceData=_playing())]
    for marks, held in (
        ({}, 3),
        ({"kd": 1.0, "kd_done": True}, 3),
        ({"kd_full": True}, 0),
        ({"kd": None, "kd_full": False}, 0),
    ):
        for p in ("me", "x", "y"):
            (match_rows.row("room", p) or {}).update(marks)
        _built(you, chat)
        check(BUDGET.minute.reserve == held, (held, BUDGET.minute.reserve))
    _note_state("MENUS")
    check(BUDGET.minute.reserve == 5, "no room was held for the next match")


def _check_sign_in(folder: str) -> None:
    from pathlib import Path
    from types import SimpleNamespace
    from unittest import mock

    import requests
    import riot_client

    # The lookups that carry your tokens go over TLS that is checked, and a
    # version is always sent.
    local = object.__new__(riot_client.LocalAuth)
    local.pd_url, local.kept_headers, local.req_count = "https://pd.na.a.pvp.net", {"A": "b"}, 0
    with mock.patch.object(requests.Session, "put") as put:
        put.return_value.json.return_value = []
        local.pd_put("/name-service/v2/players", ["me"])
    check(put.call_args.kwargs.get("verify", True) is True, put.call_args)

    shooter_log = Path(folder) / "ShooterGame.log"
    shooter_log.write_text("CI server version: \n", encoding="utf-8")
    down = requests.ConnectionError("down")
    for answer, version in (
        ({"side_effect": down}, "release-09.00"),
        (
            {"return_value.json.return_value": {"data": {"riotClientVersion": "release-10.00"}}},
            "release-10.00",
        ),
    ):
        with (
            mock.patch("riot_log.log_path", return_value=shooter_log),
            mock.patch("riot_client._VERSION", SimpleNamespace(run=None, sure=False, name=None)),
            mock.patch.object(local, "local_get", side_effect=down),
            mock.patch.object(requests, "get", **answer),
        ):
            check(local.client_version() == version, local.client_version())


def _self_check(folder: str) -> None:
    _check_setting()
    _check_states()
    _check_answers()
    _check_match()
    PARTY.update(id="", seen=None, at=0.0, heard=0.0, members=[], owner="")
    match_rows.META.clear()
    _check_chat_down()
    _check_asked_again()
    _check_room_held()
    _check_sign_in(folder)
    print(
        "live_match self-check OK (settings, match picked up, custom matches, chat being down, "
        "failed lookups retried, name service over TLS)"
    )


if __name__ == "__main__":
    import tempfile
    from pathlib import Path
    from unittest import mock

    import encounter_log

    # Everything it writes goes here, and nothing of the player's is read.
    with (
        tempfile.TemporaryDirectory() as scratch,
        mock.patch("kept_matches._DIR", Path(scratch) / "matches"),
        mock.patch.object(match_rows, "_FILE", f"{scratch}/match.json"),
        mock.patch.object(encounter_log, "regulars", return_value=set()),
        mock.patch.object(BUDGET, "file", f"{scratch}/budget.json"),
        mock.patch("match_details.names_known", return_value=True),
    ):
        _self_check(scratch)
