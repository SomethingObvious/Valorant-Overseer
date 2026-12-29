//! What is known about how somebody plays.

use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{art, colour, motion, size, space};

use super::bell::{BELL_SPAN, Bell, NORMAL_SHAPE, bell};
use super::ladder::figure_ladder;
use super::{caps_line, heading, line, subheading, toggle};
use crate::settings::TendencySettings;

pub(super) fn brief(ui: &mut Ui, player: &Player, shown: &TendencySettings) {
    let Some(read) = player.tendencies.as_ref() else {
        return;
    };
    if shown.hides_all() {
        return;
    }
    heading(ui, read.title.as_deref().unwrap_or("Tendencies"));
    let tag = read.tag.as_ref().filter(|_| shown.shows("pace"));
    let habits = shown.pick_habits(&read.habits);
    let main = read.main.as_ref().filter(|_| shown.shows("main"));
    let buy = read.buy.as_ref().filter(|_| shown.shows("buy"));
    let style = read.style.as_ref().filter(|_| shown.shows("separation"));
    let has_any =
        tag.is_some() || !habits.is_empty() || main.is_some() || buy.is_some() || style.is_some();
    let empty =
        said(read.empty.as_deref()).or_else(|| (!has_any).then_some("No matching tendencies."));
    let ready = has_any;
    let id = ui.id().with((
        "tendencies-in",
        player.puuid.as_deref().unwrap_or(""),
        ready,
    ));
    motion::glide(ui, id, 0.0, motion::RISE * 0.6, |ui| {
        if let Some(tag) = tag {
            habit(ui, tag, size::TITLE);
            ui.add_space(space::MD);
        }
        for found in habits {
            habit(ui, found, size::BODY);
            if let Some(suggest) = said(found.suggest.as_deref()) {
                line(ui, suggest, colour::TEXT, size::LABEL);
            }
            ui.add_space(space::MD);
        }
        if let Some(main) = main {
            finding(ui, main, colour::TEXT_STRONG, size::BODY);
        }
        if let Some(found) = buy {
            super::tendencies::buy(ui, found);
        }
        if let Some(style) = style {
            finding(ui, style, colour::TEXT, size::LABEL);
        }
        if let Some(empty) = empty {
            line(ui, empty, colour::TEXT_DIM, size::LABEL);
        }
    });
    if !player.brief.is_empty() {
        let id = ui
            .id()
            .with(("all-figures", player.puuid.as_deref().unwrap_or("")));
        if toggle(ui, id, "All Figures", player.brief.len()) {
            all_figures(ui, &player.brief);
        }
    }
    if let Some(footer) = read.footer.as_deref() {
        line(ui, footer, colour::TEXT_FAINT, size::MICRO);
    }
}

fn habit(ui: &mut Ui, found: &overseer_core::TendencyFinding, points: f32) {
    if let Some(words) = said(found.headline.as_deref()) {
        caps_line(ui, words, Face::Display.at(points), colour::TEXT_STRONG);
    }
    placed(ui, found);
}

fn buy(ui: &mut Ui, found: &overseer_core::TendencyBuy) {
    if let Some(label) = found.label.as_deref() {
        subheading(ui, label, colour::TEXT_DIM);
    }
    if found.items.is_empty() {
        if let Some(guns) = found.guns.as_deref() {
            line(ui, guns, colour::TEXT_STRONG, size::BODY);
        }
    } else {
        gun_row(ui, &found.items);
    }
    if let Some(armor) = found.armor.as_deref() {
        line(ui, armor, colour::TEXT, size::LABEL);
    }
    ui.add_space(space::SM);
}

/// Words the backend sent, unless there are none in them.
pub(super) fn said(words: Option<&str>) -> Option<&str> {
    words.filter(|s| !s.is_empty())
}

pub(super) fn evidence(ui: &mut Ui, words: Option<&str>) {
    if let Some(words) = said(words) {
        line(ui, &held(words), colour::TEXT_DIM, size::MICRO);
    }
}

/// Evidence with each short figure kept on one row, so "18 games" never
/// splits and the dot stays with what it follows. A long phrase can still
/// wrap between its words.
fn held(text: &str) -> String {
    text.split(" · ")
        .map(|part| {
            if part.chars().count() <= 20 {
                part.replace(' ', "\u{a0}")
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\u{a0}· ")
}

fn all_figures(ui: &mut Ui, lines: &[overseer_core::BriefLine]) {
    const GROUPS: [&str; 3] = ["Against Peers", "Buys", "On Record"];
    let group = |line: &overseer_core::BriefLine| match line.kind.as_deref() {
        Some("tendency" | "positional" | "style") => 0,
        Some("buy" | "forecast") => 1,
        _ => 2,
    };
    for (at, name) in GROUPS.iter().enumerate() {
        let rows: Vec<&overseer_core::BriefLine> =
            lines.iter().filter(|l| group(l) == at).collect();
        if rows.is_empty() {
            continue;
        }
        subheading(ui, name, colour::TEXT_FAINT);
        if at == 0 {
            figure_ladder(ui, &rows);
            continue;
        }
        for row in rows {
            let tint = if row.flag {
                colour::TEXT_STRONG
            } else {
                colour::TEXT
            };
            caps_line(ui, figure_words(row), Face::Display.at(size::LABEL), tint);
            if let Some(evidence) = said(row.evidence.as_deref()) {
                caps_line(
                    ui,
                    &held(evidence),
                    Face::Display.at(size::MICRO),
                    colour::TEXT_DIM,
                );
            }
        }
    }
}

pub(super) fn figure_words(row: &overseer_core::BriefLine) -> &str {
    // A read near the average comes with an empty headline.
    said(row.headline.as_deref())
        .or(row.text.as_deref())
        .unwrap_or("")
}

fn placed(ui: &mut Ui, found: &overseer_core::TendencyFinding) {
    if let Some(pos) = found.pos {
        let (shape, lo, hi): (&[f32], f32, f32) = if found.curve.is_empty() {
            (NORMAL_SHAPE.as_slice(), -BELL_SPAN, BELL_SPAN)
        } else {
            (
                found.curve.as_slice(),
                found.lo.unwrap_or(-BELL_SPAN),
                found.hi.unwrap_or(BELL_SPAN),
            )
        };
        let at_mark: Vec<&str> = [found.own.as_deref(), found.share.as_deref()]
            .into_iter()
            .filter_map(said)
            .collect();
        bell(
            ui,
            &Bell {
                shape,
                lo,
                hi,
                pos,
                at_mark: &at_mark.join(" · "),
                at_middle: found.peers.as_deref().unwrap_or(""),
                low_figure: found.low.as_deref().unwrap_or(""),
                high_figure: found.high.as_deref().unwrap_or(""),
                left_word: found.left.as_deref().unwrap_or(""),
                right_word: found.right.as_deref().unwrap_or(""),
                named: found.headline.as_deref().unwrap_or(""),
            },
        );
    }
    evidence(ui, found.evidence.as_deref());
}

/// How tall a gun's picture is drawn in a buy block's row, and the room
/// under it for its figure and name.
const GUN_H: f32 = 32.0;
const GUN_WORDS: f32 = space::SM + size::TITLE + space::SM + size::MICRO;

/// The guns of a buy block side by side: each one's picture, its odds or
/// count in the panel's numerals under it, and its name in caps.
fn gun_row(ui: &mut Ui, items: &[overseer_core::TendencyGun]) {
    let width = ui.available_width();
    let inner = 2.0f32.mul_add(-space::LG, width);
    let cell = inner / items.len().max(1) as f32;
    let art_h = if items
        .iter()
        .any(|gun| art::weapon(ui.ctx(), gun.name.as_deref().unwrap_or(""), cell).is_some())
    {
        GUN_H
    } else {
        0.0
    };
    let (rect, _response) =
        ui.allocate_exact_size(vec2(width, art_h + GUN_WORDS + space::SM), Sense::hover());
    if !ui.is_rect_visible(rect) || items.is_empty() {
        return;
    }
    let painter = ui.painter();
    for (i, gun) in items.iter().enumerate() {
        let name = gun.name.as_deref().unwrap_or("");
        let left = (i as f32).mul_add(cell, rect.left() + space::LG);
        let slot = Rect::from_min_size(
            pos2(left + space::SM, rect.top()),
            vec2(2.0f32.mul_add(-space::SM, cell), GUN_H),
        );
        if let Some(texture) = art::weapon(ui.ctx(), name, cell) {
            let size = texture.size_vec2();
            let scale = (slot.width() / size.x.max(1.0)).min(slot.height() / size.y.max(1.0));
            let drawn = Rect::from_center_size(slot.center(), size * scale);
            painter.image(
                texture.id(),
                drawn,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let centre = left + cell / 2.0;
        painter.text(
            pos2(centre, rect.top() + art_h + space::SM),
            Align2::CENTER_TOP,
            gun.value.as_deref().unwrap_or(""),
            Face::Heavy.at(size::TITLE),
            colour::TEXT_STRONG,
        );
        let _name = caps_text(
            painter,
            pos2(
                centre,
                rect.top() + art_h + space::SM + size::TITLE + space::SM,
            ),
            Align2::CENTER_TOP,
            name,
            Face::Display.at(size::MICRO),
            colour::TEXT_FAINT,
        );
    }
}

fn finding(ui: &mut Ui, found: &overseer_core::TendencyFinding, tint: Color32, points: f32) {
    if let Some(words) = said(found.headline.as_deref()) {
        caps_line(ui, words, Face::Display.at(points), tint);
    }
    evidence(ui, found.evidence.as_deref());
    if let Some(suggest) = said(found.suggest.as_deref()) {
        line(ui, suggest, colour::TEXT, size::LABEL);
    }
    ui.add_space(space::SM);
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_read_with_an_empty_headline_says_its_text() {
        let row = overseer_core::BriefLine {
            headline: Some(String::new()),
            text: Some("Average".to_owned()),
            ..Default::default()
        };
        assert_eq!(super::figure_words(&row), "Average");
    }
}
