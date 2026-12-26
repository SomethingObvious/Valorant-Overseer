//! The keyboard, and what each shortcut or footer button does.

use egui::{Key, Ui};

use super::feed::me;
use super::{Empty, Overseer, Screen};
use crate::controls::tapped;
use crate::hotkey::{self, Listener};
use crate::panel;
use crate::update::VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Hint {
    Worth,
    Pick,
    Note,
    Copy,
    Overlay,
    Settings,
    History,
    Lineups,
    Release,
    Updates,
    Quiet,
    Help,
    OverlayKey,
    Files,
}

#[derive(Debug, Default)]
pub(super) struct Keys {
    /// Until when the window's own shortcuts are left alone, after a press
    /// was caught for the overlay's button, since the window sees that
    /// press too and might see it after the catch is over.
    pub(super) quiet_until: f64,
    /// The text box that had the keyboard when the last frame ended. egui
    /// has already taken it away by the time a frame with Esc starts.
    pub(super) typing: Option<egui::Id>,
}

impl Overseer {
    pub(super) fn keys(&mut self, ui: &Ui) {
        let typing = ui.ctx().text_edit_focused();
        if hotkey::catching() || ui.input(|i| i.time) < self.keys.quiet_until {
            return;
        }
        // A picture, a clip, or a menu over the screen has the keys, and
        // Escape only closes it.
        let covered = self.screen == Screen::Lineups && self.lineups.fullscreen();
        if covered || egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let (up, down, settings, history, lineups, escape, overlay, worth, copy) = ui.input(|i| {
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                tapped(i, Key::Comma),
                tapped(i, Key::H),
                tapped(i, Key::L),
                i.key_pressed(Key::Escape),
                tapped(i, Key::O),
                i.key_pressed(Key::W),
                // egui turns Ctrl C into a Copy event and does not report
                // the key.
                i.events.iter().any(|e| matches!(e, egui::Event::Copy))
                    || (i.modifiers.command && i.key_pressed(Key::C)),
            )
        });
        // The first Esc only leaves the text box, which saves what is in it.
        if escape && self.keys.typing.is_some() {
            ui.memory_mut(egui::Memory::stop_text_input);
            return;
        }
        if escape {
            if self.screen == Screen::Board {
                self.empty = Empty::Plate;
            }
            self.screen = Screen::Board;
            ui.memory_mut(egui::Memory::stop_text_input);
            return;
        }
        if typing {
            return;
        }
        let ctx = ui.ctx();
        if self.screen == Screen::Board && self.note_key(ctx) {
            return;
        }
        if overlay {
            self.perform(ctx, Hint::Overlay);
        }
        for (pressed, hint) in [
            (worth, Hint::Worth),
            (copy && self.screen == Screen::Board, Hint::Copy),
            (settings, Hint::Settings),
            (history, Hint::History),
            (lineups, Hint::Lineups),
        ] {
            if pressed {
                self.perform(ctx, hint);
            }
        }
        // With the focus on a button, the arrows move the focus.
        let free = ui.memory(egui::Memory::focused).is_none();
        if (up || down) && free && self.screen != Screen::Lineups {
            self.screen = Screen::Board;
            self.step(down);
        }
        self.ends(ui);
    }

    /// Opens the note when N was pressed, on whoever the arrows before it came
    /// to, and leaves what was typed after it for the note.
    fn note_key(&mut self, ctx: &egui::Context) -> bool {
        // A held O flips the overlay once.
        let pressed = |event: &egui::Event| match event {
            egui::Event::Key {
                key,
                pressed: true,
                repeat,
                ..
            } if !repeat || *key != Key::O => Some(*key),
            _ => None,
        };
        let at = ctx.input(|i| i.events.iter().position(|e| pressed(e) == Some(Key::N)));
        let Some(at) = at.filter(|_| self.current().is_some()) else {
            return false;
        };
        let free = ctx.memory(egui::Memory::focused).is_none();
        let before: Vec<_> = ctx.input(|i| i.events.iter().take(at).filter_map(pressed).collect());
        for key in before {
            match key {
                Key::ArrowUp | Key::ArrowDown if free => self.step(key == Key::ArrowDown),
                Key::O => self.perform(ctx, Hint::Overlay),
                _ => {}
            }
        }
        if self.current().is_none() {
            return true;
        }
        ctx.input_mut(|i| {
            let typed = i.events.split_off(at + 1);
            // The key's own letter, which isn't N on every keyboard.
            let own = |e: &egui::Event| matches!(e, egui::Event::Text(_));
            let skip = usize::from(typed.first().is_some_and(own));
            i.events = typed.into_iter().skip(skip).collect();
        });
        self.perform(ctx, Hint::Note);
        true
    }

    fn ends(&mut self, ui: &Ui) {
        let (top, bottom, help, cross) = ui.input(|i| {
            (
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                tapped(i, Key::F1) || tapped(i, Key::Questionmark),
                tapped(i, Key::T),
            )
        });
        if cross && self.screen == Screen::Board {
            self.other_team();
        }
        if help {
            self.perform(ui.ctx(), Hint::Help);
        }
        if (top || bottom) && self.screen == Screen::Board {
            let order = self.visible_order();
            if let Some(id) = if top { order.first() } else { order.last() } {
                self.pick(id.clone());
            }
        }
    }

    pub(super) fn perform(&mut self, ctx: &egui::Context, hint: Hint) {
        match hint {
            Hint::Worth => {
                self.screen = Screen::Board;
                if !self.board.players.iter().any(|p| p.smurf) {
                    self.say(ctx, "Nobody Worth a Look in This Lobby");
                }
                self.next_flagged(None);
            }
            Hint::Pick if self.screen == Screen::Lineups => self.lineups.step_down(),
            Hint::Pick => {
                self.screen = Screen::Board;
                self.step(true);
            }
            Hint::Note => self.note(ctx),
            Hint::Copy => {
                // Only a name with a tag is a Riot ID. A hidden one is an agent.
                let Some(name) = self.current().map(|p| p.name.clone()) else {
                    return;
                };
                match name.filter(|n| n.contains('#')) {
                    Some(id) => panel::card::copy(ctx, id),
                    None => self.say(
                        ctx,
                        "Overseer Doesn't Have Their Riot ID, So There's Nothing to Copy",
                    ),
                }
            }
            Hint::Overlay => self.flip_overlay(ctx.input(|i| i.time)),
            Hint::Settings => {
                self.screen = if self.screen == Screen::Settings {
                    Screen::Board
                } else {
                    Screen::Settings
                };
            }
            Hint::History => {
                if self.screen == Screen::History {
                    self.screen = Screen::Board;
                } else {
                    self.screen = Screen::History;
                    let live = self.link.live();
                    self.history.ask(&self.bridge, live, me(&self.board));
                }
            }
            Hint::Lineups => self.flip_lineups(),
            Hint::Release => {
                if let Some(page) = crate::update::newer(&self.settings.updates, VERSION)
                    .and_then(crate::update::page)
                {
                    drop(overseer_native::launch(crate::explorer().arg(page)));
                }
            }
            Hint::Quiet => self.quiet(ctx),
            Hint::OverlayKey => {
                self.screen = Screen::Settings;
                crate::view::open_at(ctx, "Overlay");
            }
            Hint::Files => crate::open_folder(&self.root.join(".overseer")),
            Hint::Updates => {
                self.screen = Screen::Settings;
                crate::view::open_at(ctx, "Updates");
            }
            Hint::Help => {
                if self.screen == Screen::Help {
                    self.screen = Screen::Board;
                } else {
                    if self.screen == Screen::Lineups {
                        crate::view::open_at(ctx, "Keyboard Shortcuts");
                    }
                    self.screen = Screen::Help;
                }
            }
        }
    }

    pub(super) fn flip_lineups(&mut self) {
        if self.screen == Screen::Lineups {
            self.screen = Screen::Board;
            return;
        }
        self.screen = Screen::Lineups;
        let main = self
            .board
            .players
            .iter()
            .find(|p| p.is_self)
            .and_then(|p| p.top_agents.first())
            .and_then(|t| t.agent.as_deref());
        self.lineups.open(
            &self.bridge,
            self.link.live(),
            self.board.map.as_deref(),
            main,
        );
    }

    fn note(&mut self, ctx: &egui::Context) {
        let Some(id) = self.current().and_then(|p| p.puuid.clone()) else {
            return;
        };
        self.screen = Screen::Board;
        if self.panel_visible {
            panel::note::write_note(ctx, &id);
            // egui lets go of a box that isn't drawn by the next frame, and
            // the panel fades to another player for longer than that.
            self.picks.panel_showing = Some(id.clone());
            // The note stays up when the pointer leaves the row.
            self.picks.selected = Some(id);
        } else {
            self.say(
                ctx,
                "Notes are written in the detail panel. Widen the window, or turn the panel on in Settings",
            );
        }
    }

    fn quiet(&mut self, ctx: &egui::Context) {
        if crate::controls::pressed_twice(ctx, &mut self.quieting) {
            self.settings.updates.check_updates = false;
            self.save_settings(ctx);
            self.say(ctx, "Update notices off. Settings turns them back on");
        }
    }

    pub(super) fn listener(&self) -> Option<&Listener> {
        self.hotkey.as_ref().and_then(|k| k.as_ref().ok())
    }

    pub(super) fn overlay_key(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let heard = self.listener().map(Listener::heard).unwrap_or_default();
        // In a note or a search box, a plain letter is only a letter.
        let typed = if ctx.text_edit_focused() {
            heard.typed
        } else {
            0
        };
        if (heard.presses - typed) % 2 == 1 {
            self.flip_overlay(now);
        }
        if heard.done {
            self.keys.quiet_until = now + 0.3;
        }
        if let Some(caught) = heard.caught {
            self.settings.overlay.key = caught;
            self.save_settings(ctx);
        }
        let in_front = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if hotkey::catching()
            && (self.screen != Screen::Settings || !in_front)
            && let Some(listener) = self.listener()
        {
            listener.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{drawn, in_match};

    #[test]
    fn an_open_menu_or_picture_has_the_keys() {
        let press = |app, before: fn(&egui::Context)| {
            let mut harness = drawn(app, 1000.0);
            before(&harness.ctx);
            harness.key_press(egui::Key::H);
            harness.step();
            harness.state().as_ref().map(|app| app.screen)
        };
        let menu = |ctx: &egui::Context| egui::Popup::open_id(ctx, egui::Id::new("menu"));
        assert_eq!(press(in_match(), menu), Some(crate::app::Screen::Board));
        assert_eq!(press(in_match(), |_| {}), Some(crate::app::Screen::History));
        let mut app = in_match();
        app.screen = crate::app::Screen::Lineups;
        app.lineups.view_picture();
        assert_eq!(press(app, |_| {}), Some(crate::app::Screen::Lineups));
    }

    #[test]
    fn a_note_opens_on_the_player_the_arrows_came_to() {
        let mut app = in_match();
        app.panel_visible = true;
        let order = app.visible_order();
        app.picks.selected = order.first().cloned();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let text = |text: &str| egui::Event::Text(text.to_owned());
        let down = key(egui::Key::ArrowDown);
        let input = egui::RawInput {
            events: vec![
                down.clone(),
                down,
                key(egui::Key::N),
                text("n"),
                key(egui::Key::N),
                text("n"),
                key(egui::Key::O),
                text("o"),
            ],
            ..egui::RawInput::default()
        };
        let ctx = egui::Context::default();
        let mut left = Vec::new();
        let mut done = ctx.run_ui(input, |ui| {
            app.keys(ui);
            left = ui.input(|i| i.events.clone());
        });
        done.textures_delta.clear();
        assert_eq!(app.picks.selected.as_ref(), order.get(2));
        assert_eq!(app.picks.panel_showing, app.picks.selected);
        left.retain(|event| matches!(event, egui::Event::Text(_)));
        assert_eq!(left, [text("n"), text("o")], "what the note begins with");
        assert!(app.shown.peek_until.is_none());
    }

    /// What `keys` leaves of a frame with `events` in it.
    fn after_keys(app: &mut crate::app::Overseer, events: Vec<egui::Event>) -> Vec<egui::Event> {
        let input = egui::RawInput {
            events,
            ..egui::RawInput::default()
        };
        let mut left = Vec::new();
        let mut done = egui::Context::default().run_ui(input, |ui| {
            app.keys(ui);
            left = ui.input(|i| i.events.clone());
        });
        done.textures_delta.clear();
        left
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_note_key_takes_its_own_letter_and_no_other_key() {
        let mut app = in_match();
        app.panel_visible = true;
        app.picks.selected = app.visible_order().first().cloned();
        let text = |text: &str| egui::Event::Text(text.to_owned());
        let left = after_keys(&mut app, vec![key(egui::Key::N), text("т"), text("a")]);
        assert_eq!(left, [text("a")], "what the key types in Russian");

        // egui counts a second press with no release as a repeat.
        let held = vec![key(egui::Key::O), key(egui::Key::O), key(egui::Key::N)];
        after_keys(&mut app, held);
        assert!(app.shown.peek_until.is_some(), "a held O flips it once");

        app.board.players.clear();
        app.picks.selected = None;
        after_keys(&mut app, vec![key(egui::Key::N), key(egui::Key::H)]);
        assert_eq!(app.screen, crate::app::Screen::History);
    }

    #[test]
    fn a_held_key_flips_a_shortcut_once() {
        let ctx = egui::Context::default();
        let event = |repeat| egui::Event::Key {
            key: egui::Key::H,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::NONE,
        };
        let mut taps = 0;
        for _ in 0..3 {
            let input = egui::RawInput {
                events: vec![event(false)],
                ..egui::RawInput::default()
            };
            let mut done = ctx.run_ui(input, |ui| {
                taps += i32::from(ui.input(|i| crate::controls::tapped(i, egui::Key::H)));
            });
            done.textures_delta.clear();
        }
        assert_eq!(taps, 1);
    }

    #[test]
    fn copy_only_copies_a_riot_id_and_says_when_there_is_none() {
        let ctx = egui::Context::default();
        let mut app = in_match();
        app.picks.selected = app.board.players.first().and_then(|p| p.puuid.clone());
        if let Some(player) = app.board.players.first_mut() {
            player.name = Some("Jett".to_owned());
        }
        app.perform(&ctx, super::Hint::Copy);
        assert!(
            app.said
                .as_ref()
                .is_some_and(|(words, ..)| words.contains("Riot ID"))
        );
    }
}
