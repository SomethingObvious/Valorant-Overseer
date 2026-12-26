//! The card at the top with their name on it, and why they are flagged.

use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_at, caps_text, caps_width};
use overseer_ui::{art, colour, hex, motion, shape, size, space};

use super::VALUE_X;
use crate::board;

const CARD: f32 = 120.0;

fn riot_id(player: &Player) -> Option<&str> {
    player.name.as_deref().filter(|n| n.contains('#'))
}

fn copies(ui: &Ui, response: egui::Response, player: &Player) {
    let Some(name) = riot_id(player) else {
        return;
    };
    crate::controls::named(&response, &format!("Copy {name}"));
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Copy their Riot ID");
    if response.clicked() {
        copy(ui.ctx(), name.to_owned());
    }
}

pub(super) fn card(ui: &mut Ui, player: &Player) {
    // Only a Riot ID can be copied, and without one it isn't a stop for Tab.
    let sense = if riot_id(player).is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), CARD), sense);
    copies(ui, response, player);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let card = Rect::from_min_max(
        pos2(rect.left() + space::LG, rect.top()),
        pos2(rect.right() - space::LG, rect.bottom()),
    );
    let painter = ui.painter().clone();
    let tint = hex(player.agent_color.as_deref()).unwrap_or(colour::BG_INSET);
    painter.rect_filled(card, 0, shape::blend(tint, colour::BG, 0.55));
    let named = player.agent.as_deref().unwrap_or("");
    let face = art::card(ui.ctx(), named).or_else(|| art::killfeed(ui.ctx(), named, card.width()));
    if let Some(face) = face {
        let texture = face.size_vec2();
        let shown = (card.height() / card.width()) * (texture.x / texture.y.max(1.0));
        let mut mesh = egui::Mesh::with_texture(face.id());
        mesh.add_rect_with_uv(
            card,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, shown.clamp(0.0, 1.0))),
            Color32::WHITE,
        );
        painter.add(egui::Shape::mesh(mesh));
    } else if let Some(banner) = board::paint::banner(ui.ctx(), player) {
        let texture = banner.size_vec2();
        let shown = (card.width() / card.height()) / (texture.x / texture.y.max(1.0));
        let (left, right) = if shown < 1.0 {
            (0.5 - shown / 2.0, 0.5 + shown / 2.0)
        } else {
            (0.0, 1.0)
        };
        let mut mesh = egui::Mesh::with_texture(banner.id());
        mesh.add_rect_with_uv(
            card,
            Rect::from_min_max(pos2(left, 0.0), pos2(right, 1.0)),
            Color32::from_gray(170),
        );
        painter.add(egui::Shape::mesh(mesh));
    }
    let mut shade = egui::Mesh::default();
    let dark = colour::BG.gamma_multiply_u8(235);
    for (x, y, colour) in [
        (
            card.left(),
            card.height().mul_add(0.35, card.top()),
            Color32::TRANSPARENT,
        ),
        (
            card.right(),
            card.height().mul_add(0.35, card.top()),
            Color32::TRANSPARENT,
        ),
        (card.right(), card.bottom(), dark),
        (card.left(), card.bottom(), dark),
    ] {
        shade.colored_vertex(pos2(x, y), colour);
    }
    shade.add_triangle(0, 1, 2);
    shade.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(shade));
    if player.smurf {
        painter.rect_filled(
            Rect::from_min_size(card.min, vec2(4.0, card.height())),
            0,
            colour::WARN,
        );
    }
    card_words(&painter, card, player);
}

fn card_words(painter: &egui::Painter, card: Rect, player: &Player) {
    let (name, tag, _standing_in) = board::shown_name(player);
    let room = 2.0f32.mul_add(-space::LG, card.width());
    let font = Face::Heavy.at(size::HERO);
    let drawn = caps_text(
        painter,
        pos2(card.left() + space::LG, card.bottom() - 34.0),
        Align2::LEFT_CENTER,
        &board::fit(painter, name, &font, room),
        font,
        colour::TEXT_STRONG,
    );
    if player.hidden.name {
        let _hidden = caps_text(
            painter,
            pos2(drawn.right() + space::MD, card.bottom() - 32.0),
            Align2::LEFT_CENTER,
            "Hidden",
            Face::Display.at(size::LABEL),
            colour::TEXT_FAINT,
        );
    }
    let mut about: Vec<String> = Vec::new();
    if !tag.is_empty() {
        about.push(format!("#{tag}"));
    }
    match player.level.filter(|&l| l > 0) {
        Some(level) if player.hidden.level => about.push(format!("Hidden level {level}")),
        Some(level) => about.push(format!("Level {level}")),
        None if player.hidden.level => about.push("Level hidden".to_owned()),
        None => {}
    }
    about.extend(board::agent_beside(player).map(ToOwned::to_owned));
    about.extend(player.role.iter().cloned());
    let font = Face::Number.at(size::BODY);
    let mut said = about.join("  \u{b7}  ");
    while about.len() > 1 && caps_width(painter, &said, font.clone()) > room {
        about.pop();
        said = about.join("  \u{b7}  ");
    }
    let _line = caps_text(
        painter,
        pos2(card.left() + space::LG, card.bottom() - 13.0),
        Align2::LEFT_CENTER,
        &board::fit(painter, &said, &font, room),
        font,
        colour::TEXT,
    );
    if let Some(title) = player.title.as_deref() {
        let width = caps_width(painter, title, Face::Display.at(size::LABEL));
        let chip = Rect::from_min_size(
            pos2(
                card.right() - space::MD - width - space::XL,
                card.top() + space::MD,
            ),
            vec2(width + space::XL, 20.0),
        );
        painter.add(board::paint::slant(
            chip,
            true,
            false,
            colour::BG.gamma_multiply(0.85),
        ));
        let _title = caps_text(
            painter,
            pos2(chip.center().x + 2.0, chip.center().y),
            Align2::CENTER_CENTER,
            title,
            Face::Display.at(size::LABEL),
            colour::TEXT_STRONG,
        );
    }
}

pub(super) fn verdict(ui: &mut Ui, player: &Player) {
    ui.add_space(space::MD);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let band = Rect::from_min_max(
            pos2(rect.left() + space::LG, rect.top()),
            pos2(rect.right() - space::LG, rect.bottom()),
        );
        let solid = player.smurf;
        let painter = ui.painter();
        painter.add(board::paint::slant(
            band,
            false,
            true,
            if solid {
                colour::WARN
            } else {
                colour::WARN.gamma_multiply(0.18)
            },
        ));
        let _drawn = caps_text(
            painter,
            pos2(band.left() + space::LG, band.center().y),
            Align2::LEFT_CENTER,
            if solid {
                "Worth a Look"
            } else {
                "Not Enough to Flag"
            },
            Face::Heavy.at(size::TITLE),
            if solid { colour::BG } else { colour::WARN },
        );
    }
    ui.add_space(space::SM);
    if player.smurf_evidence.is_empty() {
        for reason in &player.smurf_reasons {
            reason_line(ui, reason);
        }
    } else {
        evidence(ui, &player.smurf_evidence);
    }
}

fn evidence(ui: &mut Ui, rows: &[overseer_core::Evidence]) {
    let label_font = Face::Display.at(size::LABEL);
    let spine = rows
        .iter()
        .map(|row| caps_width(ui.painter(), &row.label, label_font.clone()))
        .fold(VALUE_X, |widest, w| widest.max(w + space::LG));
    for row in rows {
        let (rect, _response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let painter = ui.painter();
        caps_at(
            painter,
            pos2(rect.left() + space::LG, rect.center().y),
            Align2::LEFT_CENTER,
            &row.label,
            label_font.clone(),
            colour::TEXT_DIM,
        );
        let value = caps_text(
            painter,
            pos2(rect.left() + space::LG + spine, rect.center().y),
            Align2::LEFT_CENTER,
            &row.value,
            Face::Heavy.at(size::TITLE),
            colour::WARN,
        );
        // In the card's own caps, so "over 18 games" sits with the number
        // the way "Level 28" sits on the card, not as a sentence beside it.
        if let Some(note) = row.note.as_deref() {
            caps_at(
                painter,
                pos2(value.right() + space::MD, rect.center().y + 1.0),
                Align2::LEFT_CENTER,
                note,
                Face::Display.at(size::LABEL),
                colour::TEXT_DIM,
            );
        }
    }
}

fn reason_line(ui: &mut Ui, reason: &str) {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = 2.0f32.mul_add(-space::LG, ui.available_width());
    for (run, numeric) in board::paint::split_numbers(reason) {
        job.append(
            run,
            0.0,
            egui::TextFormat::simple(
                Face::Body.at(size::BODY),
                if numeric {
                    colour::WARN
                } else {
                    colour::TEXT_STRONG
                },
            ),
        );
    }
    let galley = ui.painter().layout_job(job);
    let (rect, _response) = ui.allocate_exact_size(
        vec2(
            ui.available_width(),
            (space::XL + space::SM).max(galley.size().y + space::SM),
        ),
        Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    ui.painter().galley(
        pos2(
            rect.left() + space::LG,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        colour::TEXT_STRONG,
    );
}

/// Puts a Riot ID on the clipboard and remembers it for a moment, so the
/// footer can say it worked.
pub(crate) fn copy(ctx: &egui::Context, name: String) {
    let now = ctx.input(|i| i.time);
    ctx.copy_text(name.clone());
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(COPIED), (name, now)));
}

pub(crate) fn copied(ctx: &egui::Context) -> Option<String> {
    ctx.data(|d| d.get_temp::<(String, f64)>(egui::Id::new(COPIED)))
        .filter(|(_, at)| motion::still_up(ctx, *at, SAID))
        .map(|(name, _)| name)
}

const COPIED: &str = "overseer-copied";

const SAID: f64 = 1.8;

#[cfg(test)]
mod tests {
    use egui::Ui;
    use egui_kittest::Harness;
    use overseer_core::Player;

    #[test]
    fn tab_stops_at_a_card_only_when_there_is_a_name_to_copy() {
        for (name, stops) in [("Jett", false), ("Tenzei#0505", true)] {
            let player = Player {
                name: Some(name.to_owned()),
                ..Player::default()
            };
            let mut harness = Harness::builder().build_ui_state(
                |ui: &mut Ui, ready: &mut bool| {
                    if *ready {
                        super::card(ui, &player);
                    }
                },
                false,
            );
            overseer_ui::fonts::install_fonts(&harness.ctx);
            *harness.state_mut() = true;
            harness.run();
            harness.key_press(egui::Key::Tab);
            harness.run();
            let focused = harness.ctx.memory(egui::Memory::focused);
            assert_eq!(focused.is_some(), stops, "{name}");
        }
    }
}
