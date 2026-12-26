//! Whose details are up, which the pointer and the keyboard both choose.

use overseer_core::Player;

use super::{Overseer, Screen};
use crate::board::{self, Side};

pub(super) const DWELL: f64 = 0.25;

#[derive(Debug, Default)]
pub(super) struct Picks {
    pub(super) selected: Option<String>,
    pub(super) hovered: Option<String>,
    pub(super) hovered_at: f64,
    /// Set by a pick from the keyboard until the pointer moves.
    pub(super) keyboard_owns: bool,
    /// The enemies on the board, and since when.
    roster: Vec<String>,
    pub(super) roster_at: f64,
    /// Whose details the panel has faded to.
    pub(super) panel_showing: Option<String>,
}

impl Overseer {
    /// Starts over for the enemies on a new board.
    pub(super) fn met_roster(&mut self, ctx: &egui::Context, typing: bool) {
        let mut roster: Vec<String> = self
            .board
            .players
            .iter()
            .filter(|p| board::side_of(&self.board, p) == Side::Enemy)
            .filter_map(|p| p.puuid.clone())
            .collect();
        roster.sort_unstable();
        if roster == self.picks.roster {
            return;
        }
        if !roster.is_empty() {
            self.picks.roster_at = ctx.input(|i| i.time);
        }
        self.picks.roster = roster;
        self.histories.clear();
        if self.screen_showing != Screen::Lineups {
            self.drop_pictures(ctx);
        }
        // Hidden while nobody in the lobby had been met.
        let hidden = &self.settings.hidden_columns;
        if self.sort.column.as_deref() == Some("met") && !hidden.iter().any(|c| c == "met") {
            self.sorted = self.sort.clone();
        }
        // The only text box on the board is the panel's note.
        let noting = typing && self.screen == Screen::Board;
        if !noting && let Some(first) = self.opening_pick() {
            board::picked_for_you(ctx, &first);
            self.picks.selected = Some(first);
        }
    }

    /// Selects a player from the keyboard, over the row the pointer rests on.
    pub(super) fn pick(&mut self, id: String) {
        self.picks.selected = Some(id);
        self.picks.hovered = None;
        self.picks.keyboard_owns = true;
    }

    pub(super) fn keep_selection(&mut self) {
        let still_here = self.picks.selected.as_ref().is_some_and(|id| {
            self.board
                .players
                .iter()
                .any(|p| p.puuid.as_ref() == Some(id))
        });
        if still_here {
            return;
        }
        self.picks.selected = self
            .board
            .players
            .iter()
            .find(|p| p.is_self)
            .or_else(|| self.board.players.first())
            .and_then(|p| p.puuid.clone());
    }

    pub(super) fn current(&self) -> Option<&Player> {
        let id = self
            .picks
            .hovered
            .as_ref()
            .or(self.picks.selected.as_ref())?;
        self.board
            .players
            .iter()
            .find(|p| p.puuid.as_ref() == Some(id))
    }

    pub(super) fn next_flagged(&mut self, team: Option<&str>) {
        let flagged: Vec<String> = self
            .visible_order()
            .into_iter()
            .filter(|id| {
                self.board.players.iter().any(|p| {
                    p.puuid.as_deref() == Some(id.as_str())
                        && p.smurf
                        && team.is_none_or(|t| board::on(p, t))
                })
            })
            .collect();
        if let Some(next) = board::next_after(&flagged, self.picks.selected.as_deref()) {
            self.pick(next);
        }
    }

    pub(super) fn other_team(&mut self) {
        let team_of = |id: &str| {
            self.board
                .players
                .iter()
                .find(|p| p.puuid.as_deref() == Some(id))
                .and_then(|p| p.team.clone())
        };
        let mine = self.picks.selected.as_deref().and_then(team_of);
        if let Some(next) = self
            .visible_order()
            .into_iter()
            .find(|id| team_of(id) != mine)
        {
            self.pick(next);
        }
    }

    pub(super) fn career_subject(&self, now: f64) -> Option<&str> {
        if self.showing_kept() {
            return self.board.you.as_ref()?.player.puuid.as_deref();
        }
        match self.picks.hovered.as_deref() {
            Some(id) if now - self.picks.hovered_at >= DWELL => Some(id),
            Some(_) => None,
            None => self.picks.selected.as_deref(),
        }
    }

    pub(super) fn step(&mut self, down: bool) {
        let order = self.visible_order();
        if let Some(next) = board::step(&order, self.picks.selected.as_deref(), down) {
            self.pick(next);
        }
    }

    pub(super) fn visible_order(&self) -> Vec<String> {
        board::order(&self.board, &self.sorted, self.settings.enemies_first)
    }

    fn opening_pick(&self) -> Option<String> {
        let enemy = |id: &&String, flagged: bool| {
            self.board.players.iter().any(|p| {
                let side = board::side_of(&self.board, p);
                p.puuid.as_deref() == Some(id.as_str())
                    && if flagged {
                        p.smurf && board::rival(&self.board, side)
                    } else {
                        side == Side::Enemy
                    }
            })
        };
        let order = self.visible_order();
        order
            .iter()
            .find(|id| enemy(id, true))
            .or_else(|| order.iter().find(|id| enemy(id, false)))
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use crate::app::in_match;

    #[test]
    fn the_keyboard_and_worth_a_look_pick_over_the_pointer() {
        let mut app = in_match();
        for player in &mut app.board.players {
            player.team = player.puuid.clone();
        }
        app.board.self_team = Some("a team of my own".to_owned());
        let flagged = app
            .board
            .players
            .iter()
            .find(|p| p.smurf && !p.is_self)
            .and_then(|p| p.puuid.clone());
        assert!(flagged.is_some());
        app.picks.hovered = app.board.players.first().and_then(|p| p.puuid.clone());
        app.next_flagged(Some(crate::board::EVERYONE));
        assert!(app.picks.selected.is_some(), "in Deathmatch too");
        assert!(app.picks.hovered.is_none());

        app.picks.hovered = app.board.players.first().and_then(|p| p.puuid.clone());
        app.step(true);
        assert_eq!(
            app.current().and_then(|p| p.puuid.clone()),
            app.picks.selected,
            "the panel follows the arrows"
        );
    }

    #[test]
    fn the_columns_come_back_sorted_by_met_with_a_lobby_that_has_some() {
        let mut app = in_match();
        app.sort.column = Some("met".to_owned());
        app.sorted = crate::sort::Sort::default();
        app.met_roster(&egui::Context::default(), false);
        assert_eq!(app.sorted.column.as_deref(), Some("met"));
        assert!(app.picks.selected.is_some());

        app.picks.roster.clear();
        app.picks.selected = None;
        app.screen = crate::app::Screen::Lineups;
        app.met_roster(&egui::Context::default(), true);
        assert!(app.picks.selected.is_some(), "the typing is somewhere else");
    }
}
