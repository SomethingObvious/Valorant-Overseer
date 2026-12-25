//! The shield to buy, and what each is worth.

use egui::{Align2, Rect, Sense, Ui, Vec2, pos2, vec2};
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps, caps_text};
use overseer_ui::{colour, motion, size, space};

use super::tendencies::{evidence, said};
use super::{filled, heading, line};

const SHIELD_MARK: Vec2 = vec2(20.0, 24.0);

/// The shield to buy, told apart by shape since the one colour says which:
/// light is an outline, heavy is solid, and regen is solid with a chevron for
/// the refill.
fn shield_mark(painter: &egui::Painter, rect: Rect, name: &str) {
    let at = |x: f32, y: f32| {
        pos2(
            rect.width().mul_add(x, rect.left()),
            rect.height().mul_add(y, rect.top()),
        )
    };
    let outline = vec![
        at(0.5, 0.0),
        at(1.0, 0.12),
        at(1.0, 0.52),
        at(0.5, 1.0),
        at(0.0, 0.52),
        at(0.0, 0.12),
    ];
    if name == "light" {
        painter.add(egui::Shape::closed_line(
            outline,
            egui::Stroke::new(2.0, colour::WARN),
        ));
        return;
    }
    painter.add(egui::Shape::convex_polygon(
        outline,
        colour::WARN,
        egui::Stroke::NONE,
    ));
    if name == "regen" {
        painter.add(egui::Shape::line(
            vec![at(0.28, 0.58), at(0.5, 0.36), at(0.72, 0.58)],
            egui::Stroke::new(2.5, colour::VOID),
        ));
    }
}

const SHIELD_LABEL: f32 = 64.0;
const SHIELD_FIGURE: f32 = 40.0;

/// How long the plate glows after the pick changes, in seconds.
const SHIELD_FLASH: f64 = 1.6;

/// The pick on a tinted plate, glowing brighter for a moment when it has
/// just changed (`flash` runs from 1 down to 0).
fn shield_headline(ui: &mut Ui, words: &str, pick: &str, flash: f32) {
    let width = ui.available_width();
    let text_x = space::LG + space::MD + SHIELD_MARK.x + space::MD;
    let mut job = caps(words, Face::Display.at(size::BODY), colour::TEXT_STRONG);
    job.wrap.max_width = width - text_x - space::LG - space::MD;
    let galley = ui.painter().layout_job(job);
    let high = galley.size().y.max(SHIELD_MARK.y);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(width, 2.0f32.mul_add(space::MD, high)), Sense::hover());
    ui.add_space(space::SM);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let plate = Rect::from_min_max(
            pos2(rect.left() + space::LG, rect.top()),
            pos2(rect.right() - space::LG, rect.bottom()),
        );
        painter.rect_filled(
            plate,
            0,
            colour::WARN.gamma_multiply(0.30f32.mul_add(flash, 0.10)),
        );
        painter.rect_filled(
            Rect::from_min_size(plate.min, vec2(3.0, plate.height())),
            0,
            colour::WARN,
        );
        if matches!(pick, "light" | "regen" | "heavy") {
            let grown = SHIELD_MARK * 0.2f32.mul_add(flash, 1.0);
            let mark = Rect::from_center_size(
                pos2(
                    plate.left() + space::MD + SHIELD_MARK.x / 2.0,
                    rect.center().y,
                ),
                grown,
            );
            shield_mark(painter, mark, pick);
        }
        painter.galley(
            pos2(
                rect.left() + text_x,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            colour::TEXT_STRONG,
        );
    }
}

fn shield_bar(
    ui: &mut Ui,
    worth: &overseer_core::ShieldWorth,
    chosen: bool,
    most: f32,
    id: egui::Id,
    still: bool,
) {
    let width = ui.available_width();
    let (rect, _response) = ui.allocate_exact_size(vec2(width, space::ROW_TIGHT), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let left = rect.left() + space::LG;
    let right = rect.right() - space::LG;
    let _label = caps_text(
        painter,
        pos2(left, rect.center().y),
        Align2::LEFT_CENTER,
        &worth.name,
        Face::Display.at(size::MICRO),
        if chosen {
            colour::TEXT_STRONG
        } else {
            colour::TEXT_FAINT
        },
    );
    painter.text(
        pos2(right, rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{:.1}", worth.rounds),
        Face::Number.at(size::LABEL),
        if chosen {
            colour::TEXT_STRONG
        } else {
            colour::TEXT_DIM
        },
    );
    let track = Rect::from_min_max(
        pos2(left + SHIELD_LABEL, rect.center().y - 4.0),
        pos2(right - SHIELD_FIGURE, rect.center().y + 4.0),
    );
    let share = ui.ctx().animate_value_with_time(
        id,
        (worth.rounds / most).clamp(0.0, 1.0),
        if still {
            motion::EFFICIENT
        } else {
            motion::MEASURE
        },
    );
    let tint = if chosen {
        colour::WARN
    } else {
        colour::TEXT_DIM
    };
    painter.rect_filled(filled(painter, track, share), 0, tint);
}

/// Apart for each match, as the last pick of one isn't the first of the next.
pub(super) fn shield_id(match_id: Option<&str>, puuid: Option<&str>) -> egui::Id {
    egui::Id::new(("shield-pick", match_id, puuid))
}

/// When this player's pick last changed. The first sight of a card isn't a change.
fn pick_changed(ctx: &egui::Context, id: egui::Id, seen: String) -> f64 {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| match d.get_temp::<(String, f64)>(id) {
        Some((before, at)) if before == seen => at,
        before => {
            let at = if before.is_some() {
                now
            } else {
                f64::NEG_INFINITY
            };
            d.insert_temp(id, (seen, at));
            at
        }
    })
}

pub(super) fn shield_advice(
    ui: &mut Ui,
    advice: &overseer_core::ShieldAdvice,
    id: egui::Id,
    still: bool,
) {
    heading(ui, "Shields");
    let pick = advice.pick.as_deref().unwrap_or("");
    let words = advice.headline.as_deref().unwrap_or("");
    let now = ui.input(|i| i.time);
    let changed = pick_changed(ui.ctx(), id, format!("{pick}|{words}"));
    let flash = if still {
        0.0
    } else {
        (1.0 - (now - changed) / SHIELD_FLASH).clamp(0.0, 1.0) as f32
    };
    if flash > 0.0 {
        ui.ctx().request_repaint();
    }
    if !words.is_empty() {
        shield_headline(ui, words, pick, flash);
    }
    if !advice.worth.is_empty() {
        let most = advice.worth.iter().map(|w| w.rounds).fold(1.0f32, f32::max);
        for worth in &advice.worth {
            shield_bar(
                ui,
                worth,
                worth.name == pick,
                most,
                id.with(worth.name.as_str()),
                still,
            );
        }
        line(
            ui,
            "Rounds won per 10 games, after what each costs",
            colour::TEXT_FAINT,
            size::MICRO,
        );
        ui.add_space(space::MD);
    }
    if let Some(why) = said(advice.suggest.as_deref()) {
        line(ui, why, colour::TEXT, size::LABEL);
    }
    evidence(ui, advice.evidence.as_deref());
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_first_pick_of_a_new_match_is_not_a_change() {
        let ctx = egui::Context::default();
        let seen = |of: &str, pick: &str| {
            super::pick_changed(
                &ctx,
                super::shield_id(Some(of), Some("me")),
                pick.to_owned(),
            )
        };
        assert!(seen("m1", "Heavy").is_infinite());
        assert!(
            seen("m1", "Light").is_finite(),
            "a change in the same match"
        );
        assert!(seen("m2", "Heavy").is_infinite());
    }
}
