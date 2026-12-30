use egui::{CentralPanel, Panel, Rect, Ui, vec2};
use overseer_ui::{self, colour, motion, space};

use super::split::panel_width;
use super::waiting::empty;
use super::{Empty, Overseer, RESTATE, Screen};
use crate::board::{self, Asked, Place, Scene, Side};
use crate::settings::{self, Discord, Quality, Welcome};
use crate::{notes, overlay, panel, view};

impl Overseer {
    pub(super) fn detail(&mut self, ui: &mut Ui, width: f32) -> Rect {
        Panel::right("detail")
            .exact_size(panel_width(width, self.settings.panel_width))
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let all = ui.max_rect();
                ui.painter().add(egui::Shape::gradient_rect(
                    all,
                    egui::Direction::TopDown,
                    [colour::BG_RAISED, colour::BG],
                ));
                ui.painter()
                    .vline(all.left(), all.y_range(), (1.0, colour::VOID));
                ui.painter().vline(
                    all.left() + 1.0,
                    all.y_range(),
                    (1.0, colour::TEXT_STRONG.gamma_multiply(0.07)),
                );
                let from = vec2(motion::RISE * 2.0, 0.0);
                motion::slide(ui, egui::Id::new("detail-open"), 0.0, from, |ui| {
                    let kept = self.kept();
                    let board = kept.as_ref().unwrap_or(&self.board);
                    let wanted = kept
                        .as_ref()
                        .map_or_else(|| self.current(), |kept| kept.players.first())
                        .and_then(|p| p.puuid.clone());
                    let over = self.pace(motion::QUICK) / 2.0;
                    let mut settled = ui.ctx().animate_value_with_time(
                        egui::Id::new("panel-subject"),
                        f32::from(wanted == self.picks.panel_showing),
                        over,
                    );
                    if settled <= 0.02 && wanted != self.picks.panel_showing {
                        self.picks.panel_showing = wanted;
                        ui.ctx().request_repaint();
                        if over <= 0.0 {
                            settled = 1.0;
                        }
                    }
                    ui.multiply_opacity(0.92f32.mul_add(settled, 0.08));
                    ui.add_space(space::MD);
                    let showing = kept.as_ref().map_or_else(
                        || {
                            let id = self.picks.panel_showing.as_ref()?;
                            board.players.iter().find(|p| p.puuid.as_ref() == Some(id))
                        },
                        |kept| kept.players.first(),
                    );
                    let side = showing.map_or(Side::Enemy, |p| board::side_of(board, p));
                    let still = self.quality() == Quality::Efficient;
                    // Lent and not taken, since a panic in here is survived and
                    // the next save would write whatever was left.
                    let seen = (board.match_id.as_deref(), still, &self.settings.tendencies);
                    if panel::show(ui, showing, side, &mut self.notes, &self.career, seen)
                        && !notes::save(&self.root, notes::About::Players, &self.notes)
                    {
                        self.save_all(ui.ctx());
                    }
                });
            })
            .response
            .rect
    }

    fn settings_screen(&mut self, ui: &mut Ui, chrome: egui::Frame, turning: f32) {
        let quality = self.quality();
        let why = if self.budget.calm == super::pace::Calm::Software {
            Some(
                "Staying on Efficient because no graphics card is drawing the window, and Full would take most of a second a frame.",
            )
        } else if self.settings.quality != Quality::Auto {
            None
        } else if self.budget.calm == super::pace::Calm::Animations {
            Some(
                "Switched to Efficient because animation effects are off in Windows. Pick Full or Efficient to choose yourself.",
            )
        } else if self.budget.dropped {
            Some(
                "Switched to Efficient because the window was lagging. Pick Full or Efficient to choose yourself.",
            )
        } else {
            None
        };
        let trouble = view::Trouble {
            hotkey: self
                .hotkey
                .as_ref()
                .and_then(|k| k.as_ref().err())
                .map(String::as_str),
            tray: self.tray.as_ref().err().map(String::as_str),
        };
        let mut changed = false;
        self.offline.playing = super::feed::playing(self.board.state.as_deref());
        CentralPanel::default().frame(chrome).show(ui, |ui| {
            ui.multiply_opacity(0.90f32.mul_add(turning, 0.10));
            changed = view::settings(
                ui,
                &mut self.settings,
                (quality, why, &self.machine),
                (trouble, &self.root, &mut self.offline),
            );
        });
        let again = egui::Id::new(view::TRAY_AGAIN);
        if ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(again))
            .is_some()
        {
            self.tray = crate::tray::start(&self.root, super::waker(ui.ctx()));
        }
        if ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::new(view::CLEAR_MET)))
            .is_some()
        {
            if self.link.live() {
                self.clearing_met = Some(self.bridge.ask("clear_met", serde_json::Value::Null));
            } else {
                self.say(ui.ctx(), super::NOT_CLEARED);
            }
        }
        let catch = egui::Id::new(view::CATCH_KEY);
        if ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(catch))
            .is_some()
            && let Some(listener) = self.listener()
        {
            listener.catch();
        }
        if changed {
            self.save_settings(ui.ctx());
            self.retag();
            self.tell_games_read();
        }
        let now = ui.input(|i| i.time);
        if self.link.live() {
            self.offline.ask(&self.bridge, now);
        }
        // Asked again every few seconds, so the switch follows the proxy.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(crate::offline::POLL));
    }

    pub(super) fn other_screen(&mut self, ui: &mut Ui, chrome: egui::Frame, turning: f32) -> bool {
        let live = self.link.live();
        match self.screen_showing {
            Screen::Board => return false,
            Screen::Settings => self.settings_screen(ui, chrome, turning),
            Screen::History => self.history_screen(ui, chrome, turning),
            Screen::Help => {
                CentralPanel::default().frame(chrome).show(ui, |ui| {
                    ui.multiply_opacity(0.90f32.mul_add(turning, 0.10));
                    view::help(ui);
                });
            }
            Screen::Lineups => {
                self.lineups.show(
                    ui,
                    (&self.bridge, &self.root),
                    live,
                    (
                        0.90f32.mul_add(turning, 0.10),
                        self.settings.clip(),
                        crate::lineups::Look {
                            turn: self.settings.lineups.map_turn,
                            names: self.settings.lineups.names_on_map,
                            showing: self.settings.lineups.shown_on_map,
                            area: self.settings.lineups.area_colour.as_deref(),
                            agent: &self.settings.lineups.default_agent,
                            slow: self.slow_pc(),
                            redraws: &self.settings.lineups.redraws,
                        },
                    ),
                );
                if let Some(agent) = self.lineups.new_default() {
                    self.settings.lineups.default_agent = agent;
                    self.save_settings(ui.ctx());
                }
                if let Some(on) = self.lineups.new_looping() {
                    self.settings.lineups.clip_loop = on;
                    self.save_settings(ui.ctx());
                }
                if let Some(redraw) = self.lineups.redraw_seen() {
                    self.settings.lineups.redraws.redraws_seen.push(redraw);
                    self.save_settings(ui.ctx());
                }
            }
        }
        self.panel_visible = false;
        true
    }

    fn history_screen(&mut self, ui: &mut Ui, chrome: egui::Frame, turning: f32) {
        let now_ms = now_ms();
        let live = self.link.live();
        let mut noted = false;
        let me = super::feed::me(&self.board);
        if self.history.not_mine(me) {
            self.history.ask(&self.bridge, live, me);
        }
        CentralPanel::default().frame(chrome).show(ui, |ui| {
            ui.multiply_opacity(0.90f32.mul_add(turning, 0.10));
            noted = self.history.show(ui, now_ms, live);
        });
        if noted && !notes::save(&self.root, notes::About::Games, &self.history.notes) {
            self.save_all(ui.ctx());
        }
    }

    fn overlay_view(&self, ui: &mut Ui) -> (f32, bool) {
        if self.board.players.is_empty() {
            return (overlay::greeting(ui), false);
        }
        let corner = ui.max_rect();
        let drew = self.rows(ui, Place::Overlay).drew;
        (drew, overlay::hide_button(ui, corner))
    }

    pub(super) fn overlay(&mut self, ctx: &egui::Context, now: f64) {
        if let Some(until) = self.shown.peek_until.filter(|t| *t > now) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
        }
        if !self.overlay_up(now) {
            return;
        }
        let Some(screen) = overlay::Screen::of_the_game(ctx) else {
            return;
        };
        let last = self.shown.drew.unwrap_or(overlay::DESIGNED);
        let mut drew = last;
        let mut hidden = false;
        {
            let this = &*self;
            overlay::show(ctx, (this.settings.overlay.corner, screen), last, |ui| {
                (drew, hidden) = this.overlay_view(ui);
            });
        }
        overseer_native::never_activate(overlay::TITLE);
        if hidden {
            self.hide_overlay();
            ctx.request_repaint();
        }
        let drew = drew.min(screen.tallest());
        if (drew - last).abs() > 0.5 {
            self.shown.drew = Some(drew);
            ctx.request_repaint();
        }
    }

    pub(super) fn tell_games_read(&self) {
        // The backend deletes what is older than `keep`, so the defaults
        // don't stand in for settings that couldn't be read.
        if settings::unsure(&self.root) {
            return;
        }
        let _asked = self.bridge.ask(
            "games_read",
            serde_json::json!({
                "count": self.settings.games_read,
                "days": self.settings.games_within,
                "keep": self.settings.party_kept,
                "rawKd": self.settings.team_kd == settings::TeamKd::Raw,
            }),
        );
        let _told = self.bridge.ask(
            "discord",
            serde_json::json!({ "on": self.settings.discord == Discord::On }),
        );
    }

    pub(super) fn board_view(&mut self, ui: &mut Ui) {
        if self.settings.welcome == Welcome::Due
            && !self.board.players.is_empty()
            && view::welcome(ui)
        {
            self.settings.welcome = Welcome::Seen;
            self.save_settings(ui.ctx());
        }
        let touched = self.rows(ui, Place::Window);
        let typing = ui.ctx().text_edit_focused();
        let now = ui.input(|i| i.time);
        if !self.picks.keyboard_owns && !typing && touched.hovered != self.picks.hovered {
            self.picks.hovered = touched.hovered;
            self.picks.hovered_at = now;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(super::picks::DWELL));
        }
        if touched.clicked.is_some() {
            self.picks.selected = touched.clicked;
        }
        // The waiting plate has no columns to go by.
        if !self.board.players.is_empty() {
            self.sorted = touched.sorted;
        }
        if let Some(head) = touched.heading {
            self.sort.clicked(head);
        }
        if let Some(team) = touched.worth {
            self.next_flagged(Some(&team));
        }
        if let Some(game) = touched.game {
            self.history.open_only(game);
            self.perform(ui.ctx(), super::keys::Hint::History);
        }
        if let Some(offer_id) = touched.flipped {
            self.store.flip(&self.bridge, self.link.live(), &offer_id);
        }
        match touched.waiting {
            Some(Asked::LastStats) => self.empty = Empty::LastStats,
            Some(Asked::Reconnect) => self.reconnect(ui.ctx()),
            None if !self.board.players.is_empty() => self.empty = Empty::Plate,
            None => {}
        }
    }

    pub(super) fn showing_kept(&self) -> bool {
        self.board.players.is_empty() && self.empty == Empty::LastStats && self.board.you.is_some()
    }

    pub(super) fn kept(&self) -> Option<overseer_core::Board> {
        self.board
            .you
            .as_ref()
            .filter(|_| self.showing_kept())
            .map(|you| super::waiting::kept_board(you, &self.settings.tags))
    }

    fn rows(&self, ui: &mut Ui, place: Place) -> board::Touched {
        let kept;
        let mut said = None;
        let recap = self.history.recap(self.link.live(), now_ms());
        let store = self
            .store
            .view(super::feed::now_secs(), super::feed::yours(&self.board));
        let shown = if self.board.players.is_empty() {
            let asked = self.showing_kept() && place == Place::Window;
            let Some(you) = self.board.you.as_ref().filter(|_| asked) else {
                let pressed = empty(
                    ui,
                    (&self.link.status, &self.board),
                    self.reason(),
                    (self.pace(RESTATE), &recap, &store),
                    (place == Place::Window)
                        .then_some(self.link.stopped.is_some() || self.link.broken.is_some()),
                );
                return board::Touched {
                    waiting: pressed.asked,
                    game: pressed.game,
                    flipped: pressed.flipped,
                    ..board::Touched::default()
                };
            };
            said = Some(format!(
                "Your stats from {}. They're from the last match Overseer read, and the board comes back once you're in a lobby. Press Esc to go back.",
                crate::history::kept_ago(now_ms(), you.at)
            ));
            kept = super::waiting::kept_board(you, &self.settings.tags);
            &kept
        } else {
            &self.board
        };
        let now = ui.input(|i| i.time);
        let scene = Scene {
            board: shown,
            sort: match place {
                Place::Window => &self.sort,
                Place::Overlay => &self.sorted,
            },
            selected: self.picks.selected.as_deref(),
            notes: &self.notes,
            hidden: &self.settings.hidden_columns,
            enemies_first: self.settings.enemies_first,
            team_kd: self.settings.team_kd,
            place,
            still: self.quality() == Quality::Efficient,
            since: (now - self.picks.roster_at) as f32,
            lost: self.link.lost_at.is_some(),
            recap: (place == Place::Window
                && super::feed::in_lobby(shown)
                && (!recap.games.is_empty() || recap.loading))
                .then_some(&recap),
            store: (place == Place::Window && super::feed::in_lobby(shown)).then_some(&store),
        };
        let Some(said) = said else {
            return board::draw(ui, &scene);
        };
        // The note goes in first from the bottom, since the board's scroll
        // area takes all the height it is given.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            view::note_in(ui, &said, colour::HINT);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                board::draw(ui, &scene)
            })
            .inner
        })
        .inner
    }
}

fn now_ms() -> i64 {
    i64::try_from(crate::update::since_epoch().as_millis()).unwrap_or(i64::MAX)
}
