# Copyright 2026 SomethingObvious. PolyForm Strict 1.0.0, see LICENSE.md.
"""One match's reads, as the self-checks of the brief's modules start from."""

from __future__ import annotations

from typing import Any

_RATES = ("open_rate", "open_kill_rate", "open_death_rate")
_SIDES = ("attack", "defense")


def sample_buys(**families: dict[str, float]) -> dict[str, dict[str, float]]:
    """Return the buys of one match, with nothing in the families that aren't given."""
    kinds = ("pistol", "after_lost_pistol", "low", "mid", "full")
    return {k: {"rounds": 0.0, "spent": 0.0, **families.get(k, {})} for k in kinds}


def sample_read(**fields: Any) -> dict[str, Any]:
    """Return a Jett's reads from a Gold match of one round, with these fields changed."""
    return {
        "match_id": "m",
        "map": "Bind",
        "agent": "Jett",
        "tier": 13,
        "party_size": None,
        "rounds": 1,
        "carried": {"Ghost": 1},
        "unresolved_weapons": 0,
        "sums": {},
        "buys": sample_buys(),
        "opening": {"lost": {"forced": 1}, "forced": {"ghost": 1}},
        "positional": {side: dict.fromkeys(_RATES, 0.0) for side in _SIDES},
        "positional_rounds": {side: dict.fromkeys(_RATES, 1) for side in _SIDES},
        **fields,
    }
