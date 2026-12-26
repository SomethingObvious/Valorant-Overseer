# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What a match detail says about each player, round by round."""

from __future__ import annotations

from collections import Counter
from typing import Any

import valapi
from common.check import check

# Three seconds is the trade window the public trackers settle on. Riot does
# not publish one.
_TRADE_WINDOW_MS = 3000
# The spike goes off this long after the plant, and a round with no plant lasts this long.
_SPIKE_MS = 45_000
_ROUND_MS = 100_000

SIDES = ("attack", "defense")
# A match detail numbers its rounds from 0.
PISTOL_ROUNDS = (0, 12)


def filler(rr: dict[str, Any]) -> bool:
    """Whether a round is one Riot adds after a surrender, with nobody killed in it."""
    return rr.get("roundResult") == "Surrendered" and not any(
        isinstance(ps, dict) and ps.get("kills") for ps in rr.get("playerStats") or []
    )


def real_rounds(md: dict[str, Any]) -> list[dict[str, Any]]:
    """Return the rounds that were played, without a surrender's filler."""
    return [r for r in md.get("roundResults") or [] if isinstance(r, dict) and not filler(r)]


def rounds_played(md: dict[str, Any]) -> int:
    """Return how many rounds a match ran to, at least one."""
    if md.get("roundResults"):
        return max(1, len(real_rounds(md)))
    teams = [t for t in md.get("teams") or [] if isinstance(t, dict)]
    return sum(int(t.get("roundsWon") or 0) for t in teams) or 1


def _blank() -> dict[str, Any]:
    return {
        "damage": 0,
        "spent": 0,
        "kast": 0,
        "firstBloods": 0,
        "firstDeaths": 0,
        "headshots": 0,
        "bodyshots": 0,
        "legshots": 0,
        "plants": 0,
        "defuses": 0,
        "clutches": 0,
        "clutchesLost": 0,
        "multiKills": {2: 0, 3: 0, 4: 0, 5: 0},
        "weapons": {},
    }


class _Fights:
    """Who killed whom in one round, and who was there."""

    def __init__(self) -> None:
        self.kills: list[dict[str, Any]] = []
        self.present: set[str] = set()
        self.away: set[str] = set()
        self.died: set[str] = set()
        self.assisted: set[str] = set()
        self.killed_by: dict[str, str] = {}
        self.killed_at: dict[str, int] = {}
        self.kills_of: Counter[str] = Counter()

    def traded(self, puuid: str) -> bool:
        killer = self.killed_by.get(puuid)
        avenged = self.killed_at.get(killer) if killer is not None else None
        return avenged is not None and 0 <= avenged - self.killed_at[puuid] <= _TRADE_WINDOW_MS


class _Tally:
    """Every player's totals over a match, added up a round at a time."""

    def __init__(self, md: dict[str, Any]) -> None:
        self.out: dict[str, dict[str, Any]] = {}
        self.teams = {
            str(p["subject"]): str(p["teamId"])
            for p in md.get("players") or []
            if isinstance(p, dict) and p.get("subject") and p.get("teamId")
        }
        self.listed = False

    def slot(self, puuid: str) -> dict[str, Any]:
        return self.out.setdefault(puuid, _blank())

    def friendly(self, one: Any, other: Any) -> bool:
        # Riot files a death to the spike or a fall as the victim's own kill,
        # with the damage as damage they dealt.
        side = self.teams.get(str(one))
        return one == other or bool(side and side == self.teams.get(str(other)))

    def add(self, rr: dict[str, Any]) -> None:
        """Add one round."""
        fights = _Fights()
        for ps in rr.get("playerStats") or []:
            if sub := ps.get("subject"):
                fights.present.add(sub)
                if ps.get("wasAfk"):
                    fights.away.add(sub)
                self._add_damage(ps, sub)
                for kill in ps.get("kills") or []:
                    self._add_kill(kill, sub, fights)
        self._add_spike(rr, "bombPlanter", "plants")
        self._add_spike(rr, "bombDefuser", "defuses")
        self._add_clutches(rr, fights)
        self._add_duels(fights)
        for sub in fights.present:
            survived = sub not in fights.died and sub not in fights.away
            helped = fights.kills_of[sub] or sub in fights.assisted
            if helped or survived or fights.traded(sub):
                self.slot(sub)["kast"] += 1

    def _add_damage(self, ps: dict[str, Any], sub: str) -> None:
        entry = self.slot(sub)
        for dmg in ps.get("damage") or []:
            self.listed = True
            if not self.friendly(sub, dmg.get("receiver")):
                for key in ("damage", "headshots", "bodyshots", "legshots"):
                    entry[key] += int(dmg.get(key) or 0)
        entry["spent"] += int((ps.get("economy") or {}).get("spent") or 0)

    def _add_kill(self, kill: dict[str, Any], sub: str, fights: _Fights) -> None:
        # Riot's match details name the kill time roundTime.
        when = int(kill.get("roundTime") or 0)
        victim = kill.get("victim")
        own = self.friendly(sub, victim)
        fights.kills.append({"killer": sub, "victim": victim, "at": when, "own": own})
        if victim:
            fights.died.add(victim)
        for helper in kill.get("assistants") or []:
            if helper and not self.friendly(helper, victim):
                fights.assisted.add(helper)
        if own:
            return
        fights.kills_of[sub] += 1
        if victim:
            fights.killed_by[victim] = sub
            fights.killed_at[victim] = when
        item = (kill.get("finishingDamage") or {}).get("damageItem") or ""
        if item:
            weapons = self.slot(sub)["weapons"]
            weapons[item] = weapons.get(item, 0) + 1

    def _add_spike(self, rr: dict[str, Any], who: str, key: str) -> None:
        if puuid := rr.get(who):
            self.slot(puuid)[key] += 1

    def _add_clutches(self, rr: dict[str, Any], fights: _Fights) -> None:
        """Add a won or lost clutch for whoever was last on a side with enemies left."""
        won_by = rr.get("winningTeam")
        standing: dict[str, set[str]] = {}
        for puuid in map(str, fights.present):
            if side := self.teams.get(puuid):
                standing.setdefault(side, set()).add(puuid)
        if not won_by or len(standing) != 2:
            return
        for members in standing.values():
            members.difference_update(fights.away)
        # People go on shooting after the round is decided, which is no clutch.
        planted = int(rr.get("plantRoundTime") or 0)
        over = int(rr.get("defuseRoundTime") or 0) or (
            planted + _SPIKE_MS if planted else _ROUND_MS
        )
        clutched: set[str] = set()
        for kill in sorted((k for k in fights.kills if k["at"] <= over), key=lambda k: k["at"]):
            victim = str(kill.get("victim") or "")
            standing.get(self.teams.get(victim, ""), set()).discard(victim)
            if not all(standing.values()):
                continue
            for side, members in standing.items():
                if len(members) == 1 and not members <= clutched:
                    clutched |= members
                    key = "clutches" if won_by == side else "clutchesLost"
                    self.slot(next(iter(members)))[key] += 1

    def _add_duels(self, fights: _Fights) -> None:
        duels = [k for k in fights.kills if not k["own"]]
        if duels:
            first = min(duels, key=lambda k: k["at"])
            self.slot(first["killer"])["firstBloods"] += 1
            if first["victim"]:
                self.slot(first["victim"])["firstDeaths"] += 1
        for sub, count in fights.kills_of.items():
            if count >= 2:
                self.slot(sub)["multiKills"][min(count, 5)] += 1

    def totals(self, rounds: int) -> dict[str, dict[str, Any]]:
        """Return everybody's totals with the figures that are worked out from them."""
        span = max(1, rounds)
        for entry in self.out.values():
            damage, spent = entry["damage"], entry["spent"]
            # Riot lists nobody's damage for some custom games, which is not zero damage.
            entry["adr"] = round(damage / span) if self.listed else None
            entry["kastPct"] = round(entry.pop("kast") / span * 100)
            # Riot's own econ rating is damage per 1000 credits spent.
            entry["econ"] = round(damage / spent * 1000) if self.listed and spent else None
            entry["shots"] = entry["headshots"] + entry["bodyshots"] + entry["legshots"]
            ranked = sorted(entry.pop("weapons").items(), key=lambda kv: (-kv[1], str(kv[0])))
            entry["weaponKills"] = [
                {"name": valapi.weapon_name(item) or "Ability", "kills": count}
                for item, count in ranked
            ]
            entry["multiKills"] = {str(k): v for k, v in entry["multiKills"].items() if v}
        return self.out


def round_stats(md: dict[str, Any], rounds: int) -> dict[str, dict[str, Any]]:
    """Per-player damage, KAST, opening duels, spike, clutches, and multikills."""
    # Rounds get abandoned, players disconnect, and Riot has shipped rounds with
    # no playerStats at all, so every field here is read defensively.
    tally = _Tally(md)
    for rr in real_rounds(md):
        if rr.get("playerStats"):
            tally.add(rr)
    return tally.totals(rounds)


# A rifle and armour is about 3900, an SMG and light armour about 2000.
FORCE_VALUE = 2000
SIDEARMS = frozenset({"Classic", "Shorty", "Frenzy", "Ghost", "Bandit", "Sheriff"})


def forced_buy(loadout: float, gun: str | None) -> bool | None:
    """Whether a buy was a force: a gun that isn't a sidearm, or as much gear as one.

    A gun with no name yet is None, and so is the answer unless the gear settles it.
    """
    if loadout >= FORCE_VALUE:
        return True
    return None if gun is None else gun not in SIDEARMS and gun not in ("", "Melee")


def habits_of(details: list[dict[str, Any]], puuid: str) -> dict[str, Any]:
    """Return the raw counts tags.py reads, from the matches already fetched for the K/D."""
    h: dict[str, Any] = {
        "matches": 0,
        "rounds": 0,
        "carried": {},
        "kills": 0,
        "killsWith": {},
        "lostPistols": 0,
        "forced": 0,
        "firstBloods": 0,
        "firstDeaths": 0,
        "clutches": 0,
        "aces": 0,
        "plants": 0,
    }
    for md in details:
        rounds = real_rounds(md)
        mine = round_stats(md, len(rounds)).get(puuid)
        if not mine:
            continue
        h["matches"] += 1
        for rr in rounds:
            for ps in rr.get("playerStats") or []:
                if isinstance(ps, dict) and ps.get("subject") == puuid:
                    h["rounds"] += 1
                    held = (ps.get("economy") or {}).get("weapon") or ""
                    name = valapi.weapon_name(str(held))
                    if name:
                        h["carried"][name] = h["carried"].get(name, 0) + 1
                    break
        for weapon in mine.get("weaponKills") or []:
            h["killsWith"][weapon["name"]] = h["killsWith"].get(weapon["name"], 0) + weapon["kills"]
            h["kills"] += weapon["kills"]
        buys = buy_habits(md, puuid)
        h["lostPistols"] += buys["lostPistols"]
        h["forced"] += buys["forced"]
        for key in ("firstBloods", "firstDeaths", "clutches", "plants"):
            h[key] += int(mine.get(key) or 0)
        h["aces"] += int((mine.get("multiKills") or {}).get("5") or 0)
    return h


def buy_habits(md: dict[str, Any], puuid: str) -> dict[str, Any]:
    """Whether they force after a lost pistol round, and what they buy after a won one."""
    info = md.get("matchInfo") or {}
    # Swiftplay gives everyone 2,400 credits after its pistols, win or lose,
    # so nobody there has to save or force.
    swift = str(info.get("queueID") or info.get("queueId") or "").lower() == "swiftplay"
    rounds = [] if swift else real_rounds(md)
    side = None
    for player in md.get("players") or []:
        if isinstance(player, dict) and player.get("subject") == puuid:
            side = player.get("teamId")
            break

    forced = 0
    lost_pistols = 0
    won_pistols = 0
    bonus: dict[str, int] = {}

    for first in PISTOL_ROUNDS:
        second = first + 1
        if not side or second >= len(rounds):
            continue
        winner = rounds[first].get("winningTeam")
        if not winner:
            continue
        economy: dict[str, Any] = {}
        for ps in rounds[second].get("playerStats") or []:
            if isinstance(ps, dict) and ps.get("subject") == puuid:
                # Riot can list a buy of nothing for somebody who was away.
                economy = {} if ps.get("wasAfk") else ps.get("economy") or {}
                break
        if not economy:
            continue
        weapon = str(economy.get("weapon") or "")
        name = valapi.weapon_name(weapon) if weapon else ""
        if winner == side:
            won_pistols += 1
            if name:
                bonus[name] = bonus.get(name, 0) + 1
        else:
            force = forced_buy(int(economy.get("loadoutValue") or 0), name)
            if force is not None:
                lost_pistols += 1
                forced += force

    return {
        "forced": forced,
        "lostPistols": lost_pistols,
        "wonPistols": won_pistols,
        "bonus": bonus,
    }


_VOTE = {"roundResult": "Surrendered", "playerStats": [{"subject": "A"}], "winningTeam": "Blue"}


def _check_surrender() -> None:
    # A surrender at 9 to 3 goes down as 13 to 3, and was twelve rounds.
    gave_up = {"roundResults": [{}] * 12, "teams": [{"roundsWon": 13}, {"roundsWon": 3}]}
    check(rounds_played(gave_up) == 12, rounds_played(gave_up))
    check(rounds_played({"teams": [{"roundsWon": 13}, {"roundsWon": 11}]}) == 24)
    check(rounds_played({}) == 1)
    gave_up["roundResults"] = [{}] * 12 + [_VOTE] * 4
    check(rounds_played(gave_up) == 12, "rounds after the vote were never played")
    check(rounds_played({**gave_up, "roundResults": [_VOTE] * 13}) == 1, "gave up at once")


def _match() -> dict[str, Any]:
    return {
        "roundResults": [
            {
                "playerStats": [
                    {
                        "subject": "A",
                        "damage": [{"damage": 150}],
                        "economy": {"spent": 3900},
                        "kills": [
                            {
                                "victim": "B",
                                "roundTime": 5000,
                                "assistants": ["C"],
                                "finishingDamage": {"damageItem": "vandal-id"},
                            },
                        ],
                    },
                    {"subject": "B", "damage": [{"damage": 40}], "economy": {"spent": 2900}},
                    {"subject": "C", "damage": [{"damage": 10}], "economy": {"spent": 800}},
                    {"subject": "D", "damage": [], "economy": {"spent": 0}},
                ],
                "winningTeam": "Blue",
                "bombPlanter": "A",
            },
            {
                "playerStats": [
                    {
                        "subject": "A",
                        "damage": [{"damage": 100}],
                        "economy": {"spent": 2900},
                    },
                    {
                        "subject": "C",
                        "damage": [{"damage": 260}],
                        "economy": {"spent": 3900},
                        "kills": [
                            {
                                "victim": "B",
                                "roundTime": 3000,
                                "finishingDamage": {"damageItem": "vandal-id"},
                            },
                            {
                                "victim": "D",
                                "roundTime": 4000,
                                "finishingDamage": {"damageItem": "vandal-id"},
                            },
                        ],
                    },
                    {
                        "subject": "B",
                        "damage": [{"damage": 120}],
                        "economy": {"spent": 3900},
                        "kills": [
                            {
                                "victim": "A",
                                "roundTime": 2000,
                                "finishingDamage": {"damageItem": "vandal-id"},
                            },
                        ],
                    },
                    {"subject": "D", "damage": [{"damage": 30}], "economy": {"spent": 2400}},
                ],
                "winningTeam": "Blue",
                "bombDefuser": "D",
            },
        ],
        "players": [
            {"subject": "A", "teamId": "Blue"},
            {"subject": "C", "teamId": "Blue"},
            {"subject": "B", "teamId": "Red"},
            {"subject": "D", "teamId": "Red"},
        ],
    }


def _check_totals() -> None:
    match = _match()
    stats = round_stats(match, 2)

    check(stats["A"]["firstBloods"] == 1, stats["A"])
    check(stats["A"]["firstDeaths"] == 1, stats["A"])
    check(stats["A"]["kastPct"] == 100, f"A should be traded in round 2: {stats['A']}")
    check(stats["A"]["econ"] == round(250 / 6800 * 1000), stats["A"])

    habits = habits_of([match], "A")
    check(habits["matches"] == 1 and habits["rounds"] == 2, habits)
    check(habits["firstBloods"] == 1 and habits["firstDeaths"] == 1, habits)

    check(stats["A"]["plants"] == 1, stats["A"])
    check(stats["D"]["defuses"] == 1, stats["D"])

    check(stats["C"]["clutches"] == 1, stats["C"])
    check(stats["C"]["clutchesLost"] == 0, stats["C"])
    check(stats["D"]["clutches"] == 0, stats["D"])
    check(stats["D"]["clutchesLost"] == 2, stats["D"])

    check(stats["C"]["weaponKills"][0]["kills"] == 2, stats["C"])

    check(stats["B"]["kastPct"] == 50, f"B has no round-1 contribution: {stats['B']}")

    check(stats["C"]["kastPct"] == 100, stats["C"])
    check(stats["C"]["multiKills"].get("2") == 1, stats["C"])

    check(stats["D"]["kastPct"] == 50, f"D survived round 1 only: {stats['D']}")


def _check_own_deaths() -> None:
    # A gets four kills and dies to the spike, B fell first, and E was shot by a teammate.
    def fell(victim: str, at: int) -> dict[str, Any]:
        return {"victim": victim, "roundTime": at, "finishingDamage": {"damageType": "Fall"}}

    spike = {
        "players": [{"subject": s, "teamId": "Blue" if s in "AE" else "Red"} for s in "ABCDFE"],
        "roundResults": [
            {
                "winningTeam": "Red",
                "playerStats": [
                    {
                        "subject": "A",
                        "damage": [
                            {"receiver": "C", "damage": 150},
                            {"receiver": "A", "damage": 900},
                        ],
                        "kills": [
                            fell("E", 2000),
                            *({"victim": v, "roundTime": 3000} for v in "CDF"),
                            fell("A", 5000),
                        ],
                    },
                    {"subject": "B", "kills": [fell("B", 1000)]},
                    *({"subject": s} for s in "CDFE"),
                ],
            },
            _VOTE,
        ],
    }
    own = round_stats(spike, rounds_played(spike))
    check(own["A"]["multiKills"] == {"3": 1} and own["A"]["adr"] == 150, own["A"])
    check(own["A"]["firstBloods"] == 1 and own["B"]["firstDeaths"] == 0, own)
    check(own["C"]["kastPct"] == 0, "a killer lost to the spike is not a trade")
    check(own["B"]["kastPct"] == 0 and own["E"]["kastPct"] == 0, "their own deaths count")


def _check_leaver() -> None:
    match = _match()
    check(forced_buy(1350, "Stinger") and forced_buy(2000, None), "a gun, or a gun's worth")
    check(forced_buy(1450, "Sheriff") is False and forced_buy(900, "") is False, "a save")
    check(forced_buy(1350, None) is None, "a gun with no name could be either")

    # A leaves after a kill in round one, so C plays the one against two of round two.
    def left(second: dict[str, Any], **timing: int) -> dict[str, Any]:
        first: dict[str, Any] = {
            "winningTeam": "Red",
            "playerStats": [{"subject": s} for s in "ACBD"],
        }
        first["playerStats"][0]["kills"] = [{"victim": "B", "roundTime": 9000}]
        rest = [
            {"subject": "C", "kills": [{"victim": v, "roundTime": t} for v, t in second.items()]},
            {"subject": "B"},
            {"subject": "D"},
        ]
        gone = {"subject": "A", "wasAfk": True, "economy": {"loadoutValue": 0}}
        after = {"winningTeam": "Blue", "playerStats": [gone, *rest], **timing}
        return {"players": match["players"], "roundResults": [first, after]}

    quit_early = round_stats(left({"B": 5000}), 2)
    check(quit_early["A"]["kastPct"] == 50, "gone is not a survivor")
    check(quit_early["C"]["clutches"] == 1 and quit_early["A"]["clutches"] == 0, quit_early)
    check(buy_habits(left({}), "A")["lostPistols"] == 0, "a round they were away for")
    for timing, clutches in (
        ({}, 1),
        ({"plantRoundTime": 60_000}, 1),
        ({"plantRoundTime": 60_000, "defuseRoundTime": 90_000}, 0),
        ({"plantRoundTime": 40_000}, 0),
    ):
        late = round_stats(left({"B": 95_000}, **timing), 2)
        check(late["C"]["clutches"] == clutches, (timing, late["C"]))
    check(round_stats(left({"B": 101_000}), 2)["C"]["clutches"] == 0, "the time ran out")

    bought = left({})
    bought["roundResults"][1]["playerStats"][1]["economy"] = {
        "weapon": "new-gun",
        "loadoutValue": 1350,
    }
    check(buy_habits(bought, "C")["lostPistols"] == 0, "an unnamed gun is not a save")
    swift = {"matchInfo": {"queueID": "swiftplay"}, **match}
    check(buy_habits(match, "B")["lostPistols"] == 1, buy_habits(match, "B"))
    check(buy_habits(swift, "B")["lostPistols"] == 0, "Swiftplay has no force")


def _check_no_damage() -> None:
    check(round_stats({}, 0) == {})
    check(round_stats({"roundResults": [{}]}, 1) == {})
    quiet: dict[str, Any] = {"subject": "X", "economy": {"spent": 800}}
    empty = round_stats({"roundResults": [{"playerStats": [quiet]}]}, 1)
    check(empty["X"]["adr"] is None and empty["X"]["econ"] is None, "no damage listed")
    shooter = {"subject": "Y", "damage": [{"receiver": "X", "damage": 90}]}
    empty = round_stats({"roundResults": [{"playerStats": [quiet, shooter]}]}, 1)
    check(empty["X"]["adr"] == 0 and empty["X"]["econ"] == 0, "they really did none")


def _self_check() -> None:
    from unittest import mock

    mock.patch("valapi.get", return_value=None).start()
    _check_surrender()
    _check_totals()
    _check_own_deaths()
    _check_leaver()
    _check_no_damage()
    mock.patch.stopall()
    print("rounds self-check OK (KAST, trades, clutches, spike, habits, surrenders, own kills)")


if __name__ == "__main__":
    _self_check()
