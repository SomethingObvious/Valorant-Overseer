use egui::{Align2, Rect, Sense, Ui, pos2, vec2};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{self, colour, motion, size, space};

use super::keys::Hint;
use super::{Overseer, Screen, VERSION};
use crate::board::GUTTER;
use crate::panel;
use crate::settings::Quality;

const LAMP_WIDE: f32 = 6.0;

impl Overseer {
    /// What sits at the footer's far right, rightmost first. The light is
    /// green when this is the newest version and yellow when a newer one is
    /// out. A click on the yellow one opens its page, and Never Show Again
    /// beside it stops the daily look.
    fn notices(&self, armed: bool) -> Vec<(String, Hint, egui::Color32, String)> {
        let updates = &self.settings.updates;
        let mut notices = Vec::new();
        if updates.update_light {
            if let Some(newest) = crate::update::newer(updates, VERSION) {
                notices.push((
                    "Update Available".to_owned(),
                    Hint::Release,
                    colour::WARN,
                    format!(
                        "{newest} is out. Click to open its page. Its setup updates this install and keeps your lineups, notes and settings."
                    ),
                ));
                notices.push((
                    if armed {
                        "Click Again to Stop Checking"
                    } else {
                        "Never Show Again"
                    }
                    .to_owned(),
                    Hint::Quiet,
                    colour::TEXT_FAINT,
                    "Stops the daily look for updates. Settings turns it back on.".to_owned(),
                ));
            } else if crate::update::current(updates, VERSION) {
                notices.push((
                    "Up to Date".to_owned(),
                    Hint::Updates,
                    colour::TEXT_FAINT,
                    format!("You have {VERSION}, the newest. Overseer asks GitHub once a day."),
                ));
            }
        }
        if matches!(self.hotkey, Some(Err(_))) {
            notices.push((
                "Overlay Key Unavailable".to_owned(),
                Hint::OverlayKey,
                colour::WARN,
                "Overseer couldn't listen for the overlay's key, so it can't come up in game. Click to see why.".to_owned(),
            ));
        }
        if let Some((file, _)) = self.files.trouble.first() {
            let count = self.files.trouble.len();
            let about: Vec<_> = self
                .files
                .trouble
                .iter()
                .map(|(_, about)| about.as_str())
                .collect();
            notices.push((
                if count == 1 {
                    format!("Couldn't Read {file}")
                } else {
                    format!("Couldn't Read {count} Files")
                },
                Hint::Files,
                colour::WARN,
                format!("{} Click to open the folder.", about.join("\n")),
            ));
        }
        notices
    }

    fn newer(
        &self,
        ui: &Ui,
        (painter, rect): (&egui::Painter, Rect),
        armed: bool,
        clicked: &mut Option<Hint>,
    ) -> f32 {
        let mut right = rect.right() - GUTTER;
        for (text, hint, tint, about) in self.notices(armed) {
            let font = Face::Display.at(size::MICRO);
            let lamp = match hint {
                Hint::Release => Some(colour::WARN),
                Hint::Updates => Some(colour::ALLY),
                _ => None,
            };
            let lead = if lamp.is_some() {
                LAMP_WIDE + space::SM
            } else {
                0.0
            };
            let wide = overseer_ui::text::caps_width(painter, &text, font.clone()) + lead;
            let area = Rect::from_min_max(
                pos2(right - wide - space::SM, rect.top() + 2.0),
                pos2(right + space::SM, rect.bottom()),
            );
            let hit = ui
                .interact(area, ui.id().with(("newer-release", hint)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(&about);
            hit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &text));
            let ink = if hit.hovered() {
                colour::TEXT_STRONG
            } else {
                tint
            };
            if hit.hovered() {
                painter.rect_filled(area, 0, colour::BG_HOVER);
            }
            if hit.clicked() {
                *clicked = Some(hint);
            }
            let drawn = caps_text(
                painter,
                pos2(right, rect.center().y),
                Align2::RIGHT_CENTER,
                &text,
                font,
                ink,
            );
            if let Some(lamp) = lamp {
                let at = pos2(drawn.left() - space::SM - LAMP_WIDE / 2.0, rect.center().y);
                painter.circle_filled(at, LAMP_WIDE / 2.0, lamp);
            }
            right = drawn.left() - lead - space::LG;
        }
        right - space::SM
    }

    fn saying(&self, ctx: &egui::Context) -> bool {
        self.said
            .as_ref()
            .is_some_and(|(_, at, span)| motion::still_up(ctx, *at, *span))
    }

    fn status(&self, ui: &Ui, painter: &egui::Painter, rect: Rect, right: f32) -> f32 {
        let bad = self.feed.unreadable.0;
        let mut right = right;
        let tier = (self.quality() == Quality::Efficient).then_some("Efficient");
        let copied = panel::card::copied(ui.ctx()).map(|name| format!("Copied {name}"));
        let said = self
            .said
            .as_ref()
            .filter(|_| self.saying(ui.ctx()))
            .map(|(words, ..)| words.as_str());
        for (text, tint) in [
            (said, colour::TEXT),
            (copied.as_deref(), colour::ALLY),
            (tier, colour::TEXT_FAINT),
            ((bad > 0).then_some("May Need a Repair"), colour::WARN),
        ] {
            let Some(text) = text.filter(|t| !t.is_empty()) else {
                continue;
            };
            let drawn = caps_text(
                painter,
                pos2(right, rect.center().y),
                Align2::RIGHT_CENTER,
                text,
                Face::Display.at(size::MICRO),
                tint,
            );
            if said == Some(text) {
                let id = ui.id().with("said");
                ui.interact(drawn, id, Sense::hover())
                    .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
                // Read out as it comes up, without being moved to.
                let _live = ui.ctx().accesskit_node_builder(id, |node| {
                    node.set_live(egui::accesskit::Live::Polite);
                });
            }
            if tint == colour::WARN {
                let why = format!(
                    "{} from the backend couldn't be read. If the board stops changing, download Valorant-Overseer-Setup.exe from Overseer's page on GitHub and run it again. {}",
                    panel::count(bad, "update"),
                    self.feed.unreadable.1.as_deref().unwrap_or_default()
                );
                let _why = ui
                    .interact(drawn, ui.id().with("unreadable"), Sense::hover())
                    .on_hover_text(why);
            }
            right = drawn.left() - space::XL;
        }
        right
    }

    fn hints(&self) -> impl Iterator<Item = (&'static str, &'static str, Hint)> + use<'_> {
        [
            ("?", "Help", Hint::Help),
            ("w", "Worth a Look", Hint::Worth),
            ("arrows", "Pick", Hint::Pick),
            ("n", "Note", Hint::Note),
            ("ctrl c", "Copy Name", Hint::Copy),
            ("o", "Overlay", Hint::Overlay),
            ("h", "History", Hint::History),
            ("l", "Lineups", Hint::Lineups),
            (",", "Settings", Hint::Settings),
        ]
        .into_iter()
        .filter(|(_, _, hint)| {
            (self.screen == Screen::Board && !self.board.players.is_empty())
                || !matches!(hint, Hint::Worth | Hint::Pick | Hint::Note | Hint::Copy)
        })
    }

    pub(super) fn footer(&mut self, ui: &mut Ui) -> Option<Hint> {
        let (rect, _response) =
            ui.allocate_exact_size(vec2(ui.available_width(), space::XXL), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return None;
        }
        let painter = ui.painter().clone();
        painter.add(egui::Shape::gradient_rect(
            rect,
            egui::Direction::TopDown,
            [colour::BG_RAISED, colour::BG_INSET],
        ));
        painter.hline(
            rect.x_range(),
            rect.top(),
            (1.0, colour::VOID.gamma_multiply(0.6)),
        );
        painter.hline(
            rect.x_range(),
            rect.top() + 1.0,
            (1.0, colour::TEXT_STRONG.gamma_multiply(0.08)),
        );

        let mut clicked = None;
        let armed = crate::controls::is_armed(ui.ctx(), &mut self.quieting);
        // In a narrow window there is only room for one or the other.
        let right = if self.saying(ui.ctx()) {
            rect.right() - GUTTER
        } else {
            self.newer(ui, (&painter, rect), armed, &mut clicked)
        };
        let right = self.status(ui, &painter, rect, right);

        let mut x = rect.left() + GUTTER;
        for (key, what, hint) in self.hints() {
            let font = Face::Display.at(size::MICRO);
            let wide = overseer_ui::widgets::keycap_width(&painter, key)
                + space::SM
                + overseer_ui::text::caps_width(&painter, what, font.clone());
            if x + wide > right {
                break;
            }
            let area = Rect::from_min_max(
                pos2(x - space::SM, rect.top() + 2.0),
                pos2(x + wide + space::SM, rect.bottom()),
            );
            let hit = ui
                .interact(area, ui.id().with(("hint", key)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            hit.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{what}, {key}"))
            });
            if hit.hovered() {
                painter.rect_filled(area, 0, colour::BG_HOVER);
            }
            if hit.clicked() {
                clicked = Some(hint);
            }
            x = overseer_ui::widgets::keycap(&painter, pos2(x, rect.center().y), key).right()
                + space::SM;
            let after = caps_text(
                &painter,
                pos2(x, rect.center().y),
                Align2::LEFT_CENTER,
                what,
                font,
                if hit.hovered() {
                    colour::TEXT_STRONG
                } else {
                    colour::TEXT_FAINT
                },
            );
            x = after.right() + space::XL;
        }
        clicked
    }
}
