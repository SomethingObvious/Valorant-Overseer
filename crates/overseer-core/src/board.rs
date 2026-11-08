//! What the bridge broadcasts, typed, with the names `backend/live_match.py`
//! uses. Every field is optional because Riot drops fields mid patch, and a
//! gap is better than a panic.

use serde::Deserialize;

/// Whole numbers read from any JSON number. The backend rounds some of them to
/// two places, and one field serde refuses drops the whole board. The career
/// history in [`crate::profile`] reads its numbers the same way.
pub(crate) mod number {
    use serde::{Deserialize, Deserializer};

    /// A whole number, from whatever number arrived.
    pub(crate) fn whole<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
        Ok(real(d)?.map(|v| v.round().clamp(0.0, f64::from(u32::MAX)) as u32))
    }

    /// A whole number that can be negative: rating earned, a session's net.
    pub(crate) fn signed<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        Ok(real(d)?.map(|v| v.round() as i64))
    }

    /// Any number as an `f64`. Null is `None`, and a string is still an error.
    fn real<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
        let Some(number) = Option::<serde_json::Number>::deserialize(d)? else {
            return Ok(None);
        };
        Ok(number.as_f64())
    }
}

/// A weapon skin, as the store names it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Skin {
    /// What the skin is called.
    pub name: Option<String>,
}

/// One weapon and what is equipped on it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WeaponSkin {
    /// Vandal, Phantom, Operator.
    pub weapon: Option<String>,
    /// What they have on it, if anything.
    pub skin: Option<Skin>,
}

/// A party Riot told us about.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Party {
    /// Riot's own id for the group.
    pub id: Option<String>,
    /// Which of the coloured rails this party gets.
    pub color: Option<String>,
    /// First party, second party, and so on down the board.
    #[serde(deserialize_with = "number::whole")]
    pub number: Option<u32>,
    /// How many of them there are.
    #[serde(deserialize_with = "number::whole")]
    pub size: Option<u32>,
}

/// A party inferred from shared lobbies, for strangers whose party Riot hides.
/// `shared` and `same` are the evidence, shown beside it so it reads as a guess.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StackGuess {
    /// How many the app thinks are together.
    #[serde(deserialize_with = "number::whole")]
    pub size: Option<u32>,
    /// How sure it is, as a percentage.
    #[serde(deserialize_with = "number::whole")]
    pub confidence: Option<u32>,
    /// How many lobbies the two accounts have shared.
    #[serde(deserialize_with = "number::whole")]
    pub shared: Option<u32>,
    /// How many of those they were on the same side for.
    #[serde(deserialize_with = "number::whole")]
    pub same: Option<u32>,
}

/// A run of wins or losses.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Streak {
    /// `W` or `L`.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// How long it has been going.
    #[serde(deserialize_with = "number::whole")]
    pub count: Option<u32>,
}

/// An agent they play, and how much.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TopAgent {
    /// The agent's name.
    pub agent: Option<String>,
    /// Matches on it.
    #[serde(deserialize_with = "number::whole")]
    pub games: Option<u32>,
    /// Their role, as Duelist or Sentinel.
    pub role: Option<String>,
}

/// How they do on the map being played.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MapWinRate {
    /// Percentage won.
    pub win_rate: Option<f64>,
    /// Out of how many.
    #[serde(deserialize_with = "number::whole")]
    pub games: Option<u32>,
}

/// How often this account has shared a lobby with you, from the backend's own
/// log rather than a request to Riot.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Encounter {
    /// Times on your team.
    #[serde(deserialize_with = "number::whole")]
    pub with_count: Option<u32>,
    /// Times against you.
    #[serde(deserialize_with = "number::whole")]
    pub against_count: Option<u32>,
    /// Won together.
    #[serde(deserialize_with = "number::whole")]
    pub wins_with: Option<u32>,
    /// Lost together.
    #[serde(deserialize_with = "number::whole")]
    pub losses_with: Option<u32>,
    /// Beaten them.
    #[serde(deserialize_with = "number::whole")]
    pub wins_against: Option<u32>,
    /// Lost to them.
    #[serde(deserialize_with = "number::whole")]
    pub losses_against: Option<u32>,
    /// Drawn together.
    #[serde(deserialize_with = "number::whole")]
    pub draws_with: Option<u32>,
    /// Drawn against.
    #[serde(deserialize_with = "number::whole")]
    pub draws_against: Option<u32>,
}

impl Encounter {
    /// Every lobby this account has been in with you.
    #[must_use]
    pub fn total(&self) -> u32 {
        // Both came off the socket, and each can be as big as a u32 gets.
        self.with_count
            .unwrap_or(0)
            .saturating_add(self.against_count.unwrap_or(0))
    }
}

/// What Riot hides about a player, under the names the backend sends.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Hidden {
    /// The name, which Riot hides for somebody in streamer mode.
    #[serde(rename = "nameHidden")]
    pub name: bool,
    /// The level, hidden by its owner rather than unknown.
    #[serde(rename = "levelHidden")]
    pub level: bool,
}

/// One player's row, as the backend assembled it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Player {
    /// Riot's account id, the only stable key, since names change and repeat.
    pub puuid: Option<String>,
    /// Display name, already joined with the tag line by the backend.
    pub name: Option<String>,
    /// What Riot is hiding about them, which is a fact worth showing.
    #[serde(flatten)]
    pub hidden: Hidden,
    /// `Blue` or `Red`, as Riot labels them.
    pub team: Option<String>,
    /// True for the account this machine is signed in as.
    pub is_self: bool,
    /// The title they have equipped.
    pub title: Option<String>,
    /// Their card's banner as a file the backend saved, drawn behind the row
    /// until they pick an agent.
    pub card_art: Option<String>,

    /// Agent name, absent until they lock in.
    pub agent: Option<String>,
    /// The agent's role, for the rail glyph.
    pub role: Option<String>,
    /// Their own colour, from Riot's own agent metadata.
    pub agent_color: Option<String>,

    /// Rank name, for example `Gold 2`.
    pub rank: Option<String>,
    /// Rank tier, three per group from Iron at 3. The colour comes off this.
    #[serde(deserialize_with = "number::whole")]
    pub rank_tier: Option<u32>,
    /// Ranked rating within the current tier.
    #[serde(deserialize_with = "number::signed")]
    pub rr: Option<i64>,
    /// What the last match did to that rating.
    #[serde(deserialize_with = "number::signed")]
    pub rr_earned: Option<i64>,
    /// How far the last match really moved them on the ladder, which a rank
    /// up or derank protection can make differ from the match's figure.
    #[serde(deserialize_with = "number::signed")]
    pub rr_actual: Option<i64>,
    /// Their place on the leaderboard, for the ranks that have one.
    #[serde(deserialize_with = "number::whole")]
    pub leaderboard: Option<u32>,
    /// Best rank ever reached.
    pub peak_rank: Option<String>,
    /// Tier of that peak.
    #[serde(deserialize_with = "number::whole")]
    pub peak_rank_tier: Option<u32>,
    /// The act it was reached in, as Riot labels acts.
    pub peak_act: Option<String>,
    /// Where they finished the previous act.
    pub previous_rank: Option<String>,

    /// Kills over deaths across the last few matches, not a career figure.
    pub kd: Option<f64>,
    /// Headshot percentage over those same matches.
    pub hs_pct: Option<f64>,
    /// Win rate over the career the backend could see.
    pub win_rate: Option<f64>,
    /// Matches behind that win rate.
    #[serde(deserialize_with = "number::whole")]
    pub games: Option<u32>,
    /// One letter per recent match, newest first.
    pub form: Vec<String>,
    /// The run they are on.
    pub streak: Option<Streak>,
    /// What they play most.
    pub top_agents: Vec<TopAgent>,
    /// How they do on this map.
    pub map_win_rate: Option<MapWinRate>,

    /// Account level, or zero when they have hidden it.
    #[serde(deserialize_with = "number::whole")]
    pub level: Option<u32>,
    /// What they have equipped, when the backend could see it.
    pub weapons: Vec<WeaponSkin>,

    /// The party Riot says they are in.
    pub party: Option<Party>,
    /// The party the app thinks they are in.
    pub stack_guess: Option<StackGuess>,
    /// How often you have played with or against them.
    pub encounter: Option<Encounter>,

    /// Whether the weighed signals came to a flag.
    pub smurf: bool,
    /// The signals themselves, flagged or not, in the backend's words.
    pub smurf_reasons: Vec<String>,
    /// The same signals as the panel's rows, each a label, a value and a note.
    pub smurf_evidence: Vec<Evidence>,
    /// The tags the backend worked out for itself, most useful first.
    pub auto_tags: Vec<AutoTag>,
    /// The pregame brief: what they tend to do, each line with the count
    /// behind it, composed for this map and this side of the lobby. The
    /// panel's History disclosure lists it.
    pub brief: Vec<BriefLine>,
    /// The Tendencies section as the panel draws it, composed by the backend
    /// for this round: one finding, one buy block, one footer.
    pub tendencies: Option<Tendencies>,
}

/// The Tendencies section of a player's card, laid out by the backend.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tendencies {
    /// "Tendencies", or "Your history" on the user's own card.
    pub title: Option<String>,
    /// Their pace in a word, aggressive, passive or even, with the
    /// percentile among peers behind it.
    pub tag: Option<TendenciesFinding>,
    /// What they tend to do against peers, up to three lines, every
    /// readable player.
    pub habits: Vec<TendenciesFinding>,
    /// The one finding about this round, if one earned it.
    pub main: Option<TendenciesFinding>,
    /// What they held on this kind of round, when the round has a kind.
    pub buy: Option<TendenciesBuy>,
    /// Their spacing against peers, as a secondary line.
    pub style: Option<TendenciesFinding>,
    /// What to say when nothing earned a place; empty otherwise.
    pub empty: Option<String>,
    /// The sample and how much of it was on this lobby's agent.
    pub footer: Option<String>,
}

/// A finding: the words, the figures under them, what to do about it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TendenciesFinding {
    /// The words: the habit, the pace word, or the callout.
    pub headline: Option<String>,
    /// The figures behind it, in a sentence.
    pub evidence: Option<String>,
    /// What to do about it, when there is something; empty otherwise.
    pub suggest: Option<String>,
    /// The share of peers below them, for the curve.
    pub pct: Option<f32>,
    /// Their position in standard deviations of peers' means, for the curve.
    pub pos: Option<f32>,
    /// What the left end of the curve means.
    pub left: Option<String>,
    /// What the right end of the curve means.
    pub right: Option<String>,
    /// The real shape of peers, as a density per bin from `lo` to `hi`;
    /// empty for a normal curve.
    pub curve: Vec<f32>,
    /// The value at the curve's left end.
    pub lo: Option<f32>,
    /// The value at the curve's right end.
    pub hi: Option<f32>,
    /// Their figure, for the chart; empty when the chart prints none.
    pub own: Option<String>,
    /// The peers' figure, for the chart; empty when the chart prints none.
    pub peers: Option<String>,
    /// The percentile at the mark, read left to right.
    pub share: Option<String>,
}

/// A buy block: the family and its rounds, the guns, the armor.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TendenciesBuy {
    /// The family and its rounds, or the forecast's context.
    pub label: Option<String>,
    /// The guns over the rounds, or with their odds.
    pub guns: Option<String>,
    /// The armor over the rounds, or with its odds.
    pub armor: Option<String>,
    /// The guns drawn as icons, each with its odds or count.
    pub items: Vec<TendenciesGun>,
}

/// One gun in a buy block's icon row.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TendenciesGun {
    /// The weapon's name, as valorant-api names it.
    pub name: Option<String>,
    /// Its odds this round, or its count over past rounds.
    pub value: Option<String>,
}

/// One line of the pregame brief, in the backend's words.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BriefLine {
    /// What sort of line: tendency, positional, buy or record.
    pub kind: Option<String>,
    /// The read it came from, as the research names it.
    pub read: Option<String>,
    /// The line itself, with its figures and counts.
    pub text: Option<String>,
    /// The line in a few words, for the panel.
    pub headline: Option<String>,
    /// The figures behind the headline, in small print.
    pub evidence: Option<String>,
    /// How far from their peers, in the norm's standard deviations.
    pub strength: Option<f64>,
    /// The share of peers below them, from 0 to 1, for a line measured
    /// against peers.
    pub pct: Option<f32>,
    /// Whether the line earned a place on the panel: at most two do.
    pub show: bool,
    /// The line as the panel says it, the measurement with its direction.
    pub shown: Option<String>,
    /// The plain count behind it: in how many matches, against what.
    pub shown_evidence: Option<String>,
    /// Which agents the history covers, when that is not the lobby's.
    pub scope: Option<String>,
    /// Whether this buy family is the one for the round coming.
    pub now: bool,
    /// What the line allows, for a teammate or an opponent; empty unless
    /// the line cleared the bar.
    pub suggest: Option<String>,
    /// Whether the read stands out from the player's peers.
    pub flag: bool,
    /// How many matches the line rests on.
    #[serde(deserialize_with = "number::whole")]
    pub matches: Option<u32>,
}

/// One line of why an account is worth a look, as the panel draws it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Evidence {
    /// What the number is, as Level or Peak.
    pub label: String,
    /// The number itself, or a rank.
    pub value: String,
    /// What it is out of or when, as "over 18 games" or "V25 Act 3".
    pub note: Option<String>,
}

/// A tag the backend worked out from what it had already fetched.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoTag {
    /// The word, lowercase, for the row.
    pub tag: Option<String>,
    /// The sentence it was read from, with its numbers, for the panel.
    pub why: Option<String>,
    /// What the word means, for somebody meeting it for the first time.
    pub means: Option<String>,
    /// What sort of thing it is: weapon, economy, duels, agent, tendencies,
    /// form, history, rank or map.
    pub kind: Option<String>,
    /// Where Settings put it on a row, first to last. Without it the row
    /// orders by kind.
    #[serde(skip)]
    pub order: Option<u8>,
}

impl Player {
    /// The name to draw, which is never empty.
    #[must_use]
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or("-")
    }

    /// How many times you have met them, from whichever record exists.
    #[must_use]
    pub fn met(&self) -> u32 {
        self.encounter.as_ref().map_or(0, Encounter::total)
    }

    /// The agents they play most, most played first, three at most.
    #[must_use]
    pub fn mains(&self) -> Vec<&TopAgent> {
        let mut mains: Vec<&TopAgent> = self
            .top_agents
            .iter()
            .filter(|a| a.agent.is_some())
            .collect();
        mains.sort_by_key(|a| std::cmp::Reverse(a.games.unwrap_or(0)));
        mains.truncate(3);
        mains
    }

    /// The role at least two of their mains share, like Duelist, when there
    /// is one. Two of three is already a habit worth knowing in agent select.
    #[must_use]
    pub fn main_role(&self) -> Option<&str> {
        let roles: Vec<&str> = self
            .mains()
            .into_iter()
            .filter_map(|a| a.role.as_deref())
            .collect();
        roles
            .iter()
            .copied()
            .find(|role| roles.iter().filter(|r| *r == role).count() >= 2)
    }
}

/// A team's numbers, as the backend averaged them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamStats {
    /// The average rank, in words.
    #[serde(rename = "avgRank")]
    pub rank: Option<String>,
    /// The average K/D across the side.
    #[serde(rename = "avgKd")]
    pub kd: Option<f64>,
    /// The average win rate across the side.
    #[serde(rename = "avgWinRate")]
    pub win_rate: Option<f64>,
}

/// One ranked match in today's session.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionPoint {
    /// Which map it was on.
    pub map: Option<String>,
    /// Victory, Defeat or Draw, in Riot's words.
    pub result: Option<String>,
    /// What it did to the rating.
    #[serde(deserialize_with = "number::signed")]
    pub delta: Option<i64>,
    /// How far it really moved the rating.
    #[serde(deserialize_with = "number::signed")]
    pub actual: Option<i64>,
    /// The rating after it.
    #[serde(deserialize_with = "number::signed")]
    pub rr: Option<i64>,
}

/// Today, in ranked rating.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    /// The sum of the deltas below.
    #[serde(deserialize_with = "number::signed")]
    pub net: Option<i64>,
    /// How far the session really moved the rating, when every match says.
    #[serde(deserialize_with = "number::signed")]
    pub actual: Option<i64>,
    /// One entry per match, oldest first.
    pub points: Vec<SessionPoint>,
}

/// The score, once there is one.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Score {
    /// Rounds your side has won.
    #[serde(deserialize_with = "number::whole")]
    pub ally: Option<u32>,
    /// Rounds the other side has won.
    #[serde(deserialize_with = "number::whole")]
    pub enemy: Option<u32>,
    /// Which round is being played.
    #[serde(deserialize_with = "number::whole")]
    pub round: Option<u32>,
}

/// How far through agent select the lobby is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LockProgress {
    /// How many have locked in.
    #[serde(deserialize_with = "number::whole")]
    pub locked: Option<u32>,
    /// Out of how many.
    #[serde(deserialize_with = "number::whole")]
    pub total: Option<u32>,
}

/// How far the rows have read back, while they are still reading.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reading {
    /// The share of the games in hand, from 0 to 1.
    pub progress: f32,
    /// When the backend expects the last of them, in seconds since 1970.
    pub done_at: f64,
    /// How many games each row reads back to.
    #[serde(deserialize_with = "number::whole")]
    pub games: Option<u32>,
}

/// Something the backend wants said out loud.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Notice {
    /// How loudly to say it.
    pub level: Option<String>,
    /// What to do about it.
    pub action: Option<String>,
    /// The thing itself.
    pub message: Option<String>,
}

/// A lobby, an agent select or a live match, as one frame.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Board {
    /// `MENUS`, `PREGAME`, `INGAME` or a waiting state.
    pub state: Option<String>,
    /// The same thing in words, for the header.
    pub state_label: Option<String>,
    /// Map name, once there is one.
    pub map: Option<String>,
    /// Queue name, once there is one.
    pub mode: Option<String>,
    /// Which side we start on, or are on now.
    pub side: Option<String>,
    /// Riot's id for the match, which changes when a new one starts.
    pub match_id: Option<String>,
    /// The team this account is on, so the board knows which block is ours.
    pub self_team: Option<String>,
    /// Everyone the backend could see, both teams once the match starts.
    pub players: Vec<Player>,
    /// Each side's averages, keyed by `Blue` and `Red`.
    pub team_stats: std::collections::HashMap<String, TeamStats>,
    /// The score, once the match has started.
    pub score: Option<Score>,
    /// How far through agent select the lobby is.
    pub lock_progress: Option<LockProgress>,
    /// The backend's estimate, as a percentage for your side.
    pub win_prob: Option<f64>,
    /// Today, in ranked rating.
    pub session: Option<Session>,
    /// Something the backend wants said out loud.
    pub notice: Option<Notice>,
    /// What a board with no one on it waits on: `riot`, `game` or `match`.
    pub waiting: Option<String>,
    /// Your own row off the last board that had it, which the window can
    /// show while nothing can be read.
    pub you: Option<Saved>,
    /// Set on a match's board held through a dropped connection: when it was
    /// last read, in seconds since 1970.
    pub held_since: Option<f64>,
    /// How far the rows have read back, while they are still reading.
    pub reading: Option<Reading>,
}

/// Your row as the backend last kept it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// The row itself, as it came on the board.
    pub player: Player,
    /// When it was kept, in seconds since 1970.
    pub at: Option<f64>,
}

impl Board {
    /// The players on one side, in the order the backend sent them.
    #[must_use]
    pub fn team<'a>(&'a self, team: &str) -> Vec<&'a Player> {
        self.players
            .iter()
            .filter(|p| p.team.as_deref() == Some(team))
            .collect()
    }

    /// How many accounts on the board came back flagged.
    #[must_use]
    pub fn flagged(&self) -> usize {
        self.players.iter().filter(|p| p.smurf).count()
    }

    /// The numbers for one side, if the backend sent them.
    #[must_use]
    pub fn stats(&self, team: &str) -> Option<&TeamStats> {
        self.team_stats.get(team)
    }
}

#[cfg(test)]
mod tests {
    use super::{Board, Encounter, Player, TopAgent};

    /// Two counts as big as the socket allows add up to the most a u32 holds,
    /// not a panic in a debug build and a wrap to a small number in release.
    #[test]
    fn a_huge_encounter_total_saturates() {
        let json = r#"{"withCount": 4294967295, "againstCount": 1e12}"#;
        let encounter: Encounter = serde_json::from_str(json).expect("two numbers");
        assert_eq!(encounter.total(), u32::MAX);
    }

    /// The backend sends an empty frame between a match ending and the menus.
    #[test]
    fn empty_frame_parses() {
        let board: Board = serde_json::from_str("{}").expect("an empty object is a valid board");
        assert!(board.players.is_empty());
        assert_eq!(board.flagged(), 0);
    }

    /// An unknown field is Riot adding something, and a player with only a
    /// name still draws.
    #[test]
    fn unknown_fields_and_missing_ones_are_survivable() {
        let json = r#"{
            "state": "INGAME",
            "somethingRiotAddedLater": 7,
            "players": [
                {"name": "A#EU", "team": "Blue", "smurf": true, "kd": 1.5},
                {"name": "B#EU", "team": "Red"}
            ]
        }"#;
        let board: Board = serde_json::from_str(json).expect("a partial board is still a board");
        assert_eq!(board.state.as_deref(), Some("INGAME"));
        assert_eq!(board.team("Blue").len(), 1);
        assert_eq!(board.team("Red").len(), 1);
        assert_eq!(board.flagged(), 1);
        let first = board.players.first().expect("two players were sent");
        assert_eq!(first.kd, Some(1.5));
        let second = board.players.get(1).expect("two players were sent");
        assert_eq!(second.kd, None);
        assert!(!second.smurf);
        assert_eq!(second.met(), 0);
    }

    /// The whole payload as the backend sends it, so a field added in Python
    /// and missed here shows up.
    #[test]
    fn the_rich_fields_all_arrive() {
        let json = r#"{
            "state": "INGAME",
            "matchId": "m-1",
            "selfTeam": "Blue",
            "winProb": 56.0,
            "score": {"ally": 3, "enemy": 1, "round": 5},
            "teamStats": {"Blue": {"avgRank": "Gold 1", "avgKd": 1.5, "smurfCount": 1}},
            "session": {"net": -1, "points": [{"map": "Icebox", "result": "Victory", "delta": 22}]},
            "players": [{
                "name": "A#EU", "team": "Blue", "isSelf": true, "title": "Legend",
                "agent": "KAY/O", "role": "Initiator", "rank": "Gold 2", "rankTier": 13,
                "rr": 37, "rrEarned": -12, "leaderboard": 412, "peakRank": "Gold 3",
                "peakRankTier": 14, "peakAct": "V25 Act 4", "previousRank": "Gold 1",
                "kd": 0.91, "hsPct": 33.0, "winRate": 52.0, "games": 118,
                "form": ["W", "L", "W"], "streak": {"type": "W", "count": 2},
                "topAgents": [{"agent": "KAY/O", "games": 42}],
                "mapWinRate": {"winRate": 67.0, "games": 6},
                "level": 154, "levelHidden": false,
                "weapons": [{"weapon": "Vandal", "skin": {"name": "Reaver"}}],
                "party": {"id": "p1", "number": 1, "size": 2},
                "stackGuess": {"size": 3, "confidence": 88, "shared": 9, "same": 7},
                "encounter": {"withCount": 3, "againstCount": 1, "winsWith": 2},
                "autoTags": [{"tag": "op", "why": "Carried the Operator in 9 of 40 rounds"}]
            }]
        }"#;
        let board: Board = serde_json::from_str(json).expect("the real payload parses");
        let player = board.players.first().expect("one player");
        assert_eq!(player.title.as_deref(), Some("Legend"));
        assert_eq!(player.rr_earned, Some(-12));
        assert_eq!(player.leaderboard, Some(412));
        assert_eq!(player.previous_rank.as_deref(), Some("Gold 1"));
        assert_eq!(player.hs_pct, Some(33.0));
        assert_eq!(player.form.len(), 3);
        assert_eq!(player.streak.as_ref().and_then(|s| s.count), Some(2));
        assert_eq!(player.top_agents.first().and_then(|a| a.games), Some(42));
        assert_eq!(player.map_win_rate.as_ref().and_then(|m| m.games), Some(6));
        assert_eq!(player.weapons.len(), 1);
        assert_eq!(
            player.stack_guess.as_ref().and_then(|s| s.confidence),
            Some(88)
        );
        assert_eq!(player.met(), 4);
        assert_eq!(
            player.auto_tags.first().and_then(|t| t.tag.as_deref()),
            Some("op")
        );
        assert_eq!(board.score.as_ref().and_then(|s| s.round), Some(5));
        assert_eq!(board.session.as_ref().map(|s| s.points.len()), Some(1));
        assert_eq!(board.win_prob, Some(56.0));
    }

    /// A loose `round(x, 2)` in the backend has to cost a rounding, not the
    /// whole board.
    #[test]
    fn a_whole_number_with_a_decimal_point_still_arrives() {
        let json = r#"{
            "players": [{"level": 154.0, "rr": 37.4, "rrEarned": -12.6,
                         "rankTier": 12.0, "games": 118.0}],
            "teamStats": {"Blue": {"avgRankTier": 12.6, "smurfCount": 1.0}},
            "score": {"ally": 3.0, "enemy": 1.0, "round": 5.0}
        }"#;
        let board: Board = serde_json::from_str(json).expect("a rounded board would not read");
        let player = board.players.first().expect("no player");
        assert_eq!(player.level, Some(154));
        assert_eq!(player.rr, Some(37), "37.4 did not round to 37");
        assert_eq!(player.rr_earned, Some(-13), "-12.6 did not round to -13");
        assert_eq!(player.games, Some(118));
        assert_eq!(board.score.and_then(|s| s.round), Some(5));
    }

    /// Two mains in one role name it, and three in three roles name none.
    #[test]
    fn a_role_needs_two_mains() {
        let main = |agent: &str, games: u32, role: &str| TopAgent {
            agent: Some(agent.to_owned()),
            games: Some(games),
            role: Some(role.to_owned()),
        };
        let mut player = Player {
            top_agents: vec![
                main("Omen", 4, "Controller"),
                main("Jett", 11, "Duelist"),
                main("Raze", 7, "Duelist"),
            ],
            ..Player::default()
        };
        assert_eq!(
            player.mains().first().and_then(|a| a.agent.as_deref()),
            Some("Jett")
        );
        assert_eq!(player.main_role(), Some("Duelist"));
        player.top_agents.pop();
        player.top_agents.push(main("Sova", 7, "Initiator"));
        assert_eq!(player.main_role(), None);
    }
}
