//! The reads on somebody as chips, in rows by kind.

use egui::{Align2, Rect, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{colour, size, space};

use super::heading;
use crate::board::{self, Side};

pub(super) fn reads(ui: &mut Ui, player: &Player, side: Side) {
    let tags: Vec<(&str, &overseer_core::AutoTag)> = player
        .auto_tags
        .iter()
        .filter_map(|t| Some((t.tag.as_deref()?, t)))
        .collect();
    if tags.is_empty() {
        return;
    }
    heading(ui, "Reads");
    let laid = rows(
        ui.painter(),
        &kinds(&tags),
        2.0f32.mul_add(-space::LG, ui.available_width()),
    );
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), laid.height), Sense::hover());
    let shift = vec2(rect.left() + space::LG, rect.top());
    let painter = ui.painter().clone();
    for y in &laid.rules {
        painter.hline(
            rect.left() + space::LG..=rect.right() - space::LG,
            rect.top() + y,
            egui::Stroke::new(1.0, colour::LINE),
        );
    }
    for (at, kind) in &laid.labels {
        let _label = caps_text(
            &painter,
            *at + shift,
            Align2::LEFT_CENTER,
            kind,
            Face::Display.at(size::MICRO),
            colour::HINT,
        );
    }
    let font = Face::Display.at(size::MICRO + 1.0);
    let mut chips = Vec::with_capacity(laid.chips.len());
    let mut on = None;
    for (chip, tag, whole) in laid.chips {
        let chip = chip.translate(shift);
        if ui
            .interact(chip, ui.id().with(("read", tag)), Sense::hover())
            .hovered()
        {
            board::tip::mark_hovered(ui.ctx(), ui.layer_id(), chip);
            on = Some(chips.len());
        }
        chips.push((chip, whole));
        board::paint::chip_outline(&painter, chip, colour::TEXT_FAINT);
        let _word = caps_text(
            &painter,
            pos2(chip.left() + space::MD - 1.0, chip.center().y),
            Align2::LEFT_CENTER,
            tag,
            font.clone(),
            colour::TEXT,
        );
    }
    let group = ui.id().with("read-card");
    if let Some((chip, whole)) =
        board::tip::lingering(ui.ctx(), group, on).and_then(|i| chips.get(i))
    {
        board::tip::under(ui.ctx(), group, *chip, |ui| {
            board::tip::auto(ui, whole, board::paint::win(side));
        });
    }
}

type Group<'a> = (&'a str, Vec<(&'a str, &'a overseer_core::AutoTag)>);

fn kinds<'a>(tags: &[(&'a str, &'a overseer_core::AutoTag)]) -> Vec<Group<'a>> {
    let mut out: Vec<Group<'a>> = Vec::new();
    for &(tag, whole) in tags {
        let kind = whole.kind.as_deref().unwrap_or("Other");
        match out.last_mut() {
            Some((last, words)) if last.eq_ignore_ascii_case(kind) => words.push((tag, whole)),
            _ => out.push((kind, vec![(tag, whole)])),
        }
    }
    out
}

#[derive(Default)]
struct Laid<'a> {
    chips: Vec<(Rect, &'a str, &'a overseer_core::AutoTag)>,
    labels: Vec<(egui::Pos2, &'a str)>,
    rules: Vec<f32>,
    height: f32,
}

const KIND_COLUMN: f32 = 72.0;

const CHIP_ROW: f32 = 22.0;

fn rows<'a>(painter: &egui::Painter, groups: &[Group<'a>], right: f32) -> Laid<'a> {
    let font = Face::Display.at(size::MICRO + 1.0);
    let mut laid = Laid::default();
    let mut y = 0.0;
    for (at, (kind, words)) in groups.iter().enumerate() {
        if at > 0 {
            laid.rules.push(y + 3.0);
            y += 6.0;
        }
        laid.labels.push((pos2(0.0, y + 11.0), kind));
        let (mut x, mut row) = (KIND_COLUMN, 0.0_f32);
        for &(tag, whole) in words {
            let wide = 2.0f32.mul_add(space::MD, caps_width(painter, tag, font.clone()));
            if x + wide > right && x > KIND_COLUMN {
                x = KIND_COLUMN;
                row += 1.0;
            }
            let top = row.mul_add(CHIP_ROW, y) + 2.0;
            laid.chips.push((
                Rect::from_min_size(pos2(x, top), vec2(wide, 18.0)),
                tag,
                whole,
            ));
            x += wide + space::SM;
        }
        y = (row + 1.0).mul_add(CHIP_ROW, y);
    }
    laid.height = y;
    laid
}
