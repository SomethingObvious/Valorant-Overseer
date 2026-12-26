//! The times you have met them before.

use egui::{Color32, Ui};
use overseer_core::Player;
use overseer_ui::colour;

use super::{count, dash, stat, subheading};

pub(super) fn met(ui: &mut Ui, player: &Player) {
    let Some(encounter) = player.encounter.as_ref().filter(|e| e.total() > 0) else {
        return;
    };
    subheading(
        ui,
        &format!("Met {} Before", count(encounter.total(), "Time")),
        colour::TEXT_DIM,
    );
    let with = encounter.with_count.unwrap_or(0);
    if with > 0 {
        stat(
            ui,
            "With",
            &record(
                encounter.wins_with,
                encounter.losses_with,
                encounter.draws_with,
            ),
            colour::TEXT,
            "",
        );
    }
    let against = encounter.against_count.unwrap_or(0);
    if against > 0 {
        stat(
            ui,
            "Against",
            &record(
                encounter.wins_against,
                encounter.losses_against,
                encounter.draws_against,
            ),
            colour::TEXT,
            "",
        );
    }
    if let Some(last) = encounter.last.as_ref() {
        last_met(ui, last);
    }
}

fn last_met(ui: &mut Ui, last: &overseer_core::Meeting) {
    let Some(at) = last.at else {
        return;
    };
    let now = crate::update::now().saturating_mul(1000);
    let when = crate::history::ago(now, (at * 1000.0) as i64);
    let game = match (last.mode.as_deref(), last.map.as_deref()) {
        (Some(mode), Some(map)) => format!("{mode} on {map}"),
        (mode, map) => mode.or(map).unwrap_or_default().to_owned(),
    };
    stat(ui, "Last Met", &when, colour::TEXT, "");
    if !game.is_empty() {
        stat(ui, "Game", &game, colour::TEXT, "");
    }
    let result = outcome(last.result.as_deref().unwrap_or_default());
    if let Some((word, tint)) = result {
        stat(ui, "Result", word, tint, "");
    }
    let side = match last.side.as_deref() {
        Some("with") => "Teammate",
        Some("against") => "Enemy",
        _ => return,
    };
    let score = match (last.kills, last.deaths, last.assists) {
        (Some(k), Some(d), Some(a)) => Some(format!("{k}/{d}/{a}")),
        _ => None,
    };
    let played = match (score, last.agent.as_deref()) {
        (Some(score), Some(agent)) => format!("{score} on {agent}"),
        (Some(score), None) => score,
        (None, Some(agent)) => agent.to_owned(),
        (None, None) => dash(),
    };
    stat(ui, side, &played, colour::TEXT, "");
}

/// How a game with them ended. Entries from before 2.1.0 say win and loss.
fn outcome(result: &str) -> Option<(&'static str, Color32)> {
    match result.to_ascii_lowercase().as_str() {
        "victory" | "win" => Some(("Win", colour::ALLY)),
        "defeat" | "loss" => Some(("Loss", colour::ENEMY)),
        "draw" => Some(("Draw", colour::TEXT)),
        _ => None,
    }
}

fn record(wins: Option<u32>, losses: Option<u32>, draws: Option<u32>) -> String {
    let [wins, losses, draws] = [wins, losses, draws].map(Option::unwrap_or_default);
    if wins + losses + draws == 0 {
        return dash();
    }
    let base = format!("{wins}W-{losses}L");
    if draws > 0 {
        format!("{base}-{draws}D")
    } else {
        base
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_record_with_no_results_is_a_dash() {
        assert_eq!(super::record(None, Some(0), None), "-");
        assert_eq!(super::record(Some(2), None, Some(1)), "2W-0L-1D");
    }

    #[test]
    fn a_last_meeting_reads_in_the_old_words_and_the_new() {
        let word = |result| super::outcome(result).map(|(word, _)| word);
        assert_eq!(word("Victory"), Some("Win"));
        assert_eq!(word("win"), Some("Win"));
        assert_eq!(word("LOSS"), Some("Loss"));
        assert_eq!(word("Defeat"), Some("Loss"));
        assert_eq!(word("Draw"), Some("Draw"));
        assert_eq!(word(""), None);
    }
}
