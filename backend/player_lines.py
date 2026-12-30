# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""Every line that a player's matches support, measured against their peers."""

from __future__ import annotations

from collections import Counter
from dataclasses import dataclass
from statistics import median
from typing import Any

import valapi
from agents import resolve_agent
from common.check import check
from line_picks import on_map_text, present_lines
from match_reads import KINDS
from peers import (
    LADDER_ENDS,
    band,
    cell,
    curve_for,
    flagged,
    is_ready,
    norms,
    position,
    stored_pct,
    weighed,
    z_at,
)
from rounds import SIDES
from wording import (
    KIND_SHORT,
    LABELS,
    SPECIAL,
    UNITS,
    armor_summary,
    bounded,
    count_of,
    figure_of,
    gun_summary,
    label_of,
    read_key,
    weapon_word,
)

KIND_WORDS = {
    "pistol": "pistol rounds",
    "after_lost_pistol": "rounds after pistol loss",
    "low": "rounds with under 2,000 gear",
    "mid": "rounds with 2,000-3,899 gear",
    "full": "rounds with 3,900+ gear",
}
POSITIONAL = ("open_rate", "open_kill_rate", "open_death_rate", "forward", "separation")
MIN_BUY_ROUNDS = 4
SUGGESTS = {
    ("open_all", 1): ("Stay close to trade.", "Set up a trade for the opening."),
    ("open_all", -1): ("Agree who takes first contact.", "Watch for another opener."),
    ("first_lethal_attack", -1): ("Be ready to trade early.", "Be ready for early contact."),
    ("first_lethal_attack", 1): (
        "Check their timing before you exec.",
        "Don't rule out a late fight.",
    ),
    ("first_lethal_defense", -1): (
        "Be ready to trade their early fight.",
        "Be ready for an early fight on defense.",
    ),
    ("first_lethal_defense", 1): (
        "Agree the hold before the round.",
        "Don't rule out a late fight.",
    ),
    ("kill_dist_mean", 1): (
        "Plan the long-angle hold together.",
        "Use utility before a long peek.",
    ),
    ("kill_dist_mean", -1): ("Plan the close-angle hold together.", "Clear close corners."),
    ("separation", 1): ("Check the split before the round.", "Keep flank coverage."),
    ("separation", -1): ("Set up the trade together.", "Be ready for a second player."),
    ("plant_rate", 1): ("Offer them spike.", "Watch for their plant."),
    ("plant_rate", -1): ("Agree who plants.", ""),
    ("force_rate", 1): ("Agree the buy first.", "Don't assume an eco."),
    ("force_rate", -1): ("Agree the buy first.", ""),
    ("carry|sniper", 1): ("Ask about a sniper drop.", "Smoke or flash before peeking long."),
    ("carry|shotgun", 1): ("Plan a close hold together.", "Clear corners from range."),
    ("carry|machine gun", 1): ("Discuss a spam angle.", "Watch for spam through smokes."),
    **{
        (slot, 1): ("Play off their utility.", "Bait out their utility early.")
        for slot in ("casts_c", "casts_q", "casts_e")
    },
    **{
        (slot, -1): (
            "Ask for their utility before hitting.",
            "Expect dry peeks with less utility.",
        )
        for slot in ("casts_c", "casts_q", "casts_e")
    },
    ("casts_x", 1): ("Play around their ultimate.", "Track their ult orbs and play around it."),
    ("casts_x", -1): ("Remind them when their ult is up.", "They tend to hold their ult."),
}
AXES = {
    "pace": {
        "open_all": 1.0,
        "first_lethal_attack": -1.0,
        "first_lethal_defense": -1.0,
        "death_t": -1.0,
        "open_rate|attack": 1.0,
        "open_rate|defense": 1.0,
    },
    "spacing": {"separation|attack": 1.0, "separation|defense": 1.0},
}
STYLE_Z = 0.5
AXIS_WORDS = {
    "pace": {1: "Opening/pace score above peers", -1: "Opening/pace score below peers"},
    "spacing": {1: "Farther from team at kills", -1: "Closer to team at kills"},
}
PANEL_AXES = ("spacing",)
SECOND_LEAD, SECOND_GAP = 0.6, 0.15
_CAST_SLOTS = {"casts_c": "C", "casts_q": "Q", "casts_e": "E", "casts_x": "X"}
_BASIC_CASTS = frozenset({"casts_c", "casts_q", "casts_e"})


def _suggest(read: str, z: float, *, teammate: bool) -> str:
    key = read_key(read)
    if key == "carry":
        key = f"carry|{SPECIAL.get(read[len('carry_') :], '')}"
    pair = SUGGESTS.get((key, 1 if z > 0 else -1))
    return (pair[0] if teammate else pair[1]) if pair else ""


# Each match's score for a read, by match ID, with the rounds behind it.
Scores = dict[str, tuple[float, float]]


@dataclass(frozen=True)
class _Player:
    """Who the lines are about, with the matches they come from."""

    puuid: str
    reads: list[dict[str, Any]]
    band: str | None
    teammate: bool
    agent: str = ""

    def line(self, kind: str, read: str, **fields: Any) -> dict[str, Any]:
        return {
            "puuid": self.puuid,
            "kind": kind,
            "read": read,
            "matches": len(self.reads),
            "band": self.band,
            "for": "teammate" if self.teammate else "opponent",
            **fields,
        }

    def standing(
        self,
        z: float,
        read: str,
        matches: int,
        *,
        bounds: tuple[float, float | None] | None = None,
    ) -> dict[str, float]:
        """Return where a mean z sits among peers, as a percentile and on the curve."""
        return {
            "pct": stored_pct(z, read, self.band, matches, bounds=bounds),
            "pos": round(position(z, read, self.band, matches, bounds=bounds), 3),
        }


def _bounds(read: str, mean: float, sd: float) -> tuple[float, float | None] | None:
    """Return physical lower/upper bounds of `read` in z-score units."""
    if sd <= 0:
        return None
    z_lo = -mean / sd
    z_hi = (1.0 - mean) / sd if bounded(read, 2.0) <= 1.0 else None
    return (z_lo, z_hi)


def pair_of(
    r: dict[str, Any], read: str, weapons: dict[str, str]
) -> list[float] | tuple[float, float] | None:
    """Return a read's sum in one match and the count behind it."""
    if read.startswith("carry_"):
        name = weapons.get(read[len("carry_") :])
        rounds = int(r.get("rounds") or 0)
        if not name or rounds <= 0:
            return None
        return (float((r.get("carried") or {}).get(name, 0)), float(rounds))
    pair = r["sums"].get(read)
    return list(pair) if pair else None


def _above(zs: list[tuple[float, float]]) -> int:
    return sum(1 for z, _ in zs if z > 0)


def _tendency_text(
    read: str,
    value: float,
    count: int,
    peers: float | None = None,
    more: str = "",
    *,
    ability: str = "",
) -> str:
    label = f"{ability} casts" if ability else label_of(read)
    text = f"{label}: {figure_of(read, value)} · {count_of(count, UNITS.get(read, 'rounds'))}"
    if peers is not None:
        text += f" · peers {figure_of(read, peers)}"
    return text + more


def _more(z: float, *, flag: bool) -> str:
    return f" · {'more' if z > 0 else 'less'} than peers" if flag else ""


def _cast_scope(player: _Player, read: str) -> tuple[list[dict[str, Any]], str]:
    """Scope cast reads to one agent so each basic slot names a single ability."""
    scope_agent = player.agent
    if not scope_agent:
        counts = Counter(str(r["agent"]) for r in player.reads if r.get("agent"))
        scope_agent = counts.most_common(1)[0][0] if counts else ""
    on_agent = [r for r in player.reads if r.get("agent") == scope_agent] if scope_agent else []
    ability = valapi.ability_names(scope_agent).get(_CAST_SLOTS[read], "") if scope_agent else ""
    if read in _BASIC_CASTS:
        return on_agent, ability
    if len(on_agent) >= int(norms()["min_read"]) and ability:
        return on_agent, ability
    return player.reads, ""


def _tendency(player: _Player, read: str, words: str) -> tuple[dict[str, Any] | None, Scores]:
    """Return a read's line over every match with it, and each match's score against peers."""
    n = norms()
    weapons = {w.lower(): str(w) for w in n["weapons"]}
    reads, ability = _cast_scope(player, read) if read in _CAST_SLOTS else (player.reads, "")
    scores: Scores = {}
    zs: list[tuple[float, float]] = []
    num = den = peer_num = peer_den = peer_sd = 0.0
    for r in reads:
        pair = pair_of(r, read, weapons)
        if not pair or pair[1] <= 0:
            continue
        num += pair[0]
        den += pair[1]
        stat = cell(n["tendencies"], r.get("agent"), band(r.get("tier"))).get(read)
        if stat and stat[1] > 0:
            zs.append(((pair[0] / pair[1] - stat[0]) / stat[1], pair[1]))
            scores[str(r.get("match_id"))] = zs[-1]
            peer_num += stat[0] * pair[1]
            peer_sd += stat[1] * pair[1]
            peer_den += pair[1]
    if den <= 0 or (read.startswith("carry_") and num <= 0):
        return None, scores
    value, count, games = num / den, int(den), len(zs)
    persisted = is_ready(read, player.band, games)
    shared: dict[str, Any] = {
        "words": words,
        "value": round(value, 4),
        "count": count,
        "contributing": games,
        "positive": _above(zs),
        "persisted": persisted,
    }
    if ability:
        shared["ability"] = ability
    if games < int(n["min_read"]) or not persisted:
        text = _tendency_text(read, value, count, ability=ability)
        return player.line("record", read, **shared, text=text), scores
    z = weighed(zs)
    flag = flagged(z, games)
    mean, sd = peer_num / peer_den, peer_sd / peer_den
    bounds = _bounds(read, mean, sd)
    ends = [
        bounded(read, mean + z_at(p, read, player.band, games, bounds=bounds) * sd)
        for p in LADDER_ENDS
    ]
    line = player.line(
        "tendency",
        read,
        **shared,
        **player.standing(z, read, games, bounds=bounds),
        peers=round(mean, 4),
        sd=round(sd, 4),
        ends=[round(v, 4) for v in ends],
        z=round(z, 2),
        flag=flag,
        suggest=_suggest(read, z, teammate=player.teammate) if flag else "",
        text=_tendency_text(read, value, count, mean, _more(z, flag=flag), ability=ability),
    )
    return line, scores


def _positional(
    player: _Player, fig: str, side: str, map_name: str
) -> tuple[dict[str, Any] | None, Scores]:
    """Return a side's positional line, leaning on the games on this map where they differ."""
    n = norms()
    read = f"{fig}|{side}"
    scores: Scores = {}
    zs: list[tuple[float, float]] = []
    here: list[tuple[float, float]] = []
    val_num = peer_num = peer_sd = total_behind = 0.0
    for r in player.reads:
        value = (r["positional"].get(side) or {}).get(fig)
        if value is None:
            continue
        key = f"{r.get('map')}|{side}|{r.get('agent')}|{band(r.get('tier'))}"
        stat = n["positional"].get(key, {}).get(fig)
        if not stat or stat[1] <= 0:
            continue
        behind = float(r["positional_rounds"][side][fig])
        zs.append(((value - stat[0]) / stat[1], behind))
        scores[str(r.get("match_id"))] = zs[-1]
        val_num += float(value) * behind
        peer_num += float(stat[0]) * behind
        peer_sd += float(stat[1]) * behind
        total_behind += behind
        if map_name and r.get("map") == map_name:
            here.append(zs[-1])
    games = len(zs)
    if games < int(n["min_read"]) or not is_ready(read, player.band, games) or total_behind <= 0:
        return None, scores
    z = weighed(zs)
    prior = n["pool_prior"].get(read)
    if prior is not None and here:
        weight = len(here) / (len(here) + float(prior))
        z = weight * weighed(here) + (1 - weight) * z
    flag = flagged(z, games)
    mean_val = val_num / total_behind
    peer_mean = peer_num / total_behind
    sd = peer_sd / total_behind
    bounds = _bounds(read, peer_mean, sd)
    ends = [
        bounded(read, peer_mean + z_at(p, read, player.band, games, bounds=bounds) * sd)
        for p in LADDER_ENDS
    ]
    map_note = on_map_text(len(here), map_name)
    line = player.line(
        "positional",
        read,
        side=side,
        words=n["words"][fig],
        value=round(mean_val, 4),
        peers=round(peer_mean, 4),
        sd=round(sd, 4),
        ends=[round(v, 4) for v in ends],
        z=round(z, 2),
        **player.standing(z, read, games, bounds=bounds),
        count=games,
        contributing=games,
        positive=_above(zs),
        on_map=len(here),
        flag=flag,
        persisted=True,
        suggest=_suggest(fig, z, teammate=player.teammate) if flag else "",
        text=(
            f"{side.capitalize()}: {LABELS[fig].format(side=side)}{_more(z, flag=flag)}"
            f" · {figure_of(read, mean_val)} vs peers' {figure_of(read, peer_mean)}"
            f" · {games} games{map_note}"
        ),
    )
    return line, scores


def _style_figures(
    axis: str,
    built: list[dict[str, Any] | None],
    key: str,
    band_name: str | None,
    count: int,
) -> dict[str, Any]:
    """Derive concrete unit figures (seconds for pace, metres for spacing) for a style bar."""
    if axis == "pace":
        sources = [
            r
            for r in built
            if r is not None
            and r["kind"] == "tendency"
            and r["read"] in ("first_lethal_attack", "first_lethal_defense")
            and r.get("sd") is not None
        ]
        invert = True
    elif axis == "spacing":
        sources = [
            r
            for r in built
            if r is not None
            and r["kind"] == "positional"
            and r["read"] in ("separation|attack", "separation|defense")
            and r.get("sd") is not None
        ]
        invert = False
    else:
        sources = []
        invert = False
    if not sources:
        return {"ends": [round(z_at(p, key, band_name, count), 2) for p in LADDER_ENDS]}
    unit_read = str(sources[0]["read"])

    def end_val(pct: float) -> float:
        share = 1.0 - pct if invert else pct
        vals = [
            float(r["peers"])
            + z_at(
                share,
                r["read"],
                r.get("band"),
                int(r["contributing"]),
                bounds=_bounds(r["read"], float(r["peers"]), float(r["sd"])),
            )
            * float(r["sd"])
            for r in sources
        ]
        return bounded(unit_read, sum(vals) / len(vals))

    own = sum(float(r["value"]) for r in sources) / len(sources)
    peers = sum(float(r["peers"]) for r in sources) / len(sources)
    return {
        "unitRead": unit_read,
        "displayValue": round(own, 4),
        "peers": round(peers, 4),
        "ends": [round(end_val(p), 4) for p in LADDER_ENDS],
    }


def _style(
    player: _Player,
    axis: str,
    scored: dict[str, Scores],
    built: list[dict[str, Any] | None],
) -> dict[str, Any] | None:
    """Return a style's line, blended from the scores of the reads that make it up."""
    per: dict[str, list[float]] = {}
    whole: list[tuple[float, float]] = []
    for read, sign in AXES[axis].items():
        games = scored.get(read)
        if not games:
            continue
        # Weighed within the read, so each read keeps the share of the axis it
        # has in the peers' curve.
        whole.append((sign * weighed(list(games.values())), len(games)))
        for mid, (z, _) in games.items():
            per.setdefault(mid, []).append(sign * z)
    count = len(per)
    if count < int(norms()["min_read"]):
        return None
    mean = weighed(whole)
    # Without a curve of its own the axis borrows its first read's
    # persistence. The pace reads all sit near 0.72 at ten matches in every
    # band, so that is close enough.
    key = axis if curve_for(axis, player.band) else next(iter(AXES[axis]))
    where = player.standing(mean, key, count)
    if abs(mean) < STYLE_Z:
        words = ""
        text = f"{axis.capitalize()} score {mean:+.2f}, {where['pct']:.0%} of peers below"
    else:
        words = text = AXIS_WORDS[axis][1 if mean > 0 else -1]
    return player.line(
        "style",
        axis,
        panel=bool(words) and axis in PANEL_AXES,
        words=words,
        value=round(mean, 2),
        **where,
        **_style_figures(axis, built, key, player.band, count),
        count=count,
        contributing=count,
        positive=sum(1 for v in per.values() if sum(v) / len(v) > 0),
        persisted=True,
        text=text,
    )


def _peer_shares(player: _Player, kind: str, options: list[str]) -> dict[str, float]:
    """Return what peers buy, weighed by the rounds this player had on each agent and rank."""
    total: Counter[str] = Counter()
    rounds = 0.0
    for r in player.reads:
        own = r["buys"][kind]["rounds"]
        peer = cell(norms()["buys"], r.get("agent"), band(r.get("tier"))).get(kind)
        if peer and own:
            rounds += own
            for opt in options:
                total[opt] += float(peer.get(opt, 0.0)) * own
    return {opt: total[opt] / rounds for opt in options} if rounds else {}


def _expect(
    counts: Counter[str], guns: list[str], shields: list[str], rounds: float
) -> dict[str, Any]:
    """Return the gun and the shield they buy most, with the ties and a close second."""
    ranked = sorted((o for o in guns if o != "unknown" and counts[o]), key=lambda o: -counts[o])
    tied = [o for o in ranked if counts[o] == counts[ranked[0]]]
    top = ranked[0] if len(tied) == 1 else None
    second = None
    if top and len(ranked) > 1:
        lead, runner = counts[top] / rounds, counts[ranked[1]] / rounds
        if lead < SECOND_LEAD or runner >= lead - SECOND_GAP:
            second = ranked[1]
    most = max(counts[s] for s in shields)
    armor = [s.removeprefix("shield_") for s in shields if counts[s] == most]
    return {
        "unknown": counts["unknown"],
        "weapon": top,
        "weapon_count": counts[top] if top else 0,
        "tied": tied if len(tied) > 1 else [],
        "tie_count": counts[tied[0]] if len(tied) > 1 else 0,
        "second": second,
        "second_count": counts[second] if second else 0,
        "shield": armor[0],
        "shield_count": most,
        "shield_tied": armor if len(armor) > 1 else [],
    }


def _shares(
    options: list[str], counts: Counter[str], rounds: float, peers: dict[str, float]
) -> list[dict[str, Any]]:
    return [
        {
            "option": o.removeprefix("shield_"),
            "count": counts[o],
            "share": round(counts[o] / rounds, 3),
            "peers": round(peers[o], 3) if peers else None,
        }
        for o in options
        if counts[o] or peers.get(o, 0.0) >= 0.02
    ]


def _buy(player: _Player, kind: str) -> dict[str, Any] | None:
    """Return the line for one buy family, or None with too few rounds of it."""
    fams = [r["buys"][kind] for r in player.reads]
    rounds = sum(fam["rounds"] for fam in fams)
    if rounds < MIN_BUY_ROUNDS:
        return None
    spent = sum(fam["spent"] for fam in fams)
    counts: Counter[str] = Counter()
    for fam in fams:
        counts.update({opt: int(c) for opt, c in fam.items() if opt not in ("rounds", "spent")})
    guns = [*(w.lower() for w in norms()["weapons"]), "other", "none", "unknown"]
    shields = [f"shield_{s}" for s in norms()["shield_order"]]
    peers = _peer_shares(player, kind, [*guns, *shields, "spent"])
    expect = _expect(counts, guns, shields, rounds)
    return player.line(
        "buy",
        kind,
        words=KIND_WORDS[kind],
        count=int(rounds),
        contributing=sum(1 for fam in fams if fam["rounds"]),
        spent=round(spent / rounds),
        peers_spent=round(peers["spent"]) if peers else None,
        weapons=_shares(guns, counts, rounds, peers),
        shields=_shares(shields, counts, rounds, peers),
        expect=expect,
        unknown_weapons=counts["unknown"],
        text=_buy_text(kind, int(rounds), spent / rounds, expect, peers),
    )


def _buy_text(
    kind: str, rounds: int, spent: float, expect: dict[str, Any], peers: dict[str, float]
) -> str:
    gun = gun_summary(expect, rounds)
    top, unknown = expect["weapon"], expect["unknown"]
    if top and peers:
        gun += f" ({weapon_word(top)} peers {peers[top]:.0%})"
    if unknown and top:
        gun += f" · weapon unknown {unknown}/{rounds}"
    armor = armor_summary(expect, rounds)
    if peers and not expect["shield_tied"]:
        armor += f" (peers {peers['shield_' + expect['shield']]:.0%})"
    text = f"{KIND_SHORT[kind]}: {gun} · {armor} · avg spend {spent:,.0f}"
    return text + (f" (peers {peers['spent']:,.0f})" if peers else " · no rank-band comparison")


def _carried(player: _Player) -> dict[str, Any] | None:
    unresolved = sum(int(r.get("unresolved_weapons") or 0) for r in player.reads)
    rounds = sum(r["rounds"] for r in player.reads)
    carried: Counter[str] = Counter()
    for r in player.reads:
        carried.update(r["carried"])
    if not rounds or not carried:
        return None
    top = carried.most_common(3)
    return player.line(
        "record",
        "carried",
        words="weapon recorded for the round, share of rounds",
        count=rounds,
        options=[{"option": w, "count": c, "share": round(c / rounds, 3)} for w, c in top],
        text="Recorded weapons: "
        + ", ".join(f"{weapon_word(w.lower())} {c / rounds:.0%}" for w, c in top)
        + f" · {rounds} rounds"
        + (f" · weapon unknown in {count_of(unresolved, 'rounds')}" if unresolved else ""),
    )


def _agents(player: _Player) -> dict[str, Any] | None:
    matches = len(player.reads)
    agents = Counter(str(r["agent"]) for r in player.reads if r.get("agent"))
    if not agents:
        return None
    roles: Counter[str] = Counter()
    for name, c in agents.items():
        role = (resolve_agent(name) or {}).get("role")
        if role:
            roles[str(role)] += c
    return player.line(
        "record",
        "agents",
        words="agents played, share of matches",
        count=matches,
        options=[
            {"option": a, "count": c, "share": round(c / matches, 3)}
            for a, c in agents.most_common()
        ],
        roles={k: round(v / matches, 3) for k, v in roles.items()},
        text="Recent agents: " + ", ".join(f"{a} {c}/{matches}" for a, c in agents.most_common()),
    )


def _party(player: _Player) -> dict[str, Any] | None:
    known = [int(r["party_size"]) for r in player.reads if r.get("party_size") is not None]
    if not known:
        return None
    in_party = sum(1 for size in known if size > 1)
    return player.line(
        "record",
        "party",
        words="in a party, share of matches",
        count=len(known),
        value=round(in_party / len(known), 3),
        text=f"Queued with others: {in_party}/{len(known)} games",
    )


def lines_for(
    puuid: str,
    reads: list[dict[str, Any]],
    map_name: str,
    *,
    teammate: bool,
    on_side: str | None = None,
    round_kind: str | None = None,
    agent: str = "",
) -> list[dict[str, Any]]:
    """Every line the brief can say about one player from their matches, most telling first."""
    reads = [r for r in reads if r]
    if len(reads) < int(norms()["min_read"]):
        return []
    # Placement games carry tier 0, which is no rank at all.
    tiers = [float(r["tier"]) for r in reads if r.get("tier")]
    player = _Player(puuid, reads, band(median(tiers)) if tiers else None, teammate, agent)
    out: list[dict[str, Any] | None] = []
    scored: dict[str, Scores] = {}
    for read, words in norms()["words"].items():
        if read not in POSITIONAL and not read.startswith("at_plant"):
            line, scored[read] = _tendency(player, read, words)
            out.append(line)
    for side in SIDES:
        for fig in POSITIONAL:
            line, scored[f"{fig}|{side}"] = _positional(player, fig, side, map_name)
            out.append(line)
    out += [_style(player, axis, scored, out) for axis in AXES]
    out += [_buy(player, kind) for kind in KINDS]
    out += [_carried(player), _agents(player), _party(player)]
    return present_lines([row for row in out if row], map_name, side=on_side, round_kind=round_kind)


def _check_buys() -> None:
    from common.sample_read import sample_buys, sample_read

    def buy_of(**pistol: float) -> dict[str, Any]:
        games = [sample_read(buys=sample_buys(pistol=pistol)) for _ in range(5)]
        lines = lines_for("p0", games, "Bind", teammate=True)
        return next(row for row in lines if row["kind"] == "buy")

    buy = buy_of(rounds=5.0, unknown=5.0, shield_none=5.0)
    check(buy["expect"]["weapon"] is None and "weapon unknown 25/25" in buy["text"], buy["text"])
    buy = buy_of(rounds=4.0, ghost=2.0, sheriff=2.0, shield_none=4.0)
    check(buy["expect"]["weapon"] is None and buy["expect"]["tied"] == ["ghost", "sheriff"], buy)
    check("gun tie: Ghost, Sheriff 10/20 each" in buy["text"], buy["text"])


def _check_weighing() -> None:
    from common.sample_read import sample_read

    fights = {"open_all": [8.0, 20.0], "first_lethal_attack": [324000.0, 12.0]}
    rows = [sample_read(match_id=f"m{i}", sums=fights) for i in range(6)]
    # One round's opening fight against five full games without.
    calm = [{**r, "sums": {"open_all": [2.0, 20.0]}, "rounds": 20} for r in rows]
    short = {**calm[0], "match_id": "cut", "sums": {"open_all": [1.0, 1.0]}, "rounds": 1}

    def opens(games: list[dict[str, Any]]) -> dict[str, Any]:
        lines = lines_for("p0", games, "Bind", teammate=True)
        return next(row for row in lines if row["read"] == "open_all")

    check(opens([*calm, short])["pct"] < 0.5, opens([*calm, short]))
    # A 13 to 0 game whose only attack round had a fight 8 seconds in.
    usual = [{**r, "sums": {"first_lethal_attack": [360000.0, 9.0]}, "rounds": 20} for r in calm]
    swept = {**usual[0], "match_id": "swept", "sums": {"first_lethal_attack": [8000.0, 1.0]}}

    def engages(games: list[dict[str, Any]]) -> tuple[float, float]:
        lines = lines_for("p0", games, "Bind", teammate=True)
        fight = next(row for row in lines if row["read"] == "first_lethal_attack")
        pace = next(row for row in lines if row["read"] == "pace")
        return fight["z"], pace["value"]

    was, now = engages(usual), engages([*usual, swept])
    check(max(abs(a - b) for a, b in zip(was, now, strict=True)) < 0.1, (was, now))
    lowest = opens([{**r, "sums": {"open_all": [0.0, 20.0]}} for r in calm])
    check(lowest["pct"] >= 0.01, lowest)
    placed = [{**r, "tier": 0 if i < 5 else 13} for i, r in enumerate([*rows, *rows])]
    check(opens(placed)["band"] == "silver-gold", "placements have no rank")


def _check_casts() -> None:
    from unittest import mock

    from common.sample_read import sample_read

    casts = {
        "casts_c": [20.0, 20.0],
        "casts_q": [14.0, 20.0],
        "casts_e": [34.0, 20.0],
        "casts_x": [4.0, 20.0],
    }
    names = {
        "Jett": {"C": "Cloudburst", "Q": "Updraft", "E": "Tailwind", "X": "Blade Storm"},
        "Sova": {"C": "Owl Drone", "Q": "Shock Bolt", "E": "Recon Bolt", "X": "Hunter's Fury"},
    }
    jett = [sample_read(match_id=f"c{i}", agent="Jett", tier=13, sums=casts) for i in range(6)]
    sova = [sample_read(match_id=f"s{i}", agent="Sova", tier=13, sums=casts) for i in range(6)]
    with mock.patch.object(valapi, "ability_names", side_effect=lambda a: dict(names.get(a, {}))):
        got = {
            row["read"]: row
            for row in lines_for("p0", [*jett, *sova], "Bind", teammate=False, agent="Jett")
            if row["read"].startswith("casts_")
        }
        check(set(got) >= {"casts_c", "casts_q", "casts_e"}, got)
        check(
            got["casts_e"]["kind"] == "tendency"
            and got["casts_e"]["contributing"] == 6
            and got["casts_e"]["ability"] == "Tailwind"
            and got["casts_e"]["headline"] == "Tailwind casts"
            and "Tailwind casts:" in got["casts_e"]["text"],
            got["casts_e"],
        )
        # First game on Sage never pools Jett and Sova basic abilities together.
        sage = {
            row["read"]: row
            for row in lines_for("p0", [*jett, *sova], "Bind", teammate=False, agent="Sage")
            if row["read"].startswith("casts_")
        }
        check(
            not any(k in sage for k in ("casts_c", "casts_q", "casts_e")),
            sage,
        )
        check(
            sage["casts_x"]["contributing"] == 12 and "ability" not in sage["casts_x"],
            sage["casts_x"],
        )
        # In lobby with no locked agent, the most-played agent supplies the ability names.
        lobby = {
            row["read"]: row
            for row in lines_for("p0", [*jett, *sova[:4]], "Bind", teammate=False)
            if row["read"].startswith("casts_")
        }
        check(lobby["casts_e"]["ability"] == "Tailwind", lobby["casts_e"])
        unknown = [
            sample_read(match_id=f"u{i}", agent="FutureAgent", tier=13, sums=casts)
            for i in range(8)
        ]
        check(
            not any(
                row["read"].startswith("casts_") and row["kind"] == "tendency"
                for row in lines_for("p0", unknown, "Bind", teammate=False, agent="FutureAgent")
            ),
            "unknown agents never compare against cross-agent cast averages",
        )


def _check_ladder_units_and_bulldog() -> None:
    from common.sample_read import sample_read

    games = []
    for i in range(20):
        carried = {"Vandal": 19, "Bulldog": 1} if i == 0 else {"Vandal": 20}
        games.append(
            sample_read(
                match_id=f"u{i}",
                map="Ascent",
                agent="Brimstone",
                tier=15,
                rounds=20,
                carried=carried,
                sums={"open_all": [2.0, 20.0], "first_lethal_defense": [336000.0, 10.0]},
                positional={
                    "defense": {"open_rate": 0.1, "forward": 3920.0, "separation": 2576.0},
                    "attack": {"separation": 2400.0},
                },
                positional_rounds={
                    "defense": {"open_rate": 10, "forward": 10, "separation": 10},
                    "attack": {"separation": 10},
                },
            )
        )
    lines = lines_for("p0", games, "", teammate=True, agent="Brimstone")
    by_read = {row["read"]: row for row in lines}
    open_def = by_read["open_rate|defense"]
    check(
        "0 on" not in open_def["evidence"] and not open_def["evidence"].endswith(" on "), open_def
    )
    check(open_def["own"].endswith("%") and "." in open_def["own"], open_def)
    check(open_def["low"].endswith("%") and open_def["high"].endswith("%"), open_def)
    fwd = by_read["forward|defense"]
    check(fwd["own"] == "39.2 m" and fwd["low"].endswith(" m"), fwd)
    spacing = by_read["spacing"]
    check(spacing["own"].endswith(" m") and spacing["low"].endswith(" m"), spacing)
    pace = by_read["pace"]
    check(pace["own"].endswith("s") and pace["low"].endswith("s"), pace)
    bulldog = by_read["carry_bulldog"]
    check(bulldog["own"] == "0.2%", bulldog)
    check(bulldog["pct"] < 0.1, f"0.2% bulldog should sit near bottom: {bulldog}")


def _self_check() -> None:
    check(lines_for("a", [], "Bind", teammate=True) == [], "too few")
    _check_buys()
    _check_weighing()
    _check_casts()
    _check_ladder_units_and_bulldog()
    print("player_lines self-check OK (ties, unnamed guns, short games, placements, casts, ladder)")


if __name__ == "__main__":
    _self_check()
