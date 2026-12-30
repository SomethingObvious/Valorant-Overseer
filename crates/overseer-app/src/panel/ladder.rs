//! Figures measured against peers, a row each on one shared scale.

use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps, caps_text};
use overseer_ui::{colour, size, space};

use super::tendencies::{figure_words, said};

fn along(track: Rect, pct: f32) -> f32 {
    pct.clamp(0.0, 1.0).mul_add(track.width(), track.left())
}

fn rail(painter: &egui::Painter, track: Rect) {
    painter.rect_filled(track, 0, colour::BG_INSET);
    for (quarter, tint) in [
        (0.25, colour::LINE),
        (0.5, colour::EDGE),
        (0.75, colour::LINE),
    ] {
        let x = along(track, quarter);
        painter.vline(x, track.y_range().expand(2.0), (1.0, tint));
    }
}

/// Every figure measured against peers on one shared scale, a row each,
/// so the ones far from the middle stand out at a glance. The figures
/// behind each are on hover.
pub(super) fn figure_ladder(ui: &mut Ui, rows: &[&overseer_core::BriefLine]) {
    let width = ui.available_width();
    let left = ui.max_rect().left() + space::LG;
    let right = ui.max_rect().right() - space::LG;
    let words_end = (right - left).mul_add(0.56, left);
    let number = 36.0;
    let track_x = (words_end + space::MD)..=(right - number - space::SM);
    let (head, _response) = ui.allocate_exact_size(vec2(width, space::LG), Sense::hover());
    if ui.is_rect_visible(head) {
        let painter = ui.painter();
        let font = Face::Display.at(size::MICRO);
        let ends = [
            (*track_x.start(), Align2::LEFT_CENTER, "Lower"),
            (*track_x.end(), Align2::RIGHT_CENTER, "Higher"),
        ];
        for (x, align, word) in ends {
            let _drawn = caps_text(
                painter,
                pos2(x, head.center().y),
                align,
                word,
                font.clone(),
                colour::TEXT_FAINT,
            );
        }
    }
    // Every bar gets the same row height so positional, style, and tendency
    // rows line up on an even rhythm instead of crowding rows without figures.
    let tall = space::XL + size::MICRO + space::MD;
    for row in rows {
        let figured = row.pct.is_some() && (row.low.is_some() || row.own.is_some());
        let (rect, response) = ui.allocate_exact_size(vec2(width, tall), Sense::hover());
        let y = rect.top() + space::XL / 2.0;
        let tint = if row.flag {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        };
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            if response.hovered() {
                painter.rect_filled(rect.shrink2(vec2(space::SM, 0.0)), 0, colour::BG_HOVER);
            }
            let job = one_line(
                figure_words(row),
                Face::Display.at(size::LABEL),
                tint,
                words_end - left,
            );
            let galley = painter.layout_job(job);
            painter.galley(pos2(left, y - galley.size().y / 2.0), galley, tint);
            if let Some(pct) = row.pct {
                let track = Rect::from_x_y_ranges(track_x.clone(), (y - 1.0)..=(y + 1.0));
                rail(painter, track);
                let at = pos2(along(track, pct), y);
                if row.flag {
                    painter.circle_filled(at, 4.5, colour::TEXT_STRONG);
                } else {
                    painter.circle_stroke(at, 3.5, (1.5, colour::TEXT_DIM));
                }
                let _place = painter.text(
                    pos2(right, y),
                    Align2::RIGHT_CENTER,
                    ordinal(pct),
                    Face::Heavy.at(size::MICRO + 1.0),
                    tint,
                );
                if figured {
                    ladder_figures(painter, row, track, at.x, tint);
                }
            }
        }
        if let Some(evidence) = said(row.evidence.as_deref()) {
            let _shown = response.on_hover_text(evidence);
        }
    }
}

/// Under a ladder row's rail: the figure at each end, and their own figure
/// under their mark. An end that their figure would touch is left out.
fn ladder_figures(
    painter: &egui::Painter,
    row: &overseer_core::BriefLine,
    track: Rect,
    mark: f32,
    tint: Color32,
) {
    let top = track.bottom() + space::SM;
    let font = Face::Number.at(size::MICRO);
    let own = row.own.as_deref().map(|own| {
        let galley = painter.layout_no_wrap(own.to_owned(), font.clone(), tint);
        let half = galley.size().x / 2.0;
        let x = mark.clamp(
            track.left() + half,
            (track.right() - half).max(track.left() + half),
        );
        let drawn = Rect::from_min_size(pos2(x - half, top), galley.size());
        painter.galley(drawn.min, galley, tint);
        drawn.expand2(vec2(space::SM, 0.0))
    });
    let ends = [
        (row.low.as_deref(), track.left(), Align2::LEFT_TOP),
        (row.high.as_deref(), track.right(), Align2::RIGHT_TOP),
    ];
    for (said, x, align) in ends {
        let Some(said) = said else { continue };
        let galley = painter.layout_no_wrap(said.to_owned(), font.clone(), colour::TEXT_FAINT);
        let drawn = align.anchor_size(pos2(x, top), galley.size());
        if own.is_some_and(|own| own.intersects(drawn)) {
            continue;
        }
        painter.galley(drawn.min, galley, colour::TEXT_FAINT);
    }
}

fn one_line(text: &str, font: egui::FontId, tint: Color32, width: f32) -> egui::text::LayoutJob {
    let mut job = caps(text, font, tint);
    job.wrap.max_width = width.max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job
}

/// 86th, 81st, 12th: the share of peers below them as an ordinal.
pub(crate) fn ordinal(pct: f32) -> String {
    let n = format!("{:.0}", pct.clamp(0.01, 0.99) * 100.0);
    let suffix = if ["11", "12", "13"].iter().any(|teen| n.ends_with(teen)) {
        "th"
    } else if n.ends_with('1') {
        "st"
    } else if n.ends_with('2') {
        "nd"
    } else if n.ends_with('3') {
        "rd"
    } else {
        "th"
    };
    format!("{n}{suffix}")
}

#[cfg(test)]
mod tests {
    use egui::vec2;
    use overseer_core::BriefLine;

    #[test]
    fn against_peers_bars_use_equal_spacing_for_every_row() {
        let rows = [
            BriefLine {
                headline: Some("Opening kill/death on defense".to_owned()),
                pct: Some(0.20),
                low: Some("4.1%".to_owned()),
                own: Some("10.0%".to_owned()),
                high: Some("28.4%".to_owned()),
                ..BriefLine::default()
            },
            BriefLine {
                headline: Some("Pace score".to_owned()),
                pct: Some(0.45),
                ..BriefLine::default()
            },
            BriefLine {
                headline: Some("Rounds with Bulldog".to_owned()),
                pct: Some(0.03),
                low: Some("0.1%".to_owned()),
                own: Some("0.2%".to_owned()),
                high: Some("12.6%".to_owned()),
                ..BriefLine::default()
            },
        ];
        let refs: Vec<&BriefLine> = rows.iter().collect();
        let ctx = egui::Context::default();
        overseer_ui::fonts::install_fonts(&ctx);
        ctx.set_style_of(egui::Theme::Dark, overseer_ui::style());
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(420.0, 220.0),
            )),
            ..Default::default()
        };
        let mut height_all = 0.0;
        let mut height_unfigured = 0.0;
        let mut out1 = ctx.run_ui(input(), |ui| {
            let before = ui.cursor().top();
            super::figure_ladder(ui, &refs);
            height_all = ui.cursor().top() - before;
        });
        out1.textures_delta.clear();
        let same_count_unfigured = [
            BriefLine {
                headline: Some("A".to_owned()),
                pct: Some(0.5),
                ..BriefLine::default()
            },
            BriefLine {
                headline: Some("B".to_owned()),
                pct: Some(0.5),
                ..BriefLine::default()
            },
            BriefLine {
                headline: Some("C".to_owned()),
                pct: Some(0.5),
                ..BriefLine::default()
            },
        ];
        let unfig_refs: Vec<&BriefLine> = same_count_unfigured.iter().collect();
        let mut out2 = ctx.run_ui(input(), |ui| {
            let before = ui.cursor().top();
            super::figure_ladder(ui, &unfig_refs);
            height_unfigured = ui.cursor().top() - before;
        });
        out2.textures_delta.clear();
        assert!(
            (height_all - height_unfigured).abs() < 0.5,
            "mixed rows ({height_all}) and plain rows ({height_unfigured}) must use identical row height"
        );
    }
}
