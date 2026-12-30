use egui::{CentralPanel, Panel, Ui};
use overseer_ui::{self, colour, motion, space};

use super::keys::Hint;
use super::picks::DWELL;
use super::split::panel_grip;
use super::{COMPACT, Overseer, Screen};
use crate::settings::Quality;
use crate::{board, header};

impl Overseer {
    fn ask_for_frames(&self, ctx: &egui::Context, now: f64) {
        if self.picks.hovered.is_some() && now - self.picks.hovered_at < DWELL {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(DWELL));
        }
        // The rows land from a timestamp, not egui's animator, so nothing
        // else asks for these frames.
        if board::settling(
            (now - self.picks.roster_at) as f32,
            self.quality() == Quality::Efficient,
        ) {
            ctx.request_repaint();
        }
    }

    fn footer_note(&mut self, ctx: &egui::Context, noted: bool) {
        if noted {
            self.perform(ctx, Hint::Note);
            // The box has to be there in the frame that gives it the keyboard.
            ctx.request_discard("a note was opened");
        }
    }

    pub(super) fn window(&mut self, ui: &mut Ui, edge: bool) {
        self.keys(ui);
        if ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
            self.picks.keyboard_owns = false;
        }
        let now = ui.input(|i| i.time);
        self.ask_for_frames(ui.ctx(), now);
        self.appear(ui, now);

        let chrome = egui::Frame::NONE.fill(colour::BG);
        let (pressed, refresh) = Panel::top("header")
            .exact_size(header::HEIGHT)
            .frame(egui::Frame::NONE.fill(colour::BG_RAISED))
            .show(ui, |ui| self.header(ui, edge))
            .inner;
        let clicked = Panel::bottom("footer")
            .exact_size(space::XXL)
            .frame(egui::Frame::NONE.fill(colour::BG_RAISED))
            .show(ui, |ui| self.footer(ui))
            .inner;
        if let Some(pressed) = pressed {
            self.chrome(ui.ctx(), pressed);
        }
        if refresh {
            self.look_again(ui.ctx());
        }
        // A click takes the keyboard from every box it lands outside of, so the
        // note is opened once the panel has been drawn.
        let noted = clicked == Some(Hint::Note) && self.screen_showing == Screen::Board;
        if let Some(hint) = clicked.filter(|_| !noted) {
            self.perform(ui.ctx(), hint);
        }

        let over = self.pace(motion::QUICK) / 2.0;
        let mut turning = ui.ctx().animate_value_with_time(
            egui::Id::new("screen"),
            f32::from(self.screen == self.screen_showing),
            over,
        );
        if turning <= 0.02 && self.screen != self.screen_showing {
            if self.screen_showing == Screen::Settings {
                self.offline.leave();
            }
            if self.screen_showing == Screen::Lineups {
                self.lineups.leave();
                self.drop_pictures(ui.ctx());
            }
            self.screen_showing = self.screen;
            if self.screen == Screen::Settings {
                self.offline.opened();
            }
            // With nothing to fade, a frame at this strength is a flash.
            if over <= 0.0 {
                turning = 1.0;
            }
        }
        if self.other_screen(ui, chrome, turning) {
            return;
        }
        self.board_layout(ui, turning, noted);
    }

    fn board_layout(&mut self, ui: &mut Ui, turning: f32, noted: bool) {
        let width = ui.available_width();
        let was = self.panel_visible;
        self.panel_visible = width >= COMPACT
            && self.settings.panel
            && (!self.board.players.is_empty() || self.showing_kept());
        if self.panel_visible && !was {
            ui.ctx().request_repaint();
        }
        let panel = self.panel_visible.then(|| self.detail(ui, width));
        self.footer_note(ui.ctx(), noted);
        CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let all = ui.max_rect();
                ui.painter().add(egui::Shape::gradient_rect(
                    all,
                    egui::Direction::TopDown,
                    [colour::BG, colour::VOID],
                ));
                ui.multiply_opacity(0.90f32.mul_add(turning, 0.10));
                self.board_view(ui);
            });
        if let Some(panel) = panel
            && panel_grip(ui, panel, width, &mut self.settings.panel_width)
        {
            self.save_settings(ui.ctx());
        }
    }
}
