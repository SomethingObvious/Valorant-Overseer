# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""What a player will likely buy in the round coming."""

from __future__ import annotations

from collections import Counter
from typing import Any

from common.check import check, present
from peers import norms
from round_economy import PISTOL_ROUNDS
from rounds import SIDES
from wording import ARMOR_WORD, count_of, gun_items, shield_word, weapon_word

TIERS = ("low", "mid", "full")
FORECAST_ROUNDS = 10
# The least share of the rounds behind a line whose gun has to have a name.
BUY_KNOWN = 0.9
CTX_WORDS = {
    "second|won": "after a won pistol",
    "second|lost": "after a lost pistol",
    "later|won|0": "after a won round",
    "later|lost|1": "after a lost round",
    "later|lost|2": "after two lost rounds",
    "later|lost|3": "after three or more lost rounds",
}
SECOND_ODDS = 0.15
OPENING_MIN = 4
# A pistol leans on the agent they locked, since the kit decides the pistol:
# their other agents' pistol rounds count as this many rounds on it.
AGENT_PRIOR = 2.0
NO_PICK = ("none", "other", "unknown")
OPENING_KIND = "Likely Buy"


def forecast(
    rows: list[dict[str, Any]], ctx: str | None, band_name: str | None
) -> dict[str, Any] | None:
    """Forecast the gun and armor for the round coming, from the context and their tiers."""
    n = norms()
    tiers = n.get("tiers") or {}
    if not ctx or ctx == "pistol":
        return None
    share = tiers.get(f"{band_name}|{ctx}") or tiers.get(f"*|{ctx}")
    if not share:
        return None
    prior = float(n.get("forecast_prior") or 4.0)
    guns: Counter[str] = Counter()
    armor: Counter[str] = Counter()
    own_rounds = unnamed = 0
    for tier, p_tier in zip(TIERS, share, strict=True):
        row = next((r for r in rows if r["kind"] == "buy" and r["read"] == tier), None)
        if row is None or p_tier <= 0:
            continue
        count = int(row["count"])
        own_rounds += count
        unnamed += int(row.get("unknown_weapons") or 0)
        for key, pool in (("weapons", guns), ("shields", armor)):
            for option in row[key]:
                if option["option"] == "unknown":
                    continue
                peer = float(option.get("peers") or 0.0)
                pool[option["option"]] += (
                    p_tier * (int(option["count"]) + prior * peer) / (count + prior)
                )
    if own_rounds < FORECAST_ROUNDS or 1 - unnamed / own_rounds < BUY_KNOWN:
        return None

    def ranked(pool: Counter[str]) -> list[tuple[str, float]]:
        total = sum(pool.values())
        return sorted(
            ((k, round(v / total, 3)) for k, v in pool.items()),
            key=lambda kv: -kv[1],
        )

    return {"ctx": ctx, "guns": ranked(guns), "armor": ranked(armor), "rounds": own_rounds}


def forecast_line(likely: dict[str, Any], puuid: str, matches: int, scope: str) -> dict[str, Any]:
    """Return the forecast as a line of the brief."""
    guns = ", ".join(f"{weapon_word(g)} {p:.0%}" for g, p in likely["guns"][:3])
    armor = ", ".join(f"{shield_word('shield_' + a)} {p:.0%}" for a, p in likely["armor"][:2])
    text = (
        f"Forecast {CTX_WORDS.get(likely['ctx'], likely['ctx'])}: {guns} · {armor}"
        f" · from {likely['rounds']} rounds and the band's tier odds in this context;"
        " right in 48% of past rounds, 59% when the odds reach a half"
    )
    return {
        "puuid": puuid,
        "kind": "forecast",
        "read": likely["ctx"],
        "matches": matches,
        "headline": "Forecast",
        "evidence": guns,
        "text": text,
        "strength": 0.0,
        "show": False,
        "now": False,
        "flag": False,
        "scope": scope,
    }


def forecast_block(likely: dict[str, Any]) -> dict[str, Any]:
    """Return the forecast as the panel's buy block."""
    guns = likely["guns"]
    line = f"{weapon_word(guns[0][0])} {guns[0][1]:.0%}"
    if len(guns) > 1 and guns[1][1] >= SECOND_ODDS:
        line += f" · {weapon_word(guns[1][0])} {guns[1][1]:.0%}"
    armor = likely["armor"]
    arm = f"{ARMOR_WORD[armor[0][0]]} {armor[0][1]:.0%}" if armor else ""
    if len(armor) > 1 and armor[1][1] >= SECOND_ODDS:
        arm += f" · {ARMOR_WORD[armor[1][0]].lower()} {armor[1][1]:.0%}"
    return {
        "label": f"Likely this round · {CTX_WORDS.get(likely['ctx'], likely['ctx'])}",
        "guns": line,
        "armor": arm,
        "items": gun_items([(g, f"{p:.0%}") for g, p in guns if p >= SECOND_ODDS] or guns[:1]),
    }


def opening_stage(
    state: str, n: int | None, ctx: str | None, pistols: tuple[int, ...] = PISTOL_ROUNDS
) -> str | None:
    """Return which opening round is coming: pistol, won, lost, or None past round two."""
    if n in pistols or (n is None and pistols and state == "PREGAME"):
        return "pistol"
    if ctx in ("second|won", "second|lost"):
        return ctx.split("|")[1]
    return None


def _guns(table: dict[str, Any]) -> Counter[str]:
    return Counter(
        {
            str(o): float(c)
            for o, c in table.items()
            if o not in ("rounds", "spent") and not str(o).startswith("shield_")
        }
    )


def _picks(pool: Counter[str]) -> list[str]:
    ranked = sorted(pool, key=lambda o: (-pool[o], o))
    return [o for o in ranked if o not in NO_PICK and pool[o] > 0]


def _top(pool: Counter[str]) -> str | None:
    picks = _picks(pool)
    return picks[0] if picks else None


def _next(pool: Counter[str], whole: float) -> str:
    picks = _picks(pool)
    if len(picks) < 2 or whole <= 0:
        return ""
    return f"\nOtherwise {weapon_word(picks[1])} {pool[picks[1]] / whole:.0%}"


def _of(pool: Counter[str], option: str) -> str:
    return f"{weapon_word(option)} {round(pool[option])}/{round(sum(pool.values()))}"


def _chip(gun_or_choice: str, said: list[str], then: str, means: str) -> dict[str, str]:
    return {
        "tag": gun_or_choice,
        "why": " · ".join(said) + then,
        "means": means,
        "kind": OPENING_KIND,
    }


def _pistol_chip(reads: list[Any], agent: str) -> dict[str, str] | None:
    on_agent: Counter[str] = Counter()
    every: Counter[str] = Counter()
    for r in reads:
        pool = _guns(r["buys"].get("pistol") or {})
        every.update(pool)
        if agent and r.get("agent") == agent:
            on_agent.update(pool)
    total, here = sum(every.values()), sum(on_agent.values())
    if total < OPENING_MIN:
        return None
    if here:
        whole = here + AGENT_PRIOR
        pool = Counter(
            {o: on_agent[o] + AGENT_PRIOR * every[o] / total for o in set(every) | set(on_agent)}
        )
    else:
        # A new agent has no kit history, so their usual pistol is the best
        # guess there is.
        whole, pool = total, every
    gun = _top(pool)
    if gun is None:
        return None
    if here:
        said = [f"{_of(on_agent, gun)} on {agent}"]
        if here < total:
            said.append(f"{_of(every, _top(every) or gun)} on every agent")
    else:
        missed = f"Not on {agent} in their last {count_of(len(reads), 'games')}"
        said = [
            missed if agent else "No agent to go by yet",
            f"{_of(every, gun)} on every agent",
        ]
    return _chip(
        f"{weapon_word(gun)} {pool[gun] / whole:.0%}",
        said,
        _next(pool, whole),
        "What they will likely hold this pistol round. Their pistol rounds on "
        "this agent count first, since the kit decides the pistol.",
    )


def _bonus_chip(reads: list[Any], side: str | None) -> dict[str, str] | None:
    pools: dict[str, Counter[str]] = {k: Counter() for k in ("", *SIDES)}
    for r in reads:
        opening = r.get("opening") or {}
        for k, pool in pools.items():
            pool.update(_guns(opening.get(f"bonus|{k}" if k else "bonus") or {}))
    this_side = side if side in SIDES and sum(pools[side].values()) >= OPENING_MIN else ""
    bonus = pools[this_side]
    gun = _top(bonus)
    if gun is None or sum(bonus.values()) < OPENING_MIN:
        return None
    where = f"on {this_side}" if this_side else "rounds"
    said = [f"{_of(bonus, gun)} {where} after a won pistol"]
    if this_side:
        that_side = next(s for s in SIDES if s != this_side)
        there = _top(pools[that_side])
        if there:
            said.append(f"{_of(pools[that_side], there)} on {that_side}")
    return _chip(
        f"{weapon_word(gun)} {bonus[gun] / sum(bonus.values()):.0%}",
        said,
        _next(bonus, sum(bonus.values())),
        "What they will likely buy now their team won the pistol, from their "
        f"bonus rounds on {'this side' if this_side else 'both sides'}.",
    )


def _force_chip(reads: list[Any]) -> dict[str, str] | None:
    forced: Counter[str] = Counter()
    did = chances = 0
    for r in reads:
        opening = r.get("opening") or {}
        forced.update(_guns(opening.get("forced") or {}))
        lost = opening.get("lost") or {}
        did += lost.get("forced", 0)
        chances += sum(lost.values())
    if chances < OPENING_MIN:
        return None
    gun = _top(forced)
    rate = did / chances
    if rate < 0.5:
        said = [f"Saved {chances - did} of {chances} lost pistols"]
        if gun:
            said.append(f"{_of(forced, gun)} when they forced")
        return _chip(f"Save {1 - rate:.0%}", said, "", "They usually save after losing the pistol.")
    if gun is None:
        return None
    return _chip(
        f"Force {weapon_word(gun)}",
        [f"Forced {did} of {chances} lost pistols", f"{_of(forced, gun)} when they did"],
        _next(forced, sum(forced.values())),
        "They usually force after losing the pistol, and this is what they force with.",
    )


def opening_tag(
    reads: list[Any], agent: str, stage: str, side: str | None = None
) -> dict[str, str] | None:
    """Return the likely buy for the round coming as a row tag, or None with too little history."""
    reads = [r for r in reads if isinstance(r, dict) and r.get("buys")]
    if stage == "pistol":
        return _pistol_chip(reads, agent)
    return _bonus_chip(reads, side) if stage == "won" else _force_chip(reads)


def _check_opening() -> None:
    def read(agent: str, pistol: dict[str, int], **opening: Any) -> dict[str, Any]:
        did, chances = opening.pop("force", (0, 0))
        return {
            "agent": agent,
            "buys": {"pistol": {"rounds": sum(pistol.values()), **pistol, "shield_light": 2}},
            "opening": {**opening, "lost": {"forced": did, "saved": chances - did}},
            "sums": {},
        }

    reads = [
        *[read("Sage", {"classic": 2}) for _ in range(6)],
        read("Jett", {"ghost": 2}, bonus={"spectre": 1, "none": 1}, force=(1, 1)),
        read("Jett", {"ghost": 1, "classic": 1}, bonus={"spectre": 1}, forced={"bucky": 1}),
    ]
    jett = opening_tag(reads, "Jett", "pistol")
    check(jett is not None and jett["tag"] == "Ghost 56%", jett)
    check((opening_tag(reads, "Sage", "pistol") or {}).get("tag") == "Classic 97%")
    fresh = opening_tag(reads, "Omen", "pistol") or {}
    check(fresh.get("tag") == "Classic 81%", fresh)
    check(opening_tag(reads, "Jett", "won") is None, "three bonus rounds is too few")
    more = [*reads, read("Jett", {}, bonus={"spectre": 2}, force=(1, 2))]
    check((opening_tag(more, "Jett", "won") or {}).get("tag") == "Spectre 80%")
    check((opening_tag(more, "Jett", "won", "attack") or {}).get("tag") == "Spectre 80%")
    sides = [
        *more,
        read("Jett", {}, **{"bonus|attack": {"spectre": 4}, "bonus|defense": {"bulldog": 3}}),
    ]
    attack = opening_tag(sides, "Jett", "won", "attack") or {}
    check(attack.get("tag") == "Spectre 100%", attack)
    defense = opening_tag(sides, "Jett", "won", "defense") or {}
    check(defense.get("tag") == "Spectre 80%", "three defense rounds fall back on both sides")
    check(opening_tag(more, "Jett", "lost") is None, "three lost pistols is too few")
    lost = [*more, read("Jett", {}, forced={"bucky": 1}, force=(1, 1))]
    check((opening_tag(lost, "Jett", "lost") or {}).get("tag") == "Force Bucky")
    saves = opening_tag([*lost, read("Jett", {}, force=(0, 5))], "Jett", "lost") or {}
    check(saves.get("tag") == "Save 67%", saves)
    check(saves["why"] == "Saved 6 of 9 lost pistols · Bucky 2/2 when they forced", saves)
    check(opening_tag([read("Jett", {}, force=(4, 4))], "Jett", "lost") is None, "guns unnamed")
    new_gun = [read("Jett", {"unknown": 3, "classic": 1}) for _ in range(4)]
    rare = opening_tag(new_gun, "Jett", "pistol") or {}
    check(rare.get("tag") == "Classic 25%" and rare["why"] == "Classic 4/16 on Jett", rare)
    for tied in ({"sheriff": 3, "ghost": 3}, {"ghost": 3, "sheriff": 3}):
        even = opening_tag([read("Jett", tied)], "Jett", "pistol") or {}
        check(even.get("tag") == "Ghost 50%" and "Otherwise Sheriff" in even["why"], even)
    check(attack["why"].endswith("Bulldog 3/3 on defense"), attack)
    check("on both sides" in defense["means"] and "on this side" in attack["means"], defense)
    check(opening_stage("PREGAME", None, None) == "pistol")
    check(opening_stage("INGAME", 13, "pistol") == "pistol")
    check(opening_stage("PREGAME", None, None, ()) is None, "Spike Rush has no pistol")
    check(opening_stage("INGAME", 2, "second|lost") == "lost")
    check(opening_stage("INGAME", 3, "later|won|0") is None)


def _check_forecast() -> None:
    from common.sample_read import sample_buys, sample_read
    from player_lines import lines_for

    def lines(tier: int = 13, **full: float) -> list[dict[str, Any]]:
        buys = sample_buys(full={"rounds": 4.0, **full})
        games = [sample_read(match_id=f"m{i}", tier=tier, buys=buys) for i in range(6)]
        return lines_for("p0", games, "Bind", teammate=True)

    vandals = lines(vandal=4.0, shield_heavy=4.0)
    likely = present(forecast(vandals, "later|won|0", "silver-gold"))
    check(likely["guns"][0][0] == "vandal", likely)
    check(likely["armor"][0][0] == "heavy", likely)
    check(forecast(vandals, "pistol", "silver-gold") is None, "no forecast on the pistol")
    unnamed = lines(tier=0, unknown=4.0)
    check(forecast(unnamed, "later|won|0", None) is None, "no gun of theirs has a name")
    check(forecast(unnamed, "later|won|0", "silver-gold") is None, "only the band's guns")
    partly = lines(unknown=3.0, vandal=1.0)
    check(forecast(partly, "later|won|0", "silver-gold") is None, "a quarter of them named")
    check(forecast(vandals, None, "silver-gold") is None, "no forecast without a context")


def _self_check() -> None:
    _check_opening()
    _check_forecast()
    print("likely_buy self-check OK (pistols, bonus rounds, forces, forecast)")


if __name__ == "__main__":
    _self_check()
