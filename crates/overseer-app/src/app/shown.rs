//! When the overlay is up.

use super::{Overseer, Screen};

const PEEK: f64 = 15.0;

/// How long the overlay stays up by itself over a board that isn't live.
const UNSEEN: f64 = 60.0;

#[derive(Debug, Default)]
pub(super) struct Shown {
    pub(super) peek_until: Option<f64>,
    /// How tall it was when it was last drawn.
    pub(super) drew: Option<f32>,
    by_itself: bool,
    armed_for: Option<String>,
    /// Since when its board hasn't been live, on egui's clock.
    unseen_from: Option<f64>,
}

impl Shown {
    fn up(&self, auto: bool, players: bool, now: f64) -> bool {
        let peeking = self.peek_until.is_some_and(|until| now < until);
        peeking || (auto && players && self.by_itself)
    }

    /// Follows a board, `live` unless it is an old one that is being held.
    pub(super) fn follow(&mut self, state: Option<&str>, game: Option<&str>, live: bool) {
        let game = game.unwrap_or_default();
        if state != Some("PREGAME") {
            self.by_itself = false;
        } else if live && self.armed_for.as_deref() != Some(game) {
            self.armed_for = Some(game.to_owned());
            self.by_itself = true;
        }
    }
}

impl Overseer {
    pub(crate) fn flip_overlay(&mut self, now: f64) {
        if self.overlay_up(now) {
            self.hide_overlay();
        } else {
            self.peek_overlay(now);
        }
    }

    pub(super) fn peek_overlay(&mut self, now: f64) {
        self.shown.peek_until = Some(now + PEEK);
        overseer_native::unminimize(crate::overlay::TITLE);
        // The overlay draws the window's board, and a settings screen behind
        // it would be a trap.
        self.screen = Screen::Board;
    }

    pub(super) const fn hide_overlay(&mut self) {
        self.shown.peek_until = None;
        self.shown.by_itself = false;
    }

    pub(super) fn overlay_up(&self, now: f64) -> bool {
        self.shown.up(
            self.settings.overlay.auto,
            !self.board.players.is_empty(),
            now,
        )
    }

    /// Takes down an overlay that came up by itself once its board has not
    /// been live for [`UNSEEN`] seconds, since agent select may be long over.
    pub(super) fn overlay_unseen(&mut self, ctx: &egui::Context, now: f64) {
        if !self.shown.by_itself {
            return;
        }
        if self.link.lost_at.is_none() && self.board.held_since.is_none() {
            self.shown.unseen_from = None;
            return;
        }
        let since = self.link.lost_at.map_or(now, |(since, _)| since);
        let from = self.shown.unseen_from.map_or(since, |from| from.min(since));
        self.shown.unseen_from = Some(from);
        let unseen = now - from;
        if unseen >= UNSEEN {
            // Armed again, so it comes back with the next live board.
            (self.shown.by_itself, self.shown.armed_for) = (false, None);
        } else {
            let left = (UNSEEN - unseen).min(UNSEEN);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Shown;
    use crate::app::in_match;
    use overseer_core::Status;

    /// Up by itself through agent select, once a match and gone when it
    /// loads, never with nobody to show, and for 15 seconds after the
    /// hotkey either way.
    #[test]
    fn the_overlay_comes_up_in_agent_select_and_for_the_hotkey() {
        let mut shown = Shown::default();
        assert!(!shown.up(true, true, 0.0), "nothing set it off");
        shown.follow(Some("PREGAME"), Some("first"), true);
        assert!(shown.up(true, true, 100.0), "agent select");
        assert!(!shown.up(false, true, 100.0), "the setting is off");
        assert!(!shown.up(true, false, 100.0), "nobody to show yet");
        shown.follow(Some("INGAME"), Some("first"), true);
        assert!(!shown.up(true, true, 100.0), "the match loaded");
        shown.follow(Some("PREGAME"), Some("second"), true);
        shown.by_itself = false;
        shown.follow(Some("PREGAME"), Some("second"), true);
        assert!(
            !shown.up(true, true, 100.0),
            "hidden by hand, it stays hidden"
        );
        shown.follow(Some("MENUS"), None, true);
        assert!(!shown.up(true, true, 100.0), "a dodge");
        shown.follow(Some("PREGAME"), Some("third"), true);
        assert!(shown.up(true, true, 100.0), "the next agent select");
        shown.follow(Some("INGAME"), Some("third"), true);
        shown.peek_until = Some(146.0);
        assert!(shown.up(false, false, 140.0), "the hotkey shows it anyway");
        assert!(!shown.up(true, true, 147.0), "and only for a while");
    }

    #[test]
    fn an_overlay_nobody_took_down_goes_after_a_minute() {
        let ctx = egui::Context::default();
        let mut app = in_match();
        app.shown.by_itself = true;
        app.link.status = Status::Lost("gone".to_owned());
        app.link.lost_at = Some((1.0 - super::UNSEEN, true));
        app.mark_lost(&ctx);
        assert!(app.shown.by_itself);
        app.link.lost_at = Some((-super::UNSEEN, true));
        app.mark_lost(&ctx);
        assert!(!app.shown.by_itself);
    }

    #[test]
    fn the_overlay_comes_back_after_a_gap_in_agent_select() {
        let ctx = egui::Context::default();
        let mut app = in_match();
        app.shown.follow(Some("PREGAME"), Some("m1"), true);
        app.board.held_since = Some(crate::app::feed::now_secs() - 120.0);
        app.mark_lost(&ctx);
        assert!(app.shown.by_itself, "an old board says nothing of the gap");
        app.shown.unseen_from = Some(-super::UNSEEN);
        app.mark_lost(&ctx);
        assert!(!app.shown.by_itself);
        app.shown.follow(Some("PREGAME"), Some("m1"), false);
        assert!(!app.shown.by_itself, "still held");
        app.shown.follow(Some("PREGAME"), Some("m1"), true);
        assert!(app.shown.by_itself);
    }
}
