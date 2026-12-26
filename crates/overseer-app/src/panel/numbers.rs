//! Their form, their mains, and the numbers behind them.

use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{art, colour, size, space};

use super::{count, dash, filled, heading, subheading};
use crate::board::{self, Side};

pub(super) fn form(ui: &mut Ui, player: &Player, side: Side) {
    if player.form.is_empty() {
        return;
    }
    subheading(ui, "Form", colour::TEXT_DIM);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XL), Sense::hover());
    if ui.is_rect_visible(rect) {
        pips(ui, player, rect, side);
    }
}

fn pips(ui: &Ui, player: &Player, rect: Rect, side: Side) {
    let painter = ui.painter().clone();
    board::paint::pips(
        &painter,
        &player.form,
        pos2(rect.left() + space::LG, rect.center().y),
        11.0,
        board::paint::win(side),
    );
    let x = 5.0f32.mul_add(13.0, rect.left() + space::LG);
    let Some(streak) = player.streak.as_ref() else {
        return;
    };
    let count = streak.count.unwrap_or(0);
    if count < 2 {
        return;
    }
    let won = streak.kind.as_deref() == Some("W");
    let _said = caps_text(
        &painter,
        pos2(x + space::MD, rect.center().y),
        Align2::LEFT_CENTER,
        &format!("{count} {} in a row", if won { "won" } else { "lost" }),
        Face::Display.at(size::LABEL + 1.0),
        if won {
            board::paint::win(side)
        } else {
            colour::TEXT_DIM
        },
    );
}

pub(super) fn mains(ui: &mut Ui, player: &Player) {
    let agents = player.mains();
    if agents.is_empty() {
        return;
    }
    let heading = player
        .main_role()
        .map_or_else(|| "Mains".to_owned(), |role| format!("Mains: {role}"));
    subheading(ui, &heading, colour::TEXT_DIM);
    let most = agents.first().and_then(|a| a.games).unwrap_or(0).max(1);
    for agent in agents {
        main_row(ui, agent, most);
    }
}

const MAIN_FACE: f32 = 26.0;

fn main_row(ui: &mut Ui, agent: &overseer_core::TopAgent, most: u32) {
    let (rect, _response) = ui.allocate_exact_size(
        vec2(ui.available_width(), space::SM.mul_add(2.0, MAIN_FACE)),
        Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let name = agent.agent.as_deref().unwrap_or_default();
    let face = Rect::from_min_size(
        pos2(rect.left() + space::LG, rect.center().y - MAIN_FACE / 2.0),
        vec2(MAIN_FACE, MAIN_FACE),
    );
    painter.rect_filled(face, 0, colour::BG_INSET);
    if let Some(portrait) = art::agent(painter.ctx(), name) {
        let mut mesh = egui::Mesh::with_texture(portrait.id());
        mesh.add_rect_with_uv(
            face,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.add(egui::Shape::mesh(mesh));
    } else {
        let _initial = caps_text(
            painter,
            face.center(),
            Align2::CENTER_CENTER,
            &name.chars().take(1).collect::<String>(),
            Face::Display.at(size::BODY),
            colour::TEXT_DIM,
        );
    }
    let x = face.right() + space::MD;
    let named = caps_text(
        painter,
        pos2(x, rect.center().y),
        Align2::LEFT_BOTTOM,
        name,
        Face::Display.at(size::TITLE),
        colour::TEXT_STRONG,
    );
    let role = agent.role.as_deref().unwrap_or("Agent");
    let roled = caps_text(
        painter,
        pos2(x, rect.center().y + 2.0),
        Align2::LEFT_TOP,
        role,
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
    let games = agent.games.unwrap_or(0);
    let count = painter.text(
        pos2(rect.right() - space::LG, rect.center().y),
        Align2::RIGHT_CENTER,
        games.to_string(),
        Face::Number.at(size::BODY),
        colour::TEXT,
    );
    let from = (x + MAIN_TEXT).max(named.right().max(roled.right()) + space::MD);
    let to = count.left() - space::MD;
    if to - from < space::XL {
        return;
    }
    let track = Rect::from_min_max(
        pos2(from, rect.center().y - 2.0),
        pos2(to, rect.center().y + 2.0),
    );
    let share = (games as f32 / most as f32).clamp(0.0, 1.0);
    painter.rect_filled(filled(painter, track, share), 0, colour::TEXT_DIM);
}

const MAIN_TEXT: f32 = 84.0;

/// The games behind a figure, all of one mode when `queue` names it.
fn lately_said(games: usize, queue: Option<&str>) -> String {
    let queue = queue.map_or_else(String::new, |queue| format!("{queue} "));
    match games {
        0 => format!("their recent {queue}games"),
        1 => format!("their last {queue}game"),
        n => format!("their last {n} {queue}games"),
    }
}

pub(super) fn numbers(ui: &mut Ui, player: &Player, side: Side) {
    let out_of = |games: Option<u32>| {
        games
            .filter(|g| *g > 0)
            .map_or_else(String::new, |g| format!("\nOut of {g}"))
    };
    let behind = player.form.len();
    let recent = out_of(u32::try_from(behind).ok());
    let last = lately_said(behind, player.read_queue.as_deref());
    let map = player
        .map_win_rate
        .as_ref()
        .filter(|m| m.games.unwrap_or(0) > 0);
    let owned: Vec<(String, Color32, String, String)> = [
        Some((
            player.kd.map_or_else(dash, |v| format!("{v:.2}")),
            if board::few_games(player) {
                colour::TEXT_FAINT
            } else {
                board::paint::kd_heat(side, player.kd)
            },
            format!("K/D{recent}"),
            format!("Kills per death over {last}."),
        )),
        Some((
            player.hs_pct.map_or_else(dash, |v| format!("{v:.0}%")),
            colour::TEXT,
            format!("HS{recent}"),
            format!("Share of their hits that landed on the head over {last}."),
        )),
        Some((
            player
                .win_rate
                .map_or_else(dash, |v| format!("{}%", v.round())),
            sample(player.games, 10),
            format!("Win{}", out_of(player.games)),
            format!(
                "Share of their {} this act that they won.",
                player.games.filter(|g| *g > 0).map_or_else(
                    || "ranked games".to_owned(),
                    |games| count(games, "ranked game")
                )
            ),
        )),
        map.map(|m| {
            (
                format!("{}%", m.win_rate.unwrap_or(0.0).round()),
                sample(m.games, 5),
                format!("Map{}", out_of(m.games)),
                format!(
                    "Share they won of the {} on this map in {last}.",
                    count(m.games.unwrap_or(0), "game")
                ),
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    heading(ui, "Stats");
    figures(ui, &figures_of(&owned));
}

fn sample(games: Option<u32>, few: u32) -> Color32 {
    if games.is_some_and(|g| g < few) {
        colour::TEXT_FAINT
    } else {
        colour::TEXT
    }
}

fn figures_of(owned: &[(String, Color32, String, String)]) -> Vec<Figure<'_>> {
    owned
        .iter()
        .map(|(value, tint, under, about)| (value.as_str(), *tint, under.as_str(), about.as_str()))
        .collect()
}

pub(crate) type Figure<'a> = (&'a str, Color32, &'a str, &'a str);

pub(crate) fn figures(ui: &mut Ui, row: &[Figure<'_>]) {
    let value_font = Face::Heavy.at(size::DISPLAY);
    let under_font = Face::Display.at(size::MICRO);
    let widest = row
        .iter()
        .map(|&(value, _, under, _)| {
            under
                .lines()
                .map(|l| caps_width(ui.painter(), l.trim(), under_font.clone()))
                .fold(
                    caps_width(ui.painter(), value, value_font.clone()),
                    f32::max,
                )
        })
        .fold(0.0, f32::max);
    let inner = 2.0f32.mul_add(-space::LG, ui.available_width());
    let fits = ((inner / (widest + space::LG)).floor() as usize).clamp(1, row.len().max(1));
    let rows = row.len().div_ceil(fits).max(1);
    let per_row = row.len().div_ceil(rows).max(1);
    for chunk in row.chunks(per_row) {
        let lines = chunk
            .iter()
            .map(|&(_, _, under, _)| under.lines().count())
            .max()
            .unwrap_or(1);
        let (rect, _response) = ui.allocate_exact_size(
            vec2(ui.available_width(), 13.0f32.mul_add(lines as f32, 27.0)),
            Sense::hover(),
        );
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let painter = ui.painter().clone();
        let inner = rect.shrink2(vec2(space::LG, 0.0));
        let each = inner.width() / per_row as f32;
        for (i, &(value, tint, under, about)) in chunk.iter().enumerate() {
            let x = inner.left() + each * i as f32;
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(each, rect.height()));
            let id = ui.id().with(("figure", under));
            let hit = ui.interact(cell, id, Sense::hover());
            hit.widget_info(|| {
                let under = under.lines().collect::<Vec<_>>().join(" ");
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Label,
                    true,
                    format!("{value} {under}. {about}"),
                )
            });
            if !about.is_empty() && hit.hovered() {
                let line = Rect::from_min_size(
                    pos2(x, rect.top() + 2.0),
                    vec2(caps_width(&painter, value, value_font.clone()), 20.0),
                );
                board::tip::mark_hovered(ui.ctx(), ui.layer_id(), line);
                board::tip::say_under(ui.ctx(), ui.id().with("figure-card"), cell, about);
            }
            let _value = caps_text(
                &painter,
                pos2(x, rect.top() + 12.0),
                Align2::LEFT_CENTER,
                value,
                value_font.clone(),
                tint,
            );
            for (k, text) in under.lines().enumerate() {
                let _under = caps_text(
                    &painter,
                    pos2(x, 13.0f32.mul_add(k as f32, rect.top() + 31.0)),
                    Align2::LEFT_CENTER,
                    text.trim(),
                    under_font.clone(),
                    if k == 0 {
                        colour::TEXT_DIM
                    } else {
                        colour::TEXT_FAINT
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::lately_said;

    #[test]
    fn a_figure_with_no_games_behind_it_has_no_count() {
        assert_eq!(lately_said(0, None), "their recent games");
        assert_eq!(lately_said(1, None), "their last game");
        assert_eq!(
            lately_said(4, Some("Competitive")),
            "their last 4 Competitive games"
        );
    }
}
