//! The marks painted on a clip.

use egui::{Color32, Rect, Shape, Stroke, vec2};
use overseer_ui::colour;

/// What a mark is painted in, brighter under the pointer.
pub(super) const fn ink(hot: bool) -> Color32 {
    if hot {
        colour::TEXT_STRONG
    } else {
        colour::TEXT
    }
}

/// A bar filled up to `x`.
pub(super) fn track(painter: &egui::Painter, rect: Rect, x: f32, fill: Color32, fade: f32) {
    let empty = Color32::from_white_alpha(70);
    for (rect, fill) in [(rect, empty), (rect.with_max_x(x), fill)] {
        painter.rect_filled(rect, 2.0, fill.gamma_multiply(fade));
    }
}

pub(super) fn shade(painter: &egui::Painter, rect: Rect, fade: f32) {
    let dark = Color32::from_black_alpha((200.0 * fade) as u8);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_bottom(), dark);
    mesh.colored_vertex(rect.left_bottom(), dark);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

pub(super) fn mark(painter: &egui::Painter, centre: egui::Pos2, hot: bool) {
    painter.circle_filled(
        centre,
        22.0,
        Color32::from_black_alpha(if hot { 200 } else { 150 }),
    );
    let ink = ink(hot);
    triangle(painter, centre, 1.0, ink);
}

pub(super) fn triangle(painter: &egui::Painter, centre: egui::Pos2, scale: f32, ink: Color32) {
    painter.add(Shape::convex_polygon(
        vec![
            centre + vec2(-7.0, -10.0) * scale,
            centre + vec2(11.0, 0.0) * scale,
            centre + vec2(-7.0, 10.0) * scale,
        ],
        ink,
        Stroke::NONE,
    ));
}

/// The full screen mark: four corners pointing out, or pointing in to leave
/// full screen.
pub(super) fn corners(painter: &egui::Painter, rect: Rect, leave: bool, ink: Color32) {
    let stroke = Stroke::new(2.0, ink);
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let (corner, arm) = if leave {
            (rect.center() + vec2(sx * 3.0, sy * 3.0), 4.0)
        } else {
            (rect.center() + vec2(sx * 7.0, sy * 6.0), -4.0)
        };
        painter.line_segment([corner, corner + vec2(sx * arm, 0.0)], stroke);
        painter.line_segment([corner, corner + vec2(0.0, sy * arm)], stroke);
    }
}

pub(super) fn looping(painter: &egui::Painter, rect: Rect, ink: Color32) {
    let centre = rect.center();
    let radius = 7.0;
    let at = |turn: f32| {
        let angle = turn * std::f32::consts::TAU;
        centre + vec2(angle.cos(), angle.sin()) * radius
    };
    let ring: Vec<egui::Pos2> = (0..=20)
        .map(|step| at(0.08 + 0.78 * step as f32 / 20.0))
        .collect();
    painter.add(Shape::line(ring, Stroke::new(2.0, ink)));
    let tip = at(0.86);
    painter.add(Shape::convex_polygon(
        vec![
            tip + vec2(-4.0, -4.0),
            tip + vec2(3.0, -1.0),
            tip + vec2(-2.0, 3.0),
        ],
        ink,
        Stroke::NONE,
    ));
}

/// An X to close something: a dark disc with a cross, brighter under the
/// pointer.
pub(crate) fn cross(painter: &egui::Painter, rect: Rect, hot: bool) {
    painter.circle_filled(
        rect.center(),
        rect.width() / 2.0,
        Color32::from_black_alpha(if hot { 230 } else { 170 }),
    );
    let ink = ink(hot);
    let c = rect.center();
    let stroke = Stroke::new(2.0, ink);
    painter.line_segment([c + vec2(-6.0, -6.0), c + vec2(6.0, 6.0)], stroke);
    painter.line_segment([c + vec2(-6.0, 6.0), c + vec2(6.0, -6.0)], stroke);
}

pub(super) fn speaker_mark(painter: &egui::Painter, rect: Rect, silent: bool, ink: Color32) {
    let c = rect.center() + vec2(-4.0, 0.0);
    painter.add(Shape::convex_polygon(
        vec![
            c + vec2(-5.0, -3.0),
            c + vec2(-1.0, -3.0),
            c + vec2(4.0, -7.0),
            c + vec2(4.0, 7.0),
            c + vec2(-1.0, 3.0),
            c + vec2(-5.0, 3.0),
        ],
        ink,
        Stroke::NONE,
    ));
    let stroke = Stroke::new(1.5, ink);
    if silent {
        let x = c + vec2(10.0, 0.0);
        painter.line_segment([x + vec2(-3.0, -3.0), x + vec2(3.0, 3.0)], stroke);
        painter.line_segment([x + vec2(-3.0, 3.0), x + vec2(3.0, -3.0)], stroke);
    } else {
        painter.line_segment([c + vec2(7.0, -3.0), c + vec2(7.0, 3.0)], stroke);
        painter.line_segment([c + vec2(10.0, -6.0), c + vec2(10.0, 6.0)], stroke);
    }
}
