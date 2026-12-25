//! Their rank, its bar, and the best they have reached.

use egui::{Align2, Rect, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{colour, motion, rank, shape, size, space};

use super::{filled, line, signed};
use crate::board::{self, Side};

const EMBLEM: f32 = 52.0;

pub(super) fn ranks(ui: &mut Ui, player: &Player, side: Side, still: bool) {
    ui.add_space(space::MD);
    let (rect, _response) = ui.allocate_exact_size(
        vec2(ui.available_width(), EMBLEM + space::MD),
        Sense::hover(),
    );
    if ui.is_rect_visible(rect) {
        rank_line(ui, player, rect, side, still);
    }
    rank_bar(ui, player, still);
    // Zero is not a place. The backend sends it for anybody who is not
    // on the leaderboard at all, and "Leaderboard #0" reads as a rank.
    if let Some(place) = player.leaderboard.filter(|p| *p > 0) {
        line(
            ui,
            &format!("Leaderboard #{place}"),
            colour::WARN,
            size::BODY,
        );
    }
    let ranked = player.peak_rank_tier.is_none_or(|tier| tier >= 3);
    let peak = player.peak_rank.as_deref().filter(|_| ranked).map(|peak| {
        player
            .peak_act
            .as_deref()
            .filter(|a| !a.is_empty())
            .map_or_else(
                || format!("Peak {peak}"),
                |act| format!("Peak {peak}, {act}"),
            )
    });
    let last = player
        .previous_rank
        .as_deref()
        .map(|previous| format!("Last act {previous}"));
    let said: Vec<String> = peak.into_iter().chain(last).collect();
    if !said.is_empty() {
        line(ui, &said.join("  \u{b7}  "), colour::TEXT_DIM, size::MICRO);
    }
}

fn rank_line(ui: &Ui, player: &Player, rect: Rect, side: Side, still: bool) {
    let painter = ui.painter().clone();
    let tier = player.rank_tier.unwrap_or(0);
    let emblem = pos2(rect.left() + space::LG + EMBLEM / 2.0, rect.center().y);
    if tier >= 3 {
        board::paint::emblem(
            &painter,
            tier,
            emblem,
            EMBLEM,
            if still { 0.0 } else { 1.0 },
        );
    }
    let x = rect.left() + space::LG + if tier >= 3 { EMBLEM + space::LG } else { 0.0 };
    let Some(name) = player.rank.as_deref().filter(|n| !n.is_empty()) else {
        painter.text(
            pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            "-",
            Face::Heavy.at(24.0),
            colour::TEXT_FAINT,
        );
        return;
    };
    let _tier = caps_text(
        &painter,
        pos2(x, rect.center().y - 12.0),
        Align2::LEFT_CENTER,
        name,
        Face::Heavy.at(24.0),
        if tier >= 3 {
            colour::TEXT_STRONG
        } else {
            colour::TEXT_DIM
        },
    );
    let Some(rr) = board::rr(player) else { return };
    let after = caps_text(
        &painter,
        pos2(x, rect.center().y + 14.0),
        Align2::LEFT_CENTER,
        &rr.to_string(),
        Face::Heavy.at(18.0),
        colour::TEXT_STRONG,
    );
    let after = caps_text(
        &painter,
        pos2(after.right() + space::SM, rect.center().y + 15.0),
        Align2::LEFT_CENTER,
        "RR",
        Face::Display.at(size::LABEL),
        colour::TEXT_FAINT,
    );
    if let Some(delta) = player.rr_earned.filter(|d| *d != 0) {
        let tint = if delta > 0 {
            board::paint::win(side)
        } else {
            colour::TEXT_DIM
        };
        let shown = caps_text(
            &painter,
            pos2(after.right() + space::LG, rect.center().y + 14.0),
            Align2::LEFT_CENTER,
            &format!("{delta:+}"),
            Face::Heavy.at(16.0),
            tint,
        );
        if let Some(actual) = player.rr_actual.filter(|a| *a != delta) {
            let _actual = caps_text(
                &painter,
                pos2(shown.right() + space::MD, rect.center().y + 15.0),
                Align2::LEFT_CENTER,
                &format!("{} actual", signed(actual)),
                Face::Display.at(size::LABEL),
                colour::TEXT_DIM,
            );
        }
    }
}

fn rank_bar(ui: &mut Ui, player: &Player, still: bool) {
    let Some(rr) = board::rr(player) else { return };
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::MD), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let share = ui.ctx().animate_value_with_time(
        egui::Id::new("panel-rr"),
        (rr as f32 / 100.0).clamp(0.0, 1.0),
        if still {
            motion::EFFICIENT
        } else {
            motion::MEASURE
        },
    );
    let track = Rect::from_min_max(
        pos2(rect.left() + space::LG, rect.center().y - 3.0),
        pos2(rect.right() - space::LG, rect.center().y + 3.0),
    );
    let painter = ui.painter();
    painter.add(shape::pip(
        filled(painter, track, share),
        rank(player.rank_tier),
    ));
}
