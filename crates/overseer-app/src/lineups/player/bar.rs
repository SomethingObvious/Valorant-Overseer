//! The bar under a clip, with its timeline and buttons.

use egui::{Align2, Color32, CursorIcon, Id, Rect, Sense, Ui, pos2, vec2};
use overseer_ui::fonts::Face;
use overseer_ui::{colour, size};

use super::icons::{corners, ink, looping, shade, speaker_mark, track, triangle};
use super::{Player, Prefs, SETTLED, SPEEDS, STRIP, speed_name};
use crate::controls;

impl Player {
    /// The bar over the bottom of the video: the timeline along its top,
    /// then play and the time on the left, and the volume, the speed and
    /// full screen on the right.
    pub(super) fn controls(&mut self, ui: &Ui, rect: Rect, id: Id, fade: f32) {
        let painter = ui.painter_at(rect);
        let strip = Rect::from_min_max(pos2(rect.left(), rect.bottom() - STRIP), rect.max);
        shade(
            &painter,
            Rect::from_min_max(strip.min - vec2(0.0, 24.0), strip.max),
            fade,
        );
        let line = Rect::from_min_max(
            pos2(strip.left() + 10.0, strip.top()),
            pos2(strip.right() - 10.0, strip.top() + 14.0),
        );
        self.timeline(ui, &painter, line, id, fade);
        let y = f32::midpoint(line.bottom(), strip.bottom());
        let ink = |hot: bool| ink(hot).gamma_multiply(fade);

        let spot = Rect::from_center_size(pos2(strip.left() + 22.0, y), vec2(28.0, 28.0));
        let said = if self.playing() { "Pause" } else { "Play" };
        let play = button(ui, spot, id.with("play"), said);
        if self.playing() {
            for dx in [-4.0, 4.0] {
                let bar = Rect::from_center_size(spot.center() + vec2(dx, 0.0), vec2(4.0, 13.0));
                painter.rect_filled(bar, 1.0, ink(play.hovered()));
            }
        } else {
            triangle(
                &painter,
                spot.center() + vec2(-1.0, 0.0),
                0.65,
                ink(play.hovered()),
            );
        }
        if play.clicked() {
            self.toggle();
        }

        let mut x = strip.right() - 8.0;
        let spot = Rect::from_min_max(pos2(x - 28.0, y - 14.0), pos2(x, y + 14.0));
        let said = if self.big { "Smaller" } else { "Bigger" };
        let full = button(ui, spot, id.with("big"), said);
        corners(&painter, spot, self.big, ink(full.hovered()));
        if full.clicked() {
            self.big = !self.big;
        }
        x = spot.left() - 4.0;

        let least = strip.left() + 40.0;
        if x - 28.0 >= least {
            x = self.loop_button(ui, &painter, (x, y), (id, fade));
        }
        let reach = (rect.width() * 0.22).clamp(36.0, 84.0);
        let [speed, speaker, volume] = fitting(x - least, speed_wide(&painter, self.prefs), reach);
        if speed {
            x = self.speed_button(ui, &painter, pos2(x, y), id, fade) - 8.0;
        }
        if volume {
            let bar = Rect::from_min_max(pos2(x - reach, y - 10.0), pos2(x, y + 10.0));
            self.volume(ui, &painter, bar, id, fade);
            x = bar.left();
        }
        if speaker {
            x = self.speaker_button(ui, &painter, (x, y), (id, fade));
        }

        self.time(&painter, (strip.left() + 42.0, x - 8.0), y, fade);
    }

    fn speaker_button(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        (right, y): (f32, f32),
        (id, fade): (Id, f32),
    ) -> f32 {
        let spot = Rect::from_min_max(pos2(right - 30.0, y - 13.0), pos2(right - 4.0, y + 13.0));
        let quiet = self.muted || self.prefs.volume <= 0.0;
        let said = if quiet { "Unmute" } else { "Mute" };
        let speaker = button(ui, spot, id.with("mute"), said);
        let ink = ink(speaker.hovered());
        speaker_mark(painter, spot, quiet, ink.gamma_multiply(fade));
        if speaker.clicked() {
            self.muted = !quiet;
            if self.prefs.volume <= 0.0 {
                self.prefs.volume = 100.0;
            }
            self.sound();
        }
        spot.left()
    }

    fn time(&self, painter: &egui::Painter, room: (f32, f32), y: f32, fade: f32) {
        let at = self.scrub.map_or(self.at, |(_, t)| t);
        let (from, to) = self.span;
        let time = format!(
            "{} / {}",
            crate::lineups::clip::clock((at - from).clamp(0.0, to - from)),
            crate::lineups::clip::clock(to - from)
        );
        let font = Face::Body.at(size::LABEL);
        let galley = painter.layout_no_wrap(time, font, colour::TEXT.gamma_multiply(fade));
        if room.0 + galley.size().x < room.1 {
            painter.galley(
                pos2(room.0, y - galley.size().y / 2.0),
                galley,
                colour::TEXT,
            );
        }
    }

    fn timeline(&mut self, ui: &Ui, painter: &egui::Painter, rect: Rect, id: Id, fade: f32) {
        let (from, to) = self.span;
        let response = ui
            .interact(rect, id.with("timeline"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, "Where the clip is")
        });
        let held = pressed(ui, &response);
        // A quick click can come and go within one frame.
        if (held || (response.clicked() && self.scrub.is_none()))
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let share = f64::from(((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
            let t = (to - from).mul_add(share, from);
            let was = self.scrub.map_or_else(|| self.playing(), |(was, _)| was);
            self.scrub = Some((was, t));
            self.preview(ui.ctx(), t);
        }
        if !held && let Some((was, t)) = self.scrub.take() {
            if was {
                self.play(self.inside(t), to);
            } else {
                self.seek(t);
            }
        }
        let at = self.scrub.map_or(self.at, |(_, t)| t);
        let share = ((at - from) / (to - from).max(0.001)).clamp(0.0, 1.0) as f32;
        let x = rect.width().mul_add(share, rect.left());
        let hot = held || response.hovered();
        let bar = Rect::from_center_size(
            rect.center(),
            vec2(rect.width(), if hot { 5.0 } else { 3.0 }),
        );
        track(painter, bar, x, colour::ENEMY, fade);
        if hot {
            painter.circle_filled(
                pos2(x, rect.center().y),
                6.0,
                colour::ENEMY.gamma_multiply(fade),
            );
        }
    }

    fn volume(&mut self, ui: &Ui, painter: &egui::Painter, rect: Rect, id: Id, fade: f32) {
        let response = ui
            .interact(rect, id.with("volume"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, "Volume"));
        if (pressed(ui, &response) || response.clicked())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let volume = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0) * self.top;
            if self.muted || (volume - self.prefs.volume).abs() > f32::EPSILON {
                (self.prefs.volume, self.muted) = (volume, false);
                self.resound = Some(ui.input(|i| i.time) + SETTLED);
                ui.ctx().request_repaint();
            }
        }
        let share = if self.muted {
            0.0
        } else {
            (self.prefs.volume / self.top).clamp(0.0, 1.0)
        };
        let x = rect.width().mul_add(share, rect.left());
        let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
        track(painter, bar, x, colour::TEXT_STRONG, fade);
        let knob = if response.hovered() || response.dragged() {
            6.0
        } else {
            5.0
        };
        painter.circle_filled(
            pos2(x, rect.center().y),
            knob,
            colour::TEXT_STRONG.gamma_multiply(fade),
        );
    }

    fn loop_button(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        (right, y): (f32, f32),
        (id, fade): (Id, f32),
    ) -> f32 {
        let spot = Rect::from_min_max(pos2(right - 28.0, y - 14.0), pos2(right, y + 14.0));
        let looped = if self.prefs.looping {
            "Loop on"
        } else {
            "Loop off"
        };
        // A tooltip could open over the video, which would hide the video, then
        // the controls, and so itself.
        let again = button(ui, spot, id.with("loop"), looped);
        let ink = ink(again.hovered());
        let lit = if self.prefs.looping { 1.0 } else { 0.4 };
        looping(painter, spot, ink.gamma_multiply(fade * lit));
        if again.clicked() {
            self.prefs.looping = !self.prefs.looping;
            self.looped = Some(self.prefs.looping);
            if !self.prefs.looping && self.rest.is_some() {
                // The next pass is already waiting, and this ends it.
                self.stop();
                self.finished = true;
            }
        }
        spot.left() - 4.0
    }

    fn speed_button(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        end: egui::Pos2,
        id: Id,
        fade: f32,
    ) -> f32 {
        let font = Face::Body.at(size::LABEL);
        let name = format!("{}x", self.prefs.speed);
        let wide = speed_wide(painter, self.prefs);
        let spot = Rect::from_min_max(end - vec2(wide, 11.0), end + vec2(0.0, 11.0));
        let speed = button(ui, spot, id.with("speed-button"), &format!("Speed {name}"));
        let ink = if speed.hovered() {
            painter.rect_filled(spot, 4.0, Color32::from_white_alpha(28));
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        };
        painter.text(
            spot.center(),
            Align2::CENTER_CENTER,
            name,
            font,
            ink.gamma_multiply(fade),
        );
        self.speed_menu(&speed, id.with("speed"));
        spot.left()
    }

    fn speed_menu(&mut self, button: &egui::Response, id: Id) {
        let mut picked = None;
        let _menu = egui::Popup::menu(button)
            .id(id)
            .align(egui::RectAlign::TOP_END)
            .gap(6.0)
            .frame(controls::menu_card())
            .show(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (head, _) = ui.allocate_exact_size(vec2(120.0, 22.0), Sense::hover());
                ui.painter().text(
                    head.left_center() + vec2(10.0, 0.0),
                    Align2::LEFT_CENTER,
                    "Playback speed",
                    Face::Body.at(size::MICRO),
                    colour::TEXT_FAINT,
                );
                for speed in SPEEDS {
                    let on = (speed - self.prefs.speed).abs() < f32::EPSILON;
                    if controls::menu_row(ui, &speed_name(speed), on, 120.0).clicked() {
                        picked = Some(speed);
                        ui.close();
                    }
                }
            });
        if let Some(speed) = picked {
            self.prefs.speed = speed;
            if self.playing() {
                self.play(self.at, self.till);
            }
        }
    }
}

fn speed_wide(painter: &egui::Painter, prefs: Prefs) -> f32 {
    let name = format!("{}x", prefs.speed);
    let galley = painter.layout_no_wrap(name, Face::Body.at(size::LABEL), Color32::WHITE);
    galley.size().x + 14.0
}

/// Whether the speed, the speaker and the volume bar each get a place in the
/// `room` left on the bar. The volume goes first and the speed last.
fn fitting(room: f32, speed: f32, reach: f32) -> [bool; 3] {
    let speaker = speed + 8.0 + 30.0;
    [speed, speaker, speaker + reach].map(|wide| wide <= room)
}

fn pressed(ui: &Ui, bar: &egui::Response) -> bool {
    bar.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())
}

fn button(ui: &Ui, rect: Rect, id: Id, label: &str) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_narrow_clip_keeps_the_buttons_that_fit() {
        assert_eq!(super::fitting(300.0, 40.0, 60.0), [true, true, true]);
        assert_eq!(super::fitting(100.0, 40.0, 60.0), [true, true, false]);
        assert_eq!(super::fitting(50.0, 40.0, 60.0), [true, false, false]);
        assert_eq!(super::fitting(20.0, 40.0, 60.0), [false, false, false]);
    }
}
