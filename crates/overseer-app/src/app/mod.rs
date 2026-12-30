//! The window, and what it does between frames.
//!
//! Under `COMPACT` the board is alone and sheds columns, above it the detail
//! panel takes the right, and above `WIDE` the panel widens. Nothing here
//! polls. egui repaints only when the bridge, the hotkey, the tray or a
//! running animation asks, so a window nobody touches draws nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::{App, CreationContext, Frame};
use egui::Ui;
use overseer_core::{Board, Bridge};
use overseer_ui::{self, motion};

use crate::career::Career;
use crate::header;
use crate::history::History;
use crate::hotkey::{self, Listener};
use crate::instance::Door;
use crate::lineups::Lineups;
use crate::notes::{self, About, Notes};
use crate::offline::Offline;
use crate::settings::{self, Quality, Settings};
use crate::sort::Sort;
use crate::tray::{self, Action, Tray};
use crate::update::VERSION;
use feed::{Feed, me, playing};
use files::{Files, cover_kept};
use keys::{Hint, Keys};
use link::Link;
use pace::{Budget, Opening};
use picks::Picks;
use place::{Place, Spot, WINDOW_KEY, edge, maximized, resize_cursor};
use pointer::{Wheel, let_go};
use shown::Shown;

mod feed;
mod files;
mod foot;
mod frame;
mod keys;
mod launch;
mod leaving;
mod link;
mod pace;
mod picks;
mod place;
mod pointer;
mod screens;
mod shown;
pub(crate) mod split;
mod waiting;

pub(crate) const COMPACT: f32 = 720.0;
pub(crate) const WIDE: f32 = 1100.0;
const RESTATE: f32 = 0.3;

pub(crate) struct Overseer {
    bridge: Bridge,
    root: PathBuf,
    settings: Settings,
    board: Board,
    feed: Feed,
    link: Link,
    picks: Picks,
    keys: Keys,
    files: Files,
    budget: Budget,
    opening: Opening,
    screen: Screen,
    screen_showing: Screen,
    empty: Empty,
    sort: Sort,
    /// The order the board was last drawn in.
    sorted: Sort,
    notes: Notes,
    hotkey: Option<Result<Listener, String>>,
    tray: Result<Tray, String>,
    career: Career,
    history: History,
    lineups: Lineups,
    store: crate::store::Store,
    offline: Offline,
    update: crate::update::Update,
    art_asks: Vec<(u64, overseer_ui::art::Asked)>,
    wheel: Wheel,
    shown: Shown,
    knocked: std::sync::Arc<std::sync::atomic::AtomicBool>,
    door: Option<Door>,
    panel_visible: bool,
    /// Histories already fetched in this lobby, because each fetch is a match
    /// history call to Riot. Cleared with the lobby, so it holds ten at most.
    histories: crate::career::Seen,
    /// What the footer says, since when and for how long.
    said: Option<(String, f64, f64)>,
    quieting: Option<crate::controls::Armed>,
    leaving: leaving::Leaving,
    /// Set once the graphics driver has gone away under the window.
    gone: std::sync::Arc<std::sync::atomic::AtomicBool>,
    clearing_met: Option<u64>,
    place: Place,
    machine: crate::machine::Machine,
}

const SAID: f64 = 2.5;

const NOT_CLEARED: &str =
    "Overseer isn't connected to its backend, so who you've met wasn't cleared";

const MET_UNKNOWN: &str = "Lost the connection, so who you've met may not be cleared";

/// Every character past ASCII in an answer's strings, so the faces for
/// players' names in other scripts load before History or a profile draws
/// them, as they already do for the live board.
fn foreign(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.chars().filter(|c| !c.is_ascii()).collect(),
        serde_json::Value::Array(items) => items.iter().map(foreign).collect(),
        serde_json::Value::Object(fields) => fields.values().map(foreign).collect(),
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Board,
    Settings,
    History,
    Lineups,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Empty {
    Plate,
    LastStats,
}

impl std::fmt::Debug for Overseer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Overseer")
            .field("status", &self.link.status)
            .field("players", &self.board.players.len())
            .field("boards", &self.feed.boards)
            .field("screen", &self.screen)
            .finish_non_exhaustive()
    }
}

impl Overseer {
    pub(crate) fn new(
        cc: &CreationContext<'_>,
        root: &Path,
        (signal, served): (Option<overseer_native::Signal>, crate::Served),
    ) -> Self {
        let (software, maximize) = Self::dress(cc, root);
        let bridge = Bridge::start(root, board_waker(&cc.egui_ctx));
        let knocked = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
        let door =
            signal.map(|s| Door::open(s, std::sync::Arc::clone(&knocked), waker(&cc.egui_ctx)));
        let (backend, broken) = match served {
            Ok(child) => (child.map(|child| (child, 0.0)), None),
            Err(why) => (None, Some(why)),
        };
        let settings = settings::load(root);
        let key = settings.overlay.key;
        cover_kept(&cc.egui_ctx, root);
        let kept_you = waiting::kept(root);
        let seeded = kept_you
            .as_ref()
            .filter(|_| broken.is_none() && waiting::riot_client_running())
            .cloned()
            .map(|you| waiting::startup_board(you, &settings.tags));
        let board = Board {
            you: kept_you,
            ..Board::default()
        };
        let budget = Budget::starting(software);
        let players = notes::load(root, About::Players);
        let hotkey = report("overlay key", hotkey::start(key, waker(&cc.egui_ctx)));
        // It owns a hidden window whose messages go to the thread that made
        // it, and this is the message loop's thread.
        let tray = report("tray", tray::start(root, waker(&cc.egui_ctx)));
        let history = History::new(notes::load(root, About::Games));
        let gone = Self::watch_driver(cc, root);
        let machine = crate::machine::Machine::detect();
        let mut this = Self::blank(bridge, (settings, board), tray, machine);
        if let Some(seeded) = seeded {
            this.seed(seeded);
        }
        this.link.stopped.clone_from(&broken);
        this.link.broken = broken;
        this.link.backend = backend;
        this.budget = budget;
        this.notes = players;
        this.hotkey = Some(hotkey);
        this.history = history;
        this.knocked = knocked;
        this.door = door;
        this.gone = gone;
        this.place.maximize = maximize;
        // Last, since dropping one with a root writes its files.
        this.root = root.to_path_buf();
        this
    }

    fn blank(
        bridge: Bridge,
        (settings, board): (Settings, Board),
        tray: Result<Tray, String>,
        machine: crate::machine::Machine,
    ) -> Self {
        Self {
            bridge,
            root: PathBuf::new(),
            settings,
            board,
            feed: Feed::default(),
            link: Link::default(),
            picks: Picks::default(),
            keys: Keys::default(),
            files: Files::default(),
            budget: Budget::default(),
            opening: Opening::default(),
            screen: Screen::Board,
            screen_showing: Screen::Board,
            empty: Empty::Plate,
            sort: Sort::default(),
            sorted: Sort::default(),
            notes: Notes::default(),
            hotkey: None,
            tray,
            career: Career::default(),
            history: History::default(),
            lineups: Lineups::default(),
            store: crate::store::Store::default(),
            offline: Offline::default(),
            update: crate::update::Update::default(),
            art_asks: Vec::new(),
            wheel: Wheel::default(),
            shown: Shown::default(),
            knocked: std::sync::Arc::default(),
            door: None,
            panel_visible: false,
            histories: HashMap::new(),
            said: None,
            quieting: None,
            leaving: leaving::Leaving::default(),
            gone: std::sync::Arc::default(),
            clearing_met: None,
            place: Place::default(),
            machine,
        }
    }

    fn answer(&mut self, ctx: &egui::Context, id: u64, result: Result<serde_json::Value, String>) {
        match &result {
            Ok(value) => overseer_ui::fonts::cover(ctx, &foreign(value)),
            Err(why) => overseer_ui::fonts::cover(ctx, why),
        }
        if self.history.waiting_on(id) {
            self.history.answered(result);
        } else if self.store.waiting_on(id) {
            self.store.answered(id, result, feed::now_secs());
        } else if self.lineups.waiting_on(id) {
            self.lineups.answered(id, result);
        } else if self.offline.waiting_on(id) {
            self.offline.answered(result);
        } else if let Some(at) = self.art_asks.iter().position(|(asked, _)| *asked == id) {
            let (_, art) = self.art_asks.swap_remove(at);
            let got = result.as_ref().is_ok_and(|value| {
                value
                    .get("ok")
                    .is_some_and(|ok| ok.as_bool() != Some(false))
            });
            if got {
                overseer_ui::art::arrived(ctx);
            } else {
                overseer_ui::art::failed(art, ctx.input(|i| i.time));
            }
        } else if self.update.waiting_on(id) {
            let now = crate::update::now();
            self.update
                .answered(&result, &mut self.settings.updates, now);
            self.save_settings(ctx);
        } else if self.clearing_met == Some(id) {
            self.clearing_met = None;
            match result {
                Ok(_) => self.say(ctx, "Cleared Who You've Met"),
                Err(why) => self.say(ctx, &format!("Couldn't clear who you've met. {why}")),
            }
        } else {
            self.career.answered(id, result, &mut self.histories);
        }
    }

    /// Art asks that went out before the backend restarted get no answer.
    fn art_lost(&mut self, now: f64) {
        for (_, art) in self.art_asks.drain(..) {
            overseer_ui::art::failed(art, now);
        }
    }

    /// Says that an answer to Clear Who You've Met won't come.
    fn met_unknown(&mut self, ctx: &egui::Context) {
        if self.clearing_met.take().is_some() {
            self.say(ctx, MET_UNKNOWN);
        }
    }

    /// Lets go of every picture read from disk but the cards on the board
    /// and the cached store items.
    fn drop_pictures(&self, ctx: &egui::Context) {
        let cards: Vec<&str> = self
            .board
            .players
            .iter()
            .chain(self.board.you.as_ref().map(|you| &you.player))
            .filter_map(|p| p.card_art.as_deref())
            .chain(self.store.art_paths())
            .collect();
        overseer_ui::art::forget_files(ctx, &cards);
    }

    fn say(&mut self, ctx: &egui::Context, words: &str) {
        self.said = Some((words.to_owned(), ctx.input(|i| i.time), SAID));
        ctx.request_repaint();
    }

    fn reach(&mut self, ctx: &egui::Context) {
        let actions: Vec<Action> = self
            .tray
            .as_ref()
            .map(|t| t.actions().collect())
            .unwrap_or_default();
        if self
            .knocked
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            Self::reveal(ctx, true);
        }
        for action in actions {
            match action {
                Action::Window => {
                    self.hide_overlay();
                    Self::reveal(ctx, true);
                }
                Action::Overlay => {
                    self.peek_overlay(ctx.input(|i| i.time));
                    Self::reveal(ctx, false);
                }
                Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }

    fn reveal(ctx: &egui::Context, focus: bool) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        // The Focus command presses Alt, which the game in front would get.
        if focus {
            overseer_native::come_forward();
        }
    }

    /// Saves the settings, and says so when that didn't work.
    pub(super) fn save_settings(&mut self, ctx: &egui::Context) {
        if !settings::save(&self.root, &self.settings) {
            self.save_all(ctx);
        }
    }

    /// The masthead: the match as a scorebug, the connection, and the
    /// window's own buttons. Says which of those was pressed.
    fn header(&self, ui: &mut Ui, edge: bool) -> (Option<header::Chrome>, bool) {
        header::draw(
            ui,
            &header::Masthead {
                board: &self.board,
                light: self.connection(ui.input(|i| i.time)),
                still: self.quality() == Quality::Efficient,
                maximized: maximized(ui.ctx()),
                open: match self.screen {
                    Screen::Settings => Some(header::Chrome::Settings),
                    Screen::History => Some(header::Chrome::History),
                    Screen::Lineups => Some(header::Chrome::Lineups),
                    Screen::Board | Screen::Help => None,
                },
                edge,
            },
        )
    }

    /// Whether the opening frame has its cached layout in place and is ready
    /// to fade in smoothly without sections popping in after reveal.
    pub(super) fn intro_ready(&self) -> bool {
        if self.link.broken.is_some()
            || self.link.stopped.is_some()
            || matches!(self.link.status, overseer_core::Status::Lost(_))
        {
            return true;
        }
        self.link.live()
            && !self.history.initial_loading()
            && !self.store.initial_loading()
            && (!self.board.players.is_empty() || self.feed.boards > 0)
    }

    /// How long until your games are asked for again, for History or for the
    /// board while you wait. Nothing finishes during a match, and the lobby
    /// needs the requests.
    fn history_due(&self) -> Option<std::time::Duration> {
        match self.screen {
            _ if playing(self.board.state.as_deref()) => None,
            Screen::History => self.history.asks_again(),
            Screen::Board => self.history.asks_for_board(),
            Screen::Settings | Screen::Lineups | Screen::Help => None,
        }
    }

    fn chrome(&mut self, ctx: &egui::Context, pressed: header::Chrome) {
        use egui::ViewportCommand;
        match pressed {
            header::Chrome::Settings => self.perform(ctx, Hint::Settings),
            header::Chrome::History => self.perform(ctx, Hint::History),
            header::Chrome::Lineups => self.perform(ctx, Hint::Lineups),
            header::Chrome::Minimize => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
            header::Chrome::Maximize => {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized(ctx)));
            }
            header::Chrome::Close => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }
}

impl App for Overseer {
    /// Makes each wheel notch go further than egui's forty points, and loads
    /// the fonts for what is typed.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // eframe keeps the events of a window nobody can see and hands them
        // over again on every tick, until a frame is drawn.
        if raw_input.viewport().visible() == Some(false) {
            return;
        }
        if self.listener().is_some() && !hotkey::catching() && !ctx.text_edit_focused() {
            let mut held = ctx.input(|i| i.modifiers);
            raw_input.events.retain(|event| {
                if let egui::Event::ModifiersChanged(now) = event {
                    held = *now;
                }
                !hotkey::takes(event, held)
            });
        }
        let_go(ctx, raw_input);
        let now = raw_input.time.unwrap_or(0.0);
        for event in &mut raw_input.events {
            match event {
                egui::Event::MouseWheel { unit, delta, .. }
                    if *unit == egui::MouseWheelUnit::Line && Wheel::whole(*delta) =>
                {
                    *delta *= self.wheel.notch(now);
                }
                egui::Event::Text(text)
                | egui::Event::Paste(text)
                | egui::Event::Ime(
                    egui::ImeEvent::Commit(text) | egui::ImeEvent::Preedit { text, .. },
                ) if !text.is_ascii() => {
                    overseer_ui::fonts::cover(ctx, text);
                }
                _ => {}
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let _lost = self.keep_all();
        if let Some((area, scale, maximized)) = overseer_native::normal_place() {
            let spot = Spot::restored(area, scale * self.place.zoom, maximized);
            eframe::set_value(storage, WINDOW_KEY, &spot);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        survive(|| self.tick(ctx));
        if self.gone.load(std::sync::atomic::Ordering::Relaxed) {
            // Past `survive`, for `main` to open Overseer again.
            std::panic::resume_unwind(Box::new("the graphics device was lost"));
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut Frame) {
        survive(|| self.draw(ui, frame));
    }
}

/// Runs a frame's work so a panic in it costs that frame and not the window.
/// The panic is still written down by the hook `main` sets, and egui's locks
/// don't poison, so the next frame starts clean.
fn survive(work: impl FnOnce()) {
    drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
}

impl Overseer {
    /// Everything that has to run while the window is minimised, when eframe
    /// skips `ui`: the bridge, the hotkey, the tray and the close button.
    fn tick(&mut self, ctx: &egui::Context) {
        self.place.zoom = ctx.zoom_factor();
        self.hold_least(ctx);
        self.read_again(ctx);
        if let Some(normal) = self.place.maximize {
            if ctx.cumulative_pass_nr() > 0 {
                self.place.maximize = None;
                overseer_native::maximize(normal);
            } else {
                ctx.request_repaint();
            }
        }
        self.pump(ctx);
        self.lineups.tick(ctx, &self.bridge, self.link.live());
        if self.link.live() {
            // Until app.json is read, it may say not to.
            if !settings::unsure(&self.root) {
                self.update
                    .ask(&self.bridge, &self.settings.updates, crate::update::now());
            }
            // Settings may have been left since the switch was pressed.
            if self.offline.pressed() {
                self.offline.ask(&self.bridge, ctx.input(|i| i.time));
            }
            for art in overseer_ui::art::wanted() {
                let asked = serde_json::json!({ "kind": art.0.label(), "name": art.1 });
                self.art_asks.push((self.bridge.ask("art", asked), art));
            }
            if self.screen == Screen::Board {
                let _others = self.history.not_mine(me(&self.board));
            }
            if !playing(self.board.state.as_deref()) {
                self.store.tick(
                    &self.bridge,
                    true,
                    (me(&self.board), self.board.waiting.as_deref()),
                    feed::now_secs(),
                );
            }
            if let Some(left) = self.history_due() {
                if left.is_zero() {
                    self.history.ask(&self.bridge, true, me(&self.board));
                } else {
                    ctx.request_repaint_after(left);
                }
            }
        }
        self.save_soon(ctx);
        self.closing(ctx);
        let now = ctx.input(|i| i.time);
        self.overlay(ctx, now);
        if !self.panel_visible {
            return;
        }
        let subject = self.career_subject(now).map(ToOwned::to_owned);
        if let Some(subject) = subject {
            self.career.follow(
                &self.bridge,
                Some(&subject),
                self.link.live(),
                &self.histories,
            );
            if self.link.live()
                && ctx.input(|i| i.viewport().minimized) != Some(true)
                && let Some(left) = self.career.asks_again()
            {
                ctx.request_repaint_after(left);
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui, frame: &Frame) {
        self.watch_frames(ui.ctx(), frame);
        motion::set_still(ui.ctx(), self.quality() == Quality::Efficient);
        let edge = edge(ui.ctx());
        if let Some(to) = edge
            && ui.input(|i| i.pointer.primary_pressed())
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(to));
        }
        self.window(ui, edge.is_some());
        self.touched(ui.ctx());
        self.keys.typing = ui.memory(egui::Memory::focused);
        if !ui.ctx().text_edit_focused() {
            self.keys.typing = None;
        }
        if let Some(to) = edge {
            ui.ctx().set_cursor_icon(resize_cursor(to));
        }
        overseer_ui::chrome::outline(ui.ctx());
        overseer_ui::chrome::focus(ui.ctx());
    }
}

fn report<T, E: std::fmt::Display>(what: &str, outcome: Result<T, E>) -> Result<T, E> {
    match outcome.as_ref() {
        Ok(_) => println!("{what} ok"),
        Err(why) => println!("{what} unavailable: {why}"),
    }
    outcome
}

/// A closure that asks egui for a frame, for whatever wakes the window from
/// outside it.
fn waker(ctx: &egui::Context) -> impl Fn() + Send + Sync + 'static + use<> {
    let ctx = ctx.clone();
    move || ctx.request_repaint()
}

/// Like `waker`, but for a new board, which needs one frame where egui gives
/// a plain repaint two. On Windows' software renderer each frame costs most
/// of a second.
fn board_waker(ctx: &egui::Context) -> impl Fn() + Send + Sync + 'static + use<> {
    let ctx = ctx.clone();
    move || ctx.request_repaint_after(std::time::Duration::from_millis(1))
}

#[cfg(test)]
pub(crate) fn snapshot_empty(
    ui: &mut Ui,
    shown: &Board,
    recap: &crate::recap::Recap<'_>,
    store: &crate::store::StoreView<'_>,
) {
    let board = Board {
        waiting: Some("game".to_owned()),
        you: shown.you.clone(),
        ..Board::default()
    };
    let _pressed = waiting::empty(
        ui,
        (&overseer_core::Status::Live, &board),
        None,
        (motion::EFFICIENT, recap, store),
        Some(false),
    );
}

#[cfg(test)]
pub(crate) fn snapshot_you(board: &Board) -> Option<&overseer_core::Player> {
    feed::yours(board)
}

#[cfg(test)]
pub(crate) fn snapshot_in_lobby(board: &Board) -> bool {
    feed::in_lobby(board)
}

#[cfg(test)]
pub(crate) fn snapshot_kept(you: &overseer_core::Saved) -> Board {
    waiting::kept_board(you, &settings::TagSettings::default())
}

#[cfg(test)]
pub(crate) fn testing(board: &Board, boards: u64, settings: &Settings) -> Overseer {
    // Neither the hotkey nor the tray in a test: one would read the keyboard
    // and the other would put an icon beside the clock.
    let mut app = Overseer::blank(
        Bridge::start(Path::new("."), || {}),
        (settings.clone(), board.clone()),
        Err(String::new()),
        crate::machine::Machine {
            memory: None,
            threads: 8,
            card: true,
        },
    );
    app.feed.boards = boards;
    app.link.status = overseer_core::Status::Live;
    app.link.ever_live = true;
    app
}

#[cfg(test)]
fn in_match() -> Overseer {
    let mut board = crate::shot::sample();
    board.state = Some("INGAME".to_owned());
    board.match_id = Some("m1".to_owned());
    let mut app = testing(&Board::default(), 0, &Settings::default());
    app.take(board);
    app
}

#[cfg(test)]
fn drawn(app: Overseer, wide: f32) -> egui_kittest::Harness<'static, Option<Overseer>> {
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(wide, 600.0))
        .build_ui_state(
            |ui, app: &mut Option<Overseer>| {
                if let Some(app) = app {
                    app.window(ui, false);
                }
            },
            None,
        );
    overseer_ui::fonts::install_fonts(&harness.ctx);
    harness
        .ctx
        .set_style_of(egui::Theme::Dark, overseer_ui::style());
    harness.run();
    *harness.state_mut() = Some(app);
    harness.step();
    harness.step();
    harness
}

#[cfg(test)]
pub(crate) fn snapshot_chrome(ui: &mut Ui, board: &Board, boards: u64, settings: &Settings) {
    use overseer_ui::{colour, space};
    let mut shown = testing(board, boards, settings);
    let _pressed = egui::Panel::top("header")
        .exact_size(header::HEIGHT)
        .frame(egui::Frame::NONE.fill(colour::BG_RAISED))
        .show(ui, |ui| shown.header(ui, false));
    let _clicked = egui::Panel::bottom("footer")
        .exact_size(space::XXL)
        .frame(egui::Frame::NONE.fill(colour::BG_RAISED))
        .show(ui, |ui| shown.footer(ui));
}

#[cfg(test)]
mod tests {
    use super::{drawn, in_match};
    use overseer_core::Status;

    #[test]
    fn intro_waits_for_cached_history_and_store_and_clears_seeded_on_failure() {
        let mut app = super::testing(
            &super::Board::default(),
            0,
            &crate::settings::Settings::default(),
        );
        let saved: overseer_core::Saved = serde_json::from_value(serde_json::json!({
            "player": { "puuid": "me", "name": "Me#NA1", "team": "Blue" },
            "at": 100.0
        }))
        .expect("saved you");
        app.seed(super::waiting::startup_board(
            saved,
            &crate::settings::TagSettings::default(),
        ));
        assert_eq!(app.picks.selected.as_deref(), Some("me"));
        assert_eq!(app.picks.panel_showing.as_deref(), Some("me"));
        assert!(
            !app.intro_ready(),
            "still waiting on initial history and store"
        );

        app.history = crate::history::History::showing(serde_json::json!({ "games": [] }));
        assert!(!app.intro_ready(), "still waiting on initial store");
        app.store = crate::store::Store::showing(serde_json::json!({ "fetchedAt": 100.0 }));
        assert!(
            app.intro_ready(),
            "ready once cached history and store land"
        );

        app.link.broken = Some("backend failed".to_owned());
        app.mark_lost(&egui::Context::default());
        assert!(
            app.board.players.is_empty(),
            "seeded row clears on startup error"
        );
        assert!(app.intro_ready(), "startup errors never wait to reveal");
    }

    #[test]
    fn history_asks_for_nothing_during_a_match() {
        let mut app = in_match();
        app.screen = super::Screen::History;
        app.history = crate::history::History::showing(serde_json::json!({ "games": [{}] }));
        assert_eq!(app.history_due(), None);
        app.board.state = Some("MENUS".to_owned());
        assert!(app.history_due().is_some());
        app.screen = super::Screen::Board;
        assert_eq!(app.history_due(), None, "the board has them already");
        app.history.lobby_up(true);
        assert!(app.history_due().is_some_and(|left| !left.is_zero()));
        app.board.state = Some("INGAME".to_owned());
        assert_eq!(app.history_due(), None);
    }

    #[test]
    fn a_past_game_opens_in_history() {
        use egui_kittest::kittest::Queryable as _;
        let mut app = super::testing(
            &super::Board::default(),
            0,
            &crate::settings::Settings::default(),
        );
        app.history = crate::shot::an_evening();
        let mut harness = drawn(app, 1200.0);
        let game = "Lotus, Competitive, Victory, 13 to 8, +12 RR, open it in History";
        harness.get_by_label(game).focus();
        harness.step();
        harness.key_press(egui::Key::Enter);
        for _frame in 0..30 {
            harness.step();
        }
        let app = harness.state().as_ref().expect("the app is up");
        assert_eq!(app.screen, super::Screen::History);
        assert!(app.history.is_open("more-4"));
    }

    #[test]
    fn a_message_has_the_narrowest_footer_to_itself_and_is_read_out() {
        use egui_kittest::kittest::{NodeT as _, Queryable as _};
        for words in [
            "A lineup, your notes, and your settings aren't saved. Close again to leave without them",
            super::MET_UNKNOWN,
            super::NOT_CLEARED,
        ] {
            let mut app = in_match();
            app.files.trouble = vec![("notes.json".to_owned(), String::new())];
            app.hotkey = Some(Err(String::new()));
            app.said = Some((words.to_owned(), 0.0, 10.0));
            let harness = drawn(app, crate::MINIMUM_SIZE[0]);
            let label = harness.get_by_label(words);
            assert!(label.rect().left() >= 0.0, "{words} is cut off");
            assert_eq!(label.accesskit_node().live(), egui::accesskit::Live::Polite);
            assert!(harness.query_by_label("Couldn't Read notes.json").is_none());
        }
    }

    #[test]
    fn a_click_on_note_in_the_footer_opens_one() {
        use egui_kittest::kittest::Queryable as _;
        let mut app = in_match();
        let root = std::env::temp_dir().join(format!("overseer-note-test-{}", std::process::id()));
        app.root.clone_from(&root);
        app.settings.welcome = crate::settings::Welcome::Seen;
        app.picks.selected = app.board.players.first().and_then(|p| p.puuid.clone());
        let mut harness = drawn(app, 1200.0);
        for _frame in 0..30 {
            harness.step();
        }
        assert!(harness.query_by_label_contains("Write a note").is_some());
        harness.get_by_label("Note, n").click();
        for _frame in 0..10 {
            harness.step();
        }
        let invited = harness.query_by_label_contains("Write a note").is_some();
        let typing = harness.ctx.text_edit_focused();
        drop(harness);
        drop(std::fs::remove_dir_all(root));
        assert!(!invited && typing);
    }

    fn rests_on(name: &str, at: egui::Pos2) -> bool {
        moves_off(name, at, None)
    }

    fn moves_off(name: &str, at: egui::Pos2, off: Option<(egui::Pos2, usize)>) -> bool {
        let mut board = crate::shot::sample();
        for player in &mut board.players {
            if player.is_self {
                player.auto_tags.push(overseer_core::AutoTag {
                    tag: Some("odin".to_owned()),
                    why: Some("Carried the Odin in 9 of 60 rounds".to_owned()),
                    means: Some("Carried the Odin in at least 15% of their rounds.".to_owned()),
                    kind: Some("Weapon".to_owned()),
                    order: None,
                });
            }
        }
        let settings = crate::settings::Settings {
            welcome: crate::settings::Welcome::Seen,
            ..crate::settings::Settings::default()
        };
        let mut app = super::testing(&board, 12, &settings);
        app.picks.selected = board
            .players
            .iter()
            .find(|p| p.name.as_deref() == Some(name))
            .and_then(|p| p.puuid.clone());
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1200.0, 900.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, app: &mut Option<super::Overseer>| {
                    if let Some(app) = app {
                        app.window(ui, false);
                    }
                },
                None,
            );
        overseer_ui::fonts::install_fonts(&harness.ctx);
        harness
            .ctx
            .set_style_of(egui::Theme::Dark, overseer_ui::style());
        harness.run();
        *harness.state_mut() = Some(app);
        for _frame in 0..30 {
            harness.step();
        }
        // Straight away, not after egui's half second of stillness.
        harness.hover_at(at);
        harness.step();
        harness.step();
        if let Some((spot, frames)) = off {
            harness.hover_at(spot);
            for _frame in 0..frames {
                harness.step();
            }
        }
        if let Ok(out) = std::env::var("TAG_OUT") {
            drop(harness.render().map(|i| i.save(out)));
        }
        harness.ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .iter()
                .any(|l| l.order == egui::Order::Tooltip)
        })
    }

    #[test]
    fn a_tag_explains_itself_wherever_it_is() {
        let spots = std::env::var("TAG_AT").ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some(egui::pos2(x.parse().ok()?, y.parse().ok()?))
        });
        if let Some(at) = spots {
            assert!(
                rests_on("Tenzei#0505", at),
                "resting at {at:?} opened nothing"
            );
            return;
        }
        let spots = [
            ("Vexlyn#4AM", (200.0, 186.0), "an enemy's row"),
            ("Tenzei#0505", (191.0, 604.0), "your own row"),
            ("Tenzei#0505", (954.0, 257.0), "the panel's reads"),
            ("Tenzei#0505", (880.0, 505.0), "a stat"),
        ];
        for (name, (x, y), what) in spots {
            assert!(rests_on(name, egui::pos2(x, y)), "{what} opened nothing");
        }
        assert!(
            !rests_on("Tenzei#0505", egui::pos2(700.0, 860.0)),
            "a card opened over nothing"
        );
        let odin = egui::pos2(191.0, 604.0);
        let beside = egui::pos2(260.0, 604.0);
        assert!(
            moves_off("Tenzei#0505", odin, Some((beside, 1))),
            "it dropped at once"
        );
        assert!(
            !moves_off("Tenzei#0505", odin, Some((beside, 20))),
            "it never went"
        );
    }

    #[test]
    fn a_clear_with_no_answer_is_said_to_be_unknown() {
        let mut app = in_match();
        app.clearing_met = Some(1);
        app.link.status = Status::Lost("gone".to_owned());
        app.mark_lost(&egui::Context::default());
        assert!(app.clearing_met.is_none());
        assert!(
            app.said
                .as_ref()
                .is_some_and(|(words, ..)| words.contains("may not"))
        );
    }
}
