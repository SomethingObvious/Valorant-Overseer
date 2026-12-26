//! One account's history, typed: what `handle_data_request("profile")` in
//! `backend/app.py` sends when a player is clicked, every field optional as in
//! [`crate::board`].

use serde::Deserialize;

use crate::board::number;

/// Somebody who was on your side in one of these matches.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CoPlayer {
    /// Their name and tag.
    pub name: Option<String>,
    /// How many of these matches you both appeared in.
    #[serde(deserialize_with = "number::whole")]
    pub shared_matches: Option<u32>,
    /// How many of the finished ones you won together, as a percentage.
    #[serde(deserialize_with = "number::whole")]
    pub win_rate: Option<u32>,
}

/// One weapon and how much of their killing it did.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Gun {
    /// Vandal, Phantom, Operator.
    pub name: Option<String>,
    /// Kills with it across this history.
    #[serde(deserialize_with = "number::whole")]
    pub kills: Option<u32>,
    /// What share of their kills that is, as a percentage.
    #[serde(deserialize_with = "number::whole")]
    pub share: Option<u32>,
    /// Hits to the head over all hits with it, as a percentage. Absent when
    /// it landed none, as an agent's explosives don't.
    #[serde(deserialize_with = "number::whole")]
    pub hs_pct: Option<u32>,
}

/// How often they force buy after losing a pistol round, which is the most
/// readable habit in the game.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ForceHabit {
    /// How many times they could have.
    #[serde(deserialize_with = "number::whole")]
    pub chances: Option<u32>,
    /// How many of those they forced, as a percentage.
    #[serde(deserialize_with = "number::whole")]
    pub pct: Option<u32>,
}

/// What they take into the round after winning a pistol.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BonusBuy {
    /// The weapon.
    pub name: Option<String>,
    /// What share of their bonus rounds that is.
    #[serde(deserialize_with = "number::whole")]
    pub share: Option<u32>,
}

/// The averages across the whole history, so one odd match does not read as a
/// trend.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Averages {
    /// How many matches these numbers cover, which says how far to trust them.
    #[serde(deserialize_with = "number::whole")]
    pub games: Option<u32>,
    /// Kills per match.
    pub kills: Option<f64>,
    /// Deaths per match.
    pub deaths: Option<f64>,
    /// Assists per match.
    pub assists: Option<f64>,
}

/// One match out of the history.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CareerMatch {
    /// Where it was played.
    pub map: Option<String>,
    /// Competitive, Unrated, Swiftplay.
    pub mode: Option<String>,
    /// Victory, Defeat, Draw.
    pub result: Option<String>,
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
    /// Kills over deaths for this match alone.
    pub kd: Option<f64>,
    /// What the match did to their rating. Absent outside competitive.
    #[serde(deserialize_with = "number::signed")]
    pub rr_delta: Option<i64>,
    /// How far it moved them up or down the ladder, which rank protection
    /// can keep apart from what the match was worth.
    #[serde(deserialize_with = "number::signed")]
    pub rr_moved: Option<i64>,
    /// The rank they went into it at.
    pub rank_before: Option<String>,
    /// The rating they were on afterwards.
    #[serde(deserialize_with = "number::whole")]
    pub rr_after: Option<u32>,
    /// The tier they were on afterwards.
    #[serde(deserialize_with = "number::whole")]
    pub tier_after: Option<u32>,
    /// That tier's name.
    pub rank_after: Option<String>,
}

impl CareerMatch {
    /// Whether this match moved a competitive rating, which puts it on the
    /// rating chart. A placement has no rank to move yet.
    #[must_use]
    pub const fn is_ranked(&self) -> bool {
        self.rr_after.is_some() && matches!(self.tier_after, Some(3..))
    }

    /// Whether it was won, the one place that knows how the backend spells it.
    #[must_use]
    pub fn won(&self) -> bool {
        self.result
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("victory"))
    }
}

/// Everything a `profile` request answers with.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    /// Newest first, which is the order everything below assumes.
    pub matches: Vec<CareerMatch>,
    /// Their last twenty ranked games, newest first, since `matches` mixes in
    /// every mode.
    pub rating: Vec<CareerMatch>,
    /// Whether Riot kept part of it back, so it's worth asking again soon.
    pub partial: bool,
    /// Whether the rest is only held up by Riot's limit, and this is what was in hand.
    pub waiting: bool,
    /// How many matches Riot was asked for.
    #[serde(deserialize_with = "number::whole")]
    pub asked: Option<u32>,
    /// The averages over all of them.
    pub averages: Averages,
    /// Who they keep turning up with.
    pub co_players: Vec<CoPlayer>,
    /// `log` when those came from every lobby this app has recorded with
    /// you, rather than from these matches.
    pub co_players_from: Option<String>,
    /// Which guns did the killing.
    pub top_guns: Vec<Gun>,
    /// Whether they force after a lost pistol.
    pub force_habit: ForceHabit,
    /// What they buy after winning one.
    pub bonus_buys: Vec<BonusBuy>,
    /// How many bonus rounds there were to buy in.
    #[serde(deserialize_with = "number::whole")]
    pub bonus_rounds: Option<u32>,
}

impl Profile {
    /// The rating after each ranked match, oldest first, taken from `matches`
    /// when an older backend sent no `rating`.
    #[must_use]
    pub fn rating_run(&self) -> Vec<&CareerMatch> {
        let source = if self.rating.is_empty() {
            &self.matches
        } else {
            &self.rating
        };
        let mut run: Vec<&CareerMatch> = source.iter().filter(|m| m.is_ranked()).collect();
        run.reverse();
        run
    }
}

#[cfg(test)]
mod tests {
    use super::{CareerMatch, Profile};

    #[test]
    fn placements_arent_on_the_rating_chart() {
        let played = |tier| CareerMatch {
            rr_after: Some(0),
            tier_after: tier,
            ..CareerMatch::default()
        };
        let profile = Profile {
            matches: vec![played(Some(0)), played(None), played(Some(3))],
            ..Profile::default()
        };
        assert_eq!(profile.rating_run().len(), 1);
    }
}
