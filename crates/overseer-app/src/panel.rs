mod bell;
pub(crate) mod card;
pub(crate) mod ladder;
mod met;
pub(crate) mod note;
pub(crate) mod numbers;
mod ranks;
mod reads;
mod shields;
mod tendencies;

use egui::{Align2, Color32, Rect, ScrollArea, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps, caps_at, caps_text};
use overseer_ui::{colour, size, space};

use crate::board::{self, Side};
use crate::career::{self, Career};
use crate::notes::Notes;
use card::{card, verdict};
use met::met;
use note::notes;
use numbers::{form, mains, numbers};
use ranks::ranks;
use reads::reads;
use shields::{shield_advice, shield_id};
use tendencies::brief;

const VALUE_X: f32 = 60.0;

pub(crate) fn show(
    ui: &mut Ui,
    player: Option<&Player>,
    side: Side,
    store: &mut Notes,
    career: &Career,
    (match_id, still): (Option<&str>, bool),
) -> bool {
    let Some(player) = player else {
        heading(ui, "No One Selected");
        line(
            ui,
            "Click a row, or use the arrow keys.",
            colour::TEXT_DIM,
            size::BODY,
        );
        return false;
    };
    let mut save = false;
    let two = ui.available_width() >= TWO_COLUMNS;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(space::LG);
            if two {
                ui.columns(2, |columns| {
                    if let [left, right] = columns {
                        save = about(left, player, side, store, (match_id, still));
                        lately(right, player, side, career);
                    }
                });
            } else {
                save = about(ui, player, side, store, (match_id, still));
                lately(ui, player, side, career);
            }
            ui.add_space(space::XL);
        });
    save
}

/// A bar's empty track, and how much of it a share fills.
fn filled(painter: &egui::Painter, track: Rect, share: f32) -> Rect {
    painter.rect_filled(track, 0, colour::BG_INSET);
    Rect::from_min_size(track.min, vec2(track.width() * share, track.height()))
}

const TWO_COLUMNS: f32 = 560.0;

fn about(
    ui: &mut Ui,
    player: &Player,
    side: Side,
    store: &mut Notes,
    (match_id, still): (Option<&str>, bool),
) -> bool {
    card(ui, player);
    if !player.smurf_reasons.is_empty() {
        verdict(ui, player);
    }
    if let Some(shields) = player.tendencies.as_ref().and_then(|t| t.shields.as_ref()) {
        let id = shield_id(match_id, player.puuid.as_deref());
        shield_advice(ui, shields, id, still);
    }
    reads(ui, player, side);
    let save = notes(ui, player, store, side);
    ranks(ui, player, side, still);
    form(ui, player, side);
    mains(ui, player);
    numbers(ui, player, side);
    brief(ui, player);
    group(ui, player);
    met(ui, player);
    save
}

fn lately(ui: &mut Ui, player: &Player, side: Side, career: &Career) {
    if let Some(puuid) = player.puuid.as_deref() {
        career::show(ui, career, puuid, side);
    }
    loadout(ui, player);
}

/// A slab that opens and closes what follows it, with a count beside its
/// name, remembered per `id` while the window is open.
pub(crate) fn toggle(ui: &mut Ui, id: egui::Id, name: &str, count: usize) -> bool {
    let open = ui.data(|store| store.get_temp::<bool>(id)).unwrap_or(false);
    ui.add_space(space::MD);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::ROW), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, name));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let slab = rect.shrink2(vec2(space::LG, 0.0));
        let ground = if response.hovered() {
            colour::BG_HOVER
        } else {
            colour::BG_RAISED
        };
        painter.rect_filled(slab, 0, ground);
        let tint = if response.hovered() || open {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        };
        let drawn = caps_text(
            painter,
            pos2(slab.left() + space::LG, slab.center().y),
            Align2::LEFT_CENTER,
            name,
            Face::Display.at(size::LABEL),
            tint,
        );
        let _count = caps_text(
            painter,
            pos2(drawn.right() + space::MD, slab.center().y),
            Align2::LEFT_CENTER,
            &count.to_string(),
            Face::Heavy.at(size::LABEL),
            colour::TEXT_FAINT,
        );
        crate::history::chevron(
            painter,
            pos2(slab.right() - space::LG - 5.0, slab.center().y),
            open,
            tint,
        );
    }
    let open = open
        ^ response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked();
    ui.data_mut(|store| store.insert_temp(id, open));
    if open {
        ui.add_space(space::SM);
    }
    open
}

fn group(ui: &mut Ui, player: &Player) {
    if let Some((size, earlier)) = player
        .party
        .as_ref()
        .and_then(|p| p.size.map(|size| (size, p.earlier)))
        .filter(|(size, _)| *size > 1)
    {
        let (head, source) = if earlier {
            ("Probably Together", "in an earlier game")
        } else {
            ("Party", "confirmed by Riot")
        };
        subheading(ui, head, colour::TEXT_DIM);
        line(
            ui,
            &format!("{}, {source}", stack_word(size)),
            colour::TEXT,
            size::BODY,
        );
        return;
    }
    let Some(guess) = player.stack_guess.as_ref() else {
        return;
    };
    subheading(ui, "Probably Together", colour::TEXT_DIM);
    line(
        ui,
        &stack_word(guess.size.unwrap_or(0)),
        colour::TEXT_STRONG,
        size::BODY,
    );
    line(
        ui,
        &format!(
            "{} of {} lobbies on the same side",
            guess.same.unwrap_or(0),
            guess.shared.unwrap_or(0)
        ),
        colour::TEXT_FAINT,
        size::MICRO,
    );
}

/// A number of things, with the word for one of them made to match.
pub(crate) fn count(n: impl Into<u64>, one: &str) -> String {
    let n = n.into();
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A change in RR with its sign, and none on a change of nothing.
pub(crate) fn signed(rr: i64) -> String {
    if rr == 0 {
        "0".to_owned()
    } else {
        format!("{rr:+}")
    }
}

fn stack_word(size: u32) -> String {
    match size {
        0 | 1 => "On their own".to_owned(),
        2 => "A duo".to_owned(),
        3 => "A trio".to_owned(),
        n => format!("A {n} stack"),
    }
}

fn loadout(ui: &mut Ui, player: &Player) {
    let skins: Vec<(String, String)> = player
        .weapons
        .iter()
        .filter_map(|w| Some((w.weapon.clone()?, w.skin.as_ref()?.name.clone()?)))
        .take(4)
        .collect();
    if skins.is_empty() {
        return;
    }
    subheading(ui, "Carrying", colour::TEXT_DIM);
    for (weapon, skin) in skins {
        named(ui, &weapon, &skin);
    }
}

fn named(ui: &mut Ui, label: &str, value: &str) {
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XL), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    caps_at(
        &painter,
        pos2(rect.left() + space::LG, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
    let at = rect.left() + space::LG + VALUE_X;
    let mut job = egui::text::LayoutJob::simple_singleline(
        value.to_owned(),
        Face::Body.at(size::MICRO),
        colour::TEXT_DIM,
    );
    job.wrap = egui::text::TextWrapping {
        max_width: rect.right() - space::LG - at,
        max_rows: 1,
        break_anywhere: false,
        overflow_character: Some('\u{2026}'),
    };
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(at, rect.center().y - galley.size().y / 2.0),
        galley,
        colour::TEXT_DIM,
    );
}

const HEADING: f32 = 22.0;

pub(crate) fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(space::LG);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEADING), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let drawn = caps_text(
        painter,
        pos2(rect.left() + space::LG, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        Face::Heavy.at(size::TITLE),
        colour::TEXT,
    );
    board::paint::double_rule(
        painter,
        drawn.right() + space::MD..=rect.right() - space::LG,
        rect.center().y + 1.0,
    );
}

pub(crate) fn subheading(ui: &mut Ui, text: &str, tint: Color32) {
    ui.add_space(space::MD);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XL), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let _drawn = caps_text(
        ui.painter(),
        pos2(rect.left() + space::LG, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        Face::Display.at(size::LABEL),
        tint,
    );
}

pub(crate) fn line(ui: &mut Ui, text: &str, tint: Color32, points: f32) {
    let job = egui::text::LayoutJob::simple(text.to_owned(), Face::Body.at(points), tint, 0.0);
    laid(ui, job, tint);
}

fn caps_line(ui: &mut Ui, text: &str, font: egui::FontId, tint: Color32) {
    laid(ui, caps(text, font, tint), tint);
}

fn laid(ui: &mut Ui, mut job: egui::text::LayoutJob, tint: Color32) {
    let width = ui.available_width();
    job.wrap.max_width = 2.0f32.mul_add(-space::LG, width);
    let galley = ui.painter().layout_job(job);
    let first = galley.rows.first().map_or(0.0, |row| row.rect().height());
    let (rect, _response) = ui.allocate_exact_size(
        vec2(width, space::XL + galley.size().y - first),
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
        tint,
    );
}

pub(crate) fn stat(ui: &mut Ui, label: &str, value: &str, tint: Color32, note: &str) {
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XL), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    caps_at(
        &painter,
        pos2(rect.left() + space::LG, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
    let after = painter.text(
        pos2(rect.left() + space::LG + VALUE_X, rect.center().y),
        Align2::LEFT_CENTER,
        overseer_ui::bidi::in_order(value),
        Face::Number.at(size::BODY),
        tint,
    );
    if !note.is_empty() {
        painter.text(
            pos2(after.right() + space::MD, rect.center().y),
            Align2::LEFT_CENTER,
            note,
            Face::Body.at(size::MICRO),
            colour::TEXT_FAINT,
        );
    }
}

fn dash() -> String {
    "-".to_owned()
}

#[cfg(test)]
mod tests {

    #[test]
    fn no_change_has_no_sign() {
        assert_eq!([0, 5, -5].map(super::signed), ["0", "+5", "-5"]);
    }

    #[test]
    fn one_of_a_thing_is_not_a_plural() {
        assert_eq!(super::count(1_u32, "game"), "1 game");
        assert_eq!(super::count(0_u32, "game"), "0 games");
        assert_eq!(super::count(2_u64, "update"), "2 updates");
    }
}
