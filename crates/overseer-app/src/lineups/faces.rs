//! The pictures that stand for who throws a lineup, and with what.

use egui::{Color32, Rect, pos2};
use overseer_core::{Ability, Atlas, Kit, Lineup};
use overseer_ui::{art, colour};

use super::pick;
use super::pick::{ANY, GUNS, SPIKE};

pub(super) fn face(painter: &egui::Painter, rect: Rect, agent: &str, lit: f32, main: Option<&str>) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if agent == SPIKE {
        spike(
            painter,
            rect.center(),
            rect.height() * 0.4,
            Color32::WHITE.gamma_multiply(lit),
        );
    } else if agent == GUNS {
        painter.rect_filled(rect, 0, colour::BG_INSET.gamma_multiply(lit));
        gun(
            painter,
            rect.scale_from_center(ROOM),
            ("Vandal", false),
            (Color32::WHITE.gamma_multiply(lit), TILT),
        );
    } else if agent == ANY {
        painter.rect_filled(rect, 0, colour::BG_INSET.gamma_multiply(lit));
        let figure = main
            .and_then(|m| art::agent(painter.ctx(), m))
            .or_else(|| art::stand_in_portrait(painter.ctx(), 3));
        if let Some(figure) = figure {
            painter.image(figure.id(), rect, whole, Color32::BLACK.gamma_multiply(lit));
        }
        let _mark = overseer_ui::text::caps_text(
            painter,
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "?",
            overseer_ui::fonts::Face::Heavy.at(rect.height() * 0.5),
            colour::TEXT_DIM.gamma_multiply(lit),
        );
    } else if let Some(texture) = art::agent(painter.ctx(), agent) {
        painter.image(
            texture.id(),
            rect,
            whole,
            Color32::WHITE.gamma_multiply(lit),
        );
    }
}

/// Who throws a lineup, or for a wallbang the gun it is for.
pub(super) fn portrait(
    painter: &egui::Painter,
    rect: Rect,
    lineup: &Lineup,
    lit: f32,
    main: Option<&str>,
) {
    if lineup.agent == GUNS {
        gun(
            painter,
            rect.scale_from_center(ROOM),
            (weapon(lineup.ability.as_deref()), false),
            (Color32::WHITE.gamma_multiply(lit), TILT),
        );
    } else {
        face(painter, rect, &lineup.agent, lit, main);
    }
}

pub(super) fn spike(painter: &egui::Painter, at: egui::Pos2, half: f32, ink: Color32) {
    if let Some(icon) = art::spike(painter.ctx(), half * 2.0) {
        let [x, y] = art::SPIKE_CORE;
        let shift = egui::vec2(0.5 - x, 0.5 - y) * (half * 2.0);
        painter.image(
            icon.id(),
            Rect::from_center_size(at + shift, egui::vec2(half, half) * 2.0),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            ink,
        );
    }
}

/// How far a gun in a square is turned, muzzle up and to the left, which
/// fits it along the diagonal about two fifths longer than lying flat.
pub(super) const TILT: f32 = std::f32::consts::FRAC_PI_4;

/// How much of a square a gun gets, so it keeps clear of the edges.
pub(super) const ROOM: f32 = 0.95;

/// A gun turned `angle` clockwise and balanced in the middle of `rect`,
/// as big as fits whole. `solid` draws it as a white shape, like an
/// ability icon.
pub(super) fn gun(
    painter: &egui::Painter,
    rect: Rect,
    (weapon, solid): (&str, bool),
    (ink, angle): (Color32, f32),
) {
    let wide = rect.size().length();
    let picture = if solid {
        art::weapon_shape(painter.ctx(), weapon, wide)
    } else {
        art::weapon(painter.ctx(), weapon, wide)
    };
    let Some(texture) = picture else {
        return;
    };
    let size = texture.size_vec2().max(egui::vec2(1.0, 1.0));
    // Halfway between its middle and its weight looks balanced, and keeps
    // it about a fifth bigger than centring on the weight alone.
    let core = (egui::Vec2::from(art::weapon_core(weapon)) + egui::vec2(0.5, 0.5)) / 2.0 * size;
    let turn = egui::emath::Rot2::from_angle(angle);
    let reach = [
        egui::vec2(0.0, 0.0),
        egui::vec2(size.x, 0.0),
        egui::vec2(0.0, size.y),
        size,
    ]
    .map(|corner| turn * (corner - core))
    .iter()
    .fold(egui::vec2(1e-3, 1e-3), |most, c| most.max(c.abs()));
    let scale = (rect.width() / reach.x).min(rect.height() / reach.y) / 2.0;
    let mut mesh = egui::Mesh::with_texture(texture.id());
    mesh.add_rect_with_uv(
        Rect::from_min_size(rect.center() - core * scale, size * scale),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        ink,
    );
    mesh.rotate(turn, rect.center());
    painter.add(mesh);
}

/// A round standing on its base, where a wallbang's shot ends.
pub(super) fn bullet(painter: &egui::Painter, at: egui::Pos2, tall: f32, ink: Color32) {
    let half = tall * 0.17;
    let (top, bottom) = (at.y - tall / 2.0, at.y + tall / 2.0);
    let shoulder = tall.mul_add(0.42, top);
    let mut outline = vec![pos2(at.x - half, bottom), pos2(at.x + half, bottom)];
    outline.extend((0..=8u8).map(|step| {
        let turn = std::f32::consts::FRAC_PI_2 * f32::from(step) / 8.0;
        pos2(
            half.mul_add(turn.cos(), at.x),
            (shoulder - top).mul_add(-turn.sin(), shoulder),
        )
    }));
    outline.extend((1..=8u8).rev().map(|step| {
        let turn = std::f32::consts::FRAC_PI_2 * f32::from(step) / 8.0;
        pos2(
            half.mul_add(-turn.cos(), at.x),
            (shoulder - top).mul_add(-turn.sin(), shoulder),
        )
    }));
    painter.add(egui::Shape::convex_polygon(
        outline,
        ink,
        egui::Stroke::NONE,
    ));
    let rim = tall.mul_add(-0.2, bottom);
    painter.hline(
        at.x - half..=at.x + half,
        rim,
        egui::Stroke::new((tall * 0.07).max(1.0), colour::VOID),
    );
}

/// The gun that stands for a wallbang's class, the Vandal when it has none.
pub(super) fn weapon(class: Option<&str>) -> &'static str {
    pick::CLASSES
        .iter()
        .find(|(c, _)| Some(*c) == class)
        .map_or("Vandal", |(_, w)| w)
}

pub(super) fn ability<'a>(
    atlas: &'a Atlas,
    agent: &str,
    name: &str,
) -> Option<(&'a Kit, &'a Ability)> {
    let owns = |kit: &'a Kit| {
        kit.abilities
            .iter()
            .find(|a| a.name.as_deref() == Some(name))
            .map(|a| (kit, a))
    };
    atlas
        .agents
        .iter()
        .find(|k| k.name == agent)
        .and_then(owns)
        .or_else(|| atlas.agents.iter().find_map(owns))
}
