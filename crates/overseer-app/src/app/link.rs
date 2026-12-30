//! The connection to the backend, and starting one that has gone again.

use std::path::Path;

use overseer_core::{Bridge, Status};
use overseer_ui::colour;

use super::feed::{me, now_secs};
use super::{Overseer, Screen, board_waker, waiting};
use crate::header;

const BACK_UP: f64 = 8.0;
/// How long a backend may take to start before pressing Reconnect Now
/// replaces it.
const YOUNG: f64 = 60.0;

/// What `run.py` exits with when it can't start, after saying why in a box
/// of its own.
const CANT_START: i32 = 78;

const RESTARTS: usize = 3;
const RESTART_SPAN: f64 = 600.0;

pub(super) struct Link {
    pub(super) status: Status,
    /// Why the bridge gave up, if it has. Unlike a disconnect, a bad token
    /// never fixes itself, so the window says so.
    pub(super) stopped: Option<String>,
    /// Why a backend couldn't be started.
    pub(super) broken: Option<String>,
    /// The backend this window started last, and when on egui's clock.
    pub(super) backend: Option<(std::process::Child, f64)>,
    pub(super) ever_live: bool,
    /// Since when it has been lost, and whether a backend was started again
    /// for it.
    pub(super) lost_at: Option<(f64, bool)>,
    restarts: Vec<f64>,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            status: Status::Connecting(String::new()),
            stopped: None,
            broken: None,
            backend: None,
            ever_live: false,
            lost_at: None,
            restarts: Vec::new(),
        }
    }
}

impl Link {
    pub(super) fn live(&self) -> bool {
        self.status == Status::Live
    }
}

impl Overseer {
    pub(super) fn heard(&mut self, ctx: &egui::Context, status: Status) {
        // An answer still on its way is lost with the connection.
        self.career.reconnected();
        self.history.reconnected();
        self.store.reconnected();
        if status == Status::Live {
            self.art_lost(ctx.input(|i| i.time));
            self.lineups.reconnected(&self.bridge);
            self.offline.lost();
            self.update.reconnected();
            self.tell_games_read();
            if self.screen == Screen::History {
                self.history.ask(&self.bridge, true, me(&self.board));
            }
            self.met_unknown(ctx);
            self.link.ever_live = true;
            (self.link.stopped, self.link.broken) = (None, None);
        }
        // Before the first connection, a refused socket means the
        // backend is still starting, often behind the bridge.json
        // the last one left. It does not mean a connection was
        // lost.
        self.link.status = match status {
            Status::Lost(_) if !self.link.ever_live && self.link.lost_at.is_none() => {
                Status::Connecting(String::new())
            }
            // A retry isn't news, and saying so would take
            // Reconnect Now away for as long as it runs.
            Status::Connecting(_) if matches!(self.link.status, Status::Lost(_)) => {
                self.link.status.clone()
            }
            other => other,
        };
    }

    /// Notes when the connection went. It is held through the retries in
    /// between too, so the board stays marked stale and its clock counts from
    /// the first loss until it's back.
    pub(super) fn mark_lost(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if !self.link.live() {
            self.met_unknown(ctx);
            self.offline.lost();
        }
        let ended = self
            .link
            .backend
            .as_mut()
            .and_then(|(child, _)| child.try_wait().ok().flatten());
        if ended.is_some_and(|how| how.code() == Some(CANT_START)) {
            self.link.backend = None;
            if !self.link.live() {
                self.link.broken = Some("Its backend couldn't start, and a box said why. .overseer\\launcher.log says the same. Once that's put right, press Reconnect Now.".to_owned());
            }
        }
        let ended = ended.is_some();
        if ended && !self.link.ever_live && matches!(self.link.status, Status::Connecting(_)) {
            self.link.status = Status::Lost("The backend stopped before it was ready.".to_owned());
        }
        self.link.lost_at = match self.link.status {
            Status::Live => None,
            Status::Lost(_) => Some(self.link.lost_at.unwrap_or((now, false))),
            Status::Connecting(_) => self.link.lost_at,
        };
        if self.link.lost_at.is_some() {
            self.board.reading = None;
        }
        if self.link.broken.is_some()
            || self.link.stopped.is_some()
            || matches!(self.link.status, Status::Lost(_))
        {
            self.clear_seeded();
        }
        self.overlay_unseen(ctx, now);
        if self.link.live() || self.link.stopped.is_some() || self.link.broken.is_some() {
            return;
        }
        let Some((since, _)) = self.link.lost_at.filter(|(_, again)| ended || !again) else {
            // Nothing says when a backend that never connected ends.
            if self.link.backend.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(BACK_UP));
            }
            return;
        };
        let began = self.link.backend.as_ref().map_or(since, |(_, at)| *at);
        let gone = now - since.max(began);
        if gone < BACK_UP {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(BACK_UP - gone));
            return;
        }
        if installing(&self.root) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(BACK_UP));
            return;
        }
        self.link.lost_at = Some((since, true));
        self.link.restarts.retain(|at| now - at < RESTART_SPAN);
        if self.link.restarts.len() >= RESTARTS {
            self.link.stopped = Some(format!(
                "Overseer's backend stopped {RESTARTS} times in {} minutes, so it isn't being started again. Reconnect Now tries once more, and .overseer\\launcher.log says what went wrong.",
                RESTART_SPAN / 60.0
            ));
            return;
        }
        self.link.restarts.push(now);
        self.serve(now);
    }

    fn serve(&mut self, now: f64) {
        match crate::serve(&self.root) {
            Ok(child) => {
                self.link.broken = None;
                self.link.backend = child.map(|child| (child, now));
            }
            Err(why) => self.link.broken = Some(why),
        }
    }

    pub(super) fn look_again(&mut self, ctx: &egui::Context) {
        if self.link.live() {
            let _asked = self.bridge.ask("refresh", serde_json::Value::Null);
        } else {
            // With a match on screen there is no Reconnect Now to press.
            self.reconnect(ctx);
        }
    }

    /// Starts a fresh connection straight away, rather than after the old
    /// one's wait. Dropping the old one stops its thread.
    pub(super) fn reconnect(&mut self, ctx: &egui::Context) {
        self.bridge = Bridge::start(&self.root, board_waker(ctx));
        self.link.stopped = None;
        let now = ctx.input(|i| i.time);
        // Checked again, since the install may have been repaired meanwhile.
        if self.link.broken.take().is_some() {
            self.serve(now);
        }
        self.link.status = Status::Connecting(String::new());
        self.link.restarts.clear();
        // One that is still starting is left to, or a press every few seconds
        // would keep any from getting there.
        let starting =
            self.link.backend.as_mut().is_some_and(|(child, at)| {
                now - *at < YOUNG && matches!(child.try_wait(), Ok(None))
            });
        self.link.lost_at = self.link.lost_at.map(|(since, _)| (since, starting));
    }

    pub(super) fn reason(&self) -> Option<(&'static str, &str)> {
        if let Some(why) = &self.link.broken {
            return Some(("Overseer Can't Start", why));
        }
        // The bridge's own thread never started, which a fresh try often
        // gets past. Anything else it stopped on is a build it won't talk to.
        if self
            .link
            .stopped
            .as_deref()
            .is_some_and(|why| why.starts_with("no bridge thread"))
        {
            return Some((
                "Overseer Couldn't Connect",
                "Windows didn't let Overseer start its connection. Press Reconnect Now, and if that doesn't help, restart your PC.",
            ));
        }
        if let Some(why) = &self.link.stopped
            && self.link.restarts.len() >= RESTARTS
        {
            return Some(("Overseer Stopped", why));
        }
        self.link.stopped
            .as_deref()
            .or_else(|| {
                (self.feed.boards == 0)
                    .then_some(self.feed.unreadable.1.as_deref())
                    .flatten()
            })
            .map(|_| {
                (
                    "Overseer Needs a Repair",
                    "Its window and the part that talks to Riot don't match, which happens after an update stops partway. Download Valorant-Overseer-Setup.exe from Overseer's page on GitHub and run it again. Your settings and lineups are kept.",
                )
            })
    }

    /// The connection light. The masthead says it in a word, or nothing while
    /// all is well, and the exact reason is on its hover. It is the only sign
    /// that a board isn't live, so the board itself reads as it was. `now` is
    /// egui's clock.
    pub(super) fn connection(&self, now: f64) -> header::Light {
        if let Some(why) = &self.link.broken {
            return header::Light {
                radius: 3.0,
                tint: colour::ENEMY,
                word: "Stopped",
                why: format!("{why} Click to try again."),
            };
        }
        let (radius, tint, word, why) = match (&self.link.stopped, &self.link.status) {
            (Some(why), _) => (3.0, colour::ENEMY, "Stopped", why.clone()),
            (None, Status::Lost(why)) => {
                let gone = self.link.lost_at.map_or_else(
                    || "just now".to_owned(),
                    |(since, _)| format!("{} ago", waiting::since_text(now - since, true)),
                );
                let kept = if self.board.players.is_empty() {
                    String::new()
                } else {
                    " The board is from then, and it stays up for an hour or until Overseer is back.".to_owned()
                };
                (
                    3.0,
                    colour::ENEMY,
                    "Reconnecting",
                    format!("Lost the connection {gone}, and Overseer is reconnecting by itself.{kept} {why}"),
                )
            }
            (None, Status::Live) if !self.board.players.is_empty() && self.board.held_since.is_some() => (
                3.0,
                colour::WARN,
                "Not Live",
                format!(
                    "Can't reach VALORANT right now, so this board is from {}. It stays up until the match is seen to end, for an hour at most.",
                    crate::history::kept_ago((now_secs() * 1000.0) as i64, self.board.held_since)
                ),
            ),
            (None, Status::Live)
                if self.board.state.as_deref() == Some("OFFLINE")
                    || self.board.waiting.as_deref() == Some("game") =>
            (
                3.0,
                colour::TEXT_FAINT,
                "",
                match self.board.waiting.as_deref() {
                    Some("game") => "Waiting for VALORANT to reach its menus. History and Lineups still work from what's saved. Click to look again now.",
                    Some(_) => "VALORANT isn't running. History and Lineups still work from what's saved. Click to look for it again now.",
                    None => "Couldn't read VALORANT, and Overseer keeps trying by itself. History and Lineups still work from what's saved. Click to try again now.",
                }
                .to_owned(),
            ),
            (None, Status::Live) => (
                3.0,
                colour::ALLY,
                "",
                "Connected to VALORANT. The board follows the game as it changes. Click to read it again now.".to_owned(),
            ),
            (None, Status::Connecting(detail)) => (2.0, colour::WARN, "Connecting", detail.clone()),
        };
        header::Light {
            radius,
            tint,
            word,
            why,
        }
    }
}

fn installing(root: &Path) -> bool {
    std::fs::File::open(root.join(".overseer").join("install.lock"))
        .is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use super::BACK_UP;
    use crate::app::in_match;
    use overseer_core::Status;

    #[test]
    fn a_backend_that_went_is_started_again_once() {
        let settings = crate::settings::Settings::default();
        let mut app = crate::app::testing(&overseer_core::Board::default(), 0, &settings);
        let ctx = egui::Context::default();
        let lost = || Status::Lost("gone".to_owned());

        let long_ago = -BACK_UP - 1.0;
        app.link.status = lost();
        app.mark_lost(&ctx);
        assert_eq!(
            app.link.lost_at,
            Some((0.0, false)),
            "a dropped socket gets time"
        );
        app.link.lost_at = Some((long_ago, false));
        app.mark_lost(&ctx);
        assert_eq!(app.link.lost_at, Some((long_ago, true)));
        assert!(app.link.broken.is_none());

        app.link.status = Status::Live;
        app.mark_lost(&ctx);
        assert!(app.link.lost_at.is_none(), "the next time gets its own");

        app.root =
            std::env::temp_dir().join(format!("overseer-revive-test-{}", std::process::id()));
        let held = app.root.join(".overseer");
        std::fs::create_dir_all(&held).unwrap();
        let lock = std::os::windows::fs::OpenOptionsExt::share_mode(
            std::fs::OpenOptions::new().write(true).create(true),
            0,
        )
        .open(held.join("install.lock"))
        .unwrap();
        app.link.status = lost();
        app.link.lost_at = Some((long_ago, false));
        app.mark_lost(&ctx);
        assert_eq!(
            app.link.lost_at,
            Some((long_ago, false)),
            "an install is running"
        );
        drop(lock);
        app.mark_lost(&ctx);
        assert_eq!(app.link.lost_at, Some((long_ago, true)));
        assert!(
            app.link
                .broken
                .as_deref()
                .is_some_and(|why| why.contains("Run the setup again")),
            "an install with no backend says so"
        );
        drop(std::fs::remove_dir_all(&app.root));
        app.link.broken = None;

        app.link.status = lost();
        app.link.lost_at = Some((long_ago, false));
        app.link.stopped = Some("a build it won't talk to".to_owned());
        app.mark_lost(&ctx);
        assert_eq!(
            app.link.lost_at,
            Some((long_ago, false)),
            "starting it again fixes nothing"
        );
    }

    #[test]
    fn a_backend_that_keeps_dying_is_left_alone() {
        let settings = crate::settings::Settings::default();
        let mut app = crate::app::testing(&overseer_core::Board::default(), 0, &settings);
        let ctx = egui::Context::default();
        for n in 0..=super::RESTARTS {
            app.link.status = Status::Lost("gone".to_owned());
            app.link.lost_at = Some((-BACK_UP - 1.0, false));
            app.mark_lost(&ctx);
            assert_eq!(
                app.link.stopped.is_some(),
                n == super::RESTARTS,
                "after {n}"
            );
        }
        assert_eq!(app.link.restarts.len(), super::RESTARTS);
        assert!(app.connection(0.0).why.contains("launcher.log"));

        // Run after install.bat repaired a missing Python, it checks again.
        app.link.broken = Some("Its Python is gone".to_owned());
        app.reconnect(&ctx);
        assert!(
            app.link.stopped.is_none() && app.link.broken.is_none() && app.link.restarts.is_empty()
        );
        app.link.status = Status::Lost("gone".to_owned());
        app.mark_lost(&ctx);
        assert_eq!(app.link.restarts.len(), 1, "started again straight away");
    }

    #[test]
    fn the_light_says_a_board_is_not_live() {
        let mut app = in_match();
        assert_eq!(app.connection(0.0).word, "");
        app.board.waiting = Some("game".to_owned());
        assert_eq!(app.connection(0.0).tint, overseer_ui::colour::TEXT_FAINT);
        app.board.waiting = None;
        app.board.held_since = Some(crate::app::feed::now_secs() - 120.0);
        let held = app.connection(0.0);
        assert_eq!(held.word, "Not Live");
        assert!(held.why.contains("2 minutes ago"), "{}", held.why);
        app.link.status = Status::Lost("refused".to_owned());
        app.link.lost_at = Some((0.0, true));
        let lost = app.connection(90.0);
        assert_eq!(lost.word, "Reconnecting");
        assert!(lost.why.contains("1 min ago"), "{}", lost.why);
        assert!(lost.why.contains("stays up for an hour"), "{}", lost.why);
    }

    fn idle() -> std::process::Child {
        std::process::Command::new("cmd")
            .args(["/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_backend_that_ended_is_noticed_and_a_young_one_is_left_alone() {
        let settings = crate::settings::Settings::default();
        let ctx = egui::Context::default();
        let mut app = crate::app::testing(&overseer_core::Board::default(), 0, &settings);
        app.link.ever_live = false;
        app.link.status = Status::Connecting(String::new());
        app.link.backend = Some((idle(), 0.0));
        app.mark_lost(&ctx);
        assert!(app.link.lost_at.is_none(), "still starting");

        let mut failed = std::process::Command::new("cmd")
            .args(["/c", "exit 78"])
            .spawn()
            .unwrap();
        failed.wait().unwrap();
        app.link.backend = Some((failed, -super::YOUNG));
        app.mark_lost(&ctx);
        app.mark_lost(&ctx);
        assert!(app.link.broken.take().is_some(), "it said why itself");
        assert!(app.link.restarts.is_empty(), "and isn't started again");
        app.link.lost_at = None;
        app.link.backend = Some((idle(), 0.0));

        // Its replacement is starting, and Reconnect Now doesn't end it.
        app.link.status = Status::Lost("gone".to_owned());
        app.link.lost_at = Some((-super::YOUNG, true));
        app.reconnect(&ctx);
        app.mark_lost(&ctx);
        assert_eq!(app.link.lost_at, Some((-super::YOUNG, true)));
        assert!(app.link.restarts.is_empty());

        app.link.lost_at = None;
        let (child, _) = app.link.backend.as_mut().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        app.mark_lost(&ctx);
        assert!(matches!(app.link.status, Status::Lost(_)));
        assert_eq!(
            app.link.lost_at,
            Some((0.0, false)),
            "and it gets a wait first"
        );

        // A replacement that ended is replaced too.
        app.link.lost_at = Some((-100.0, true));
        app.link.backend.as_mut().unwrap().1 = -BACK_UP;
        app.mark_lost(&ctx);
        assert_eq!(app.link.restarts.len(), 1);
    }

    #[test]
    fn a_backend_that_cant_start_says_why() {
        let mut app = in_match();
        app.link.stopped = Some("the pipe closed".to_owned());
        app.link.broken = Some("Its backend couldn't start.".to_owned());
        let light = app.connection(0.0);
        assert_eq!(light.word, "Stopped");
        assert!(light.why.starts_with("Its backend couldn't start."));
    }
}
