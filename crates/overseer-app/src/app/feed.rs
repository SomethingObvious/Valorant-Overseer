//! The boards as they come in, and how long an old one stays up.

use overseer_core::{Board, Event, Status};

use super::Overseer;

const KEEP: f64 = 3600.0;

#[derive(Debug, Default)]
pub(super) struct Feed {
    pub(super) boards: u64,
    /// How many boards couldn't be read, and why the last one couldn't.
    pub(super) unreadable: (u64, Option<String>),
    /// Each player's tags as the backend sent them, before the settings.
    given: Vec<Vec<overseer_core::AutoTag>>,
    /// When a board with players on it was last read live, in seconds
    /// since 1970, for how old a board held through a gap is.
    read_at: f64,
}

impl Overseer {
    pub(super) fn pump(&mut self, ctx: &egui::Context) {
        self.overlay_key(ctx);
        self.reach(ctx);
        for event in self.bridge.drain() {
            match event {
                Event::Status(status) => self.heard(ctx, status),
                Event::Answer { id, result } => self.answer(ctx, id, result),
                Event::Unreadable(why) => {
                    self.feed.unreadable.0 = self.feed.unreadable.0.saturating_add(1);
                    self.feed.unreadable.1 = Some(why);
                }
                Event::Board(board) => {
                    let was = self.board.state.clone();
                    let was_on = self.board.map.clone();
                    let was_up = in_lobby(&self.board);
                    self.take(*board);
                    if !was_up && in_lobby(&self.board) {
                        self.history.lobby_up(was.as_deref() == Some("INGAME"));
                    }
                    if let Some(map) = self.board.map.as_deref()
                        && was_on.as_deref() != Some(map)
                    {
                        self.lineups.follow(map);
                    }
                    self.shown.follow(
                        self.board.state.as_deref(),
                        self.board.match_id.as_deref(),
                        self.board.held_since.is_none(),
                    );
                    let began = match_began(was.as_deref(), self.board.state.as_deref());
                    if self.settings.minimize_in_matches
                        && began
                        && !ctx.input(|i| i.viewport().focused.unwrap_or(false))
                    {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                    let names: String = self
                        .board
                        .players
                        .iter()
                        .filter_map(|p| p.name.as_deref())
                        .collect();
                    overseer_ui::fonts::cover(ctx, &names);
                    self.feed.boards = self.feed.boards.saturating_add(1);
                    let typing = ctx.text_edit_focused();
                    let was_selected = self.picks.selected.clone();
                    self.keep_selection();
                    if typing && self.picks.selected != was_selected {
                        // The note's box went with its player, and the rest
                        // of the words aren't shortcuts.
                        self.keys.quiet_until = ctx.input(|i| i.time) + 2.0;
                    }
                    self.met_roster(ctx, typing);
                }
                Event::Stopped(why) => {
                    self.link.stopped = Some(why.clone());
                    self.heard(ctx, Status::Lost(why.clone()));
                    self.link.status = Status::Lost(why);
                }
            }
        }
        self.mark_lost(ctx);
        self.expire(ctx);
    }

    pub(super) fn take(&mut self, board: Board) {
        let now = now_secs();
        let board = if board.held_since.is_some_and(|at| now - at >= KEEP) {
            gone(board.you)
        } else {
            board
        };
        if self.holds_through(&board, now) {
            self.board.held_since = Some(self.board.held_since.unwrap_or(self.feed.read_at));
            self.board.reading = None;
            if board.you.is_some() {
                self.board.you = board.you;
            }
            return;
        }
        if !board.players.is_empty() && board.held_since.is_none() {
            self.feed.read_at = now;
        }
        self.feed.given = board.players.iter().map(|p| p.auto_tags.clone()).collect();
        self.board = board;
        self.retag();
    }

    /// Whether `incoming` is a gap in the match on screen and not its end.
    /// That is a backend that was started again and is still looking the
    /// match up, or one that couldn't read the game this time. Neither says
    /// anything about the match, so the board stays up for [`KEEP`] seconds
    /// from its last good read. VALORANT or the Riot Client closing, or
    /// another match, is real news and clears it.
    fn holds_through(&self, incoming: &Board, now: f64) -> bool {
        let on = &self.board;
        let gap = incoming.waiting.as_deref() == Some("match")
            || (incoming.state.as_deref() == Some("OFFLINE") && incoming.waiting.is_none());
        incoming.players.is_empty()
            && gap
            && !on.players.is_empty()
            && (incoming.self_puuid.is_none()
                || on.self_puuid.is_none()
                || incoming.self_puuid == on.self_puuid)
            && matches!(on.state.as_deref(), Some("PREGAME" | "INGAME"))
            && incoming
                .match_id
                .as_ref()
                .is_none_or(|id| on.match_id.as_ref() == Some(id))
            && now - on.held_since.unwrap_or(self.feed.read_at) < KEEP
    }

    fn expire(&mut self, ctx: &egui::Context) {
        if self.board.players.is_empty() {
            return;
        }
        let since_lost = self
            .link
            .lost_at
            .map(|(since, _)| ctx.input(|i| i.time) - since);
        let since_read = self.board.held_since.map(|at| now_secs() - at);
        let Some(up) = since_lost.into_iter().chain(since_read).reduce(f64::max) else {
            return;
        };
        if up < KEEP {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(KEEP - up));
            return;
        }
        self.feed.given.clear();
        self.board = gone(self.board.you.take());
    }

    pub(super) fn seed(&mut self, board: Board) {
        self.feed.given = board.players.iter().map(|p| p.auto_tags.clone()).collect();
        self.picks.selected.clone_from(&board.self_puuid);
        self.picks.panel_showing.clone_from(&board.self_puuid);
        self.board = board;
        self.retag();
    }

    pub(super) fn clear_seeded(&mut self) {
        if self.feed.boards == 0 && !self.board.players.is_empty() {
            self.board.players.clear();
            self.feed.given.clear();
            self.picks.selected = None;
            self.picks.panel_showing = None;
        }
    }

    pub(super) fn retag(&mut self) {
        for (player, given) in self.board.players.iter_mut().zip(&self.feed.given) {
            player.auto_tags = self.settings.tags.applied(given);
        }
    }
}

fn gone(you: Option<overseer_core::Saved>) -> Board {
    Board {
        state: Some("OFFLINE".to_owned()),
        you,
        ..Board::default()
    }
}

pub(super) fn now_secs() -> f64 {
    crate::update::since_epoch().as_secs_f64()
}

/// Whose board this is, by account.
pub(super) fn me(board: &Board) -> Option<&str> {
    board.self_puuid.as_deref().or_else(|| {
        board
            .players
            .iter()
            .find(|p| p.is_self)
            .or_else(|| board.you.as_ref().map(|you| &you.player))?
            .puuid
            .as_deref()
    })
}

/// Your row on the board, or the last one kept.
pub(super) fn yours(board: &Board) -> Option<&overseer_core::Player> {
    let row = board.players.iter().find(|p| p.is_self);
    row.or_else(|| board.you.as_ref().map(|you| &you.player))
}

pub(super) fn playing(state: Option<&str>) -> bool {
    matches!(state, Some("PREGAME" | "INGAME"))
}

/// Whether the board has you in the menus, with or without a party.
pub(super) fn in_lobby(board: &Board) -> bool {
    !board.players.is_empty() && !playing(board.state.as_deref())
}

fn match_began(was: Option<&str>, now: Option<&str>) -> bool {
    was == Some("PREGAME") && now == Some("INGAME")
}

#[cfg(test)]
mod tests {
    use crate::app::in_match;
    use overseer_core::Status;

    #[test]
    fn a_match_stays_up_through_a_gap() {
        use overseer_core::Board;
        let looking = Board {
            state: Some("MENUS".to_owned()),
            waiting: Some("match".to_owned()),
            ..Board::default()
        };
        let unread = Board {
            state: Some("OFFLINE".to_owned()),
            ..Board::default()
        };
        for gap in [looking.clone(), unread] {
            let mut app = in_match();
            app.take(gap);
            assert_eq!(app.board.players.len(), 10, "the match stays up");
            assert_eq!(app.board.state.as_deref(), Some("INGAME"));
            assert!(app.board.held_since.is_some(), "and the light can say so");
        }

        let closed = Board {
            state: Some("OFFLINE".to_owned()),
            waiting: Some("riot".to_owned()),
            ..Board::default()
        };
        let next = Board {
            match_id: Some("m2".to_owned()),
            ..looking.clone()
        };
        let account = |id: &str| Some(id.to_owned());
        let theirs = Board {
            state: Some("OFFLINE".to_owned()),
            self_puuid: account("b"),
            ..Board::default()
        };
        for news in [closed, next, theirs] {
            let mut app = in_match();
            app.board.self_puuid = account("a");
            app.take(news);
            assert!(app.board.players.is_empty(), "real news clears it");
        }

        let mut app = in_match();
        app.feed.read_at -= super::KEEP;
        app.take(looking);
        assert!(app.board.players.is_empty(), "not past an hour");
    }

    #[test]
    fn a_board_comes_off_after_an_hour() {
        let ctx = egui::Context::default();
        let you = overseer_core::Saved::default();

        let mut app = in_match();
        app.board.you = Some(you);
        app.link.status = Status::Lost("gone".to_owned());
        app.link.lost_at = Some((1.0 - super::KEEP, true));
        app.expire(&ctx);
        assert_eq!(app.board.players.len(), 10, "not an hour yet");
        app.link.lost_at = Some((-super::KEEP, true));
        app.expire(&ctx);
        assert!(app.board.players.is_empty());
        assert!(app.board.you.is_some(), "your row stays");

        let mut app = in_match();
        app.board.held_since = Some(super::now_secs() - super::KEEP);
        app.expire(&ctx);
        assert!(app.board.players.is_empty(), "held by the backend an hour");

        let mut stale = crate::shot::sample();
        stale.held_since = Some(super::now_secs() - super::KEEP);
        app.take(stale);
        assert!(app.board.players.is_empty());
    }

    #[test]
    fn the_games_go_with_the_account_that_is_signed_in() {
        let mut board = in_match().board.clone();
        board.players.clear();
        let row = |id: &str| overseer_core::Player {
            puuid: Some(id.to_owned()),
            ..overseer_core::Player::default()
        };
        board.you = Some(overseer_core::board::Saved {
            player: row("before"),
            at: None,
        });
        assert_eq!(super::me(&board), Some("before"));
        board.self_puuid = Some("now".to_owned());
        assert_eq!(super::me(&board), Some("now"));
    }
}
