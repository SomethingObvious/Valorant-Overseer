//! Your last few matches with their end-of-game scoreboards, typed: what
//! `handle_data_request("history")` in `backend/app.py` sends for the History
//! screen, every field optional as in [`crate::board`].

use serde::Deserialize;

use crate::board::number;

/// The matches that came back, newest first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Recent {
    /// Account these games belong to, when known.
    pub puuid: Option<String>,
    /// One per match.
    pub games: Vec<Game>,
    /// How many were asked for, which can be more than exist.
    #[serde(deserialize_with = "number::whole")]
    pub asked: Option<u32>,
    /// Set when Riot held some back, so fewer came than exist.
    pub partial: bool,
    /// When these were kept, in seconds since 1970, when Riot couldn't be
    /// asked and the backend sent the last ones it had instead.
    pub saved_at: Option<f64>,
}

/// One match, as you saw it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Game {
    /// Riot's own id for it.
    pub match_id: Option<String>,
    /// Where it was played.
    pub map: Option<String>,
    /// Competitive, Swiftplay, Spike Rush.
    pub mode: Option<String>,
    /// When it started, in milliseconds since the epoch.
    #[serde(deserialize_with = "number::signed")]
    pub started_at: Option<i64>,
    /// How long it ran, in milliseconds.
    #[serde(deserialize_with = "number::signed")]
    pub length_ms: Option<i64>,
    /// Rounds played in the match, when the mode has rounds.
    #[serde(deserialize_with = "number::whole")]
    pub rounds: Option<u32>,
    /// Your rounds, then theirs. Absent in a deathmatch.
    pub score: Option<[u32; 2]>,
    /// Victory, Defeat or Draw, from your side.
    pub result: Option<String>,
    /// What it did to your rating. Absent outside competitive.
    #[serde(deserialize_with = "number::signed")]
    pub rr_delta: Option<i64>,
    /// The RR it left you on, in the rank it left you at.
    #[serde(deserialize_with = "number::signed")]
    pub rr_after: Option<i64>,
    /// The rank it left you at, as a tier.
    #[serde(deserialize_with = "number::whole")]
    pub tier_after: Option<u32>,
    /// The rank it left you at, by name.
    pub rank_after: Option<String>,
    /// The rank you went into it at, as a tier.
    #[serde(deserialize_with = "number::whole")]
    pub tier_before: Option<u32>,
    /// Your side's id, which the players carry too.
    pub your_team: Option<String>,
    /// Everybody, best combat score first.
    pub players: Vec<Line>,
    /// What you usually do in this mode, to set your line against. Absent
    /// with too few earlier games to say.
    pub usual: Option<Usual>,
    /// Your ability casts in this match, in C, Q, E, and X order, when Riot listed them.
    pub abilities: Option<Vec<AbilityCasts>>,
}

/// One of your abilities in a match, how often you cast it, and what peers average.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AbilityCasts {
    /// Keybind slot: C, Q, E, or X.
    pub key: String,
    /// Ability name, when valorant-api listed it.
    pub name: Option<String>,
    /// Path to a cached ability icon on disk, when already downloaded.
    pub icon: Option<String>,
    /// Total casts in the match.
    #[serde(deserialize_with = "number::whole")]
    pub casts: Option<u32>,
    /// Casts per round, absent in one-round modes.
    pub per_round: Option<f64>,
    /// Competitive peers' average casts per round on this agent and rank band.
    pub peers: Option<f64>,
}

/// Your averages over the games of one mode that came before a match.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Usual {
    /// How many games they are over.
    #[serde(deserialize_with = "number::whole")]
    pub games: Option<u32>,
    /// Kills over deaths, across all of them.
    pub kd: Option<f64>,
    /// Average combat score.
    pub acs: Option<f64>,
    /// Average damage a round.
    pub adr: Option<f64>,
    /// Headshots as a share of hits, as a percentage.
    pub hs_pct: Option<f64>,
    /// Rounds with a kill, an assist, a survival or a trade, as a percentage.
    pub kast: Option<f64>,
}

/// One player's line on a scoreboard.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Line {
    /// Their name and tag.
    pub name: Option<String>,
    /// Which side they were on.
    pub team: Option<String>,
    /// Who they played.
    pub agent: Option<String>,
    /// Kills.
    #[serde(deserialize_with = "number::whole")]
    pub kills: Option<u32>,
    /// Deaths.
    #[serde(deserialize_with = "number::whole")]
    pub deaths: Option<u32>,
    /// Assists.
    #[serde(deserialize_with = "number::whole")]
    pub assists: Option<u32>,
    /// Average combat score.
    #[serde(deserialize_with = "number::whole")]
    pub acs: Option<u32>,
    /// Average damage a round.
    #[serde(deserialize_with = "number::whole")]
    pub adr: Option<u32>,
    /// Headshots as a share of hits, as a percentage.
    #[serde(deserialize_with = "number::whole")]
    pub hs_pct: Option<u32>,
    /// Rounds with a kill, an assist, a survival or a trade, as a percentage.
    #[serde(deserialize_with = "number::whole")]
    pub kast: Option<u32>,
    /// Rounds they got the first kill of.
    #[serde(deserialize_with = "number::whole")]
    pub first_bloods: Option<u32>,
    /// Ability casts in C, Q, E, and X order, when Riot listed them.
    pub casts: Option<[u32; 4]>,
    /// Ability names in C, Q, E, and X order, when valorant-api listed them.
    pub ability_names: Option<[String; 4]>,
    /// Their rank in that game, as a tier.
    #[serde(deserialize_with = "number::whole")]
    pub tier: Option<u32>,
    /// Their rank in that game, by name.
    pub rank: Option<String>,
    /// Their peak as a tier, from the lobby or asked of Riot later, and 0
    /// for an account that never won a ranked game.
    #[serde(deserialize_with = "number::whole")]
    pub peak: Option<u32>,
    /// That peak by name.
    pub peak_rank: Option<String>,
    /// How many other games you have had with or against them.
    #[serde(deserialize_with = "number::whole")]
    pub met: Option<u32>,
    /// Whether this is you.
    pub is_subject: bool,
}

#[cfg(test)]
mod tests {
    use super::Recent;

    #[test]
    fn abilities_and_casts_deserialize_with_full_or_missing_fields() {
        let raw = serde_json::json!({
            "games": [
                {
                    "matchId": "m1",
                    "rounds": 24,
                    "abilities": [
                        {"key": "C", "name": "Cloudburst", "icon": "C:/a.png", "casts": 15.0, "perRound": 0.65, "peers": 0.55},
                        {"key": "X", "name": null, "icon": null, "casts": 3, "perRound": 0.13, "peers": null}
                    ],
                    "players": [
                        {"name": "A#1", "casts": [15, 3, 31, 3], "abilityNames": ["Cloudburst", "Updraft", "Tailwind", "Blade Storm"]},
                        {"name": "B#2", "casts": null}
                    ]
                },
                {
                    "matchId": "legacy",
                    "abilities": null,
                    "players": [{"name": "Old#1"}]
                }
            ]
        });
        let parsed: Recent = serde_json::from_value(raw).unwrap();
        let first = parsed.games.first().unwrap();
        assert_eq!(first.rounds, Some(24));
        let abs = first.abilities.as_deref().unwrap();
        assert_eq!(abs.len(), 2);
        assert_eq!(abs.first().and_then(|a| a.casts), Some(15));
        assert_eq!(abs.first().and_then(|a| a.peers), Some(0.55));
        assert_eq!(abs.get(1).and_then(|a| a.peers), None);
        assert_eq!(
            first.players.first().and_then(|p| p.casts),
            Some([15, 3, 31, 3])
        );
        assert_eq!(first.players.get(1).and_then(|p| p.casts), None);
        let legacy = parsed.games.get(1).unwrap();
        assert!(legacy.abilities.is_none());
        assert_eq!(legacy.players.first().and_then(|p| p.casts), None);
    }
}
