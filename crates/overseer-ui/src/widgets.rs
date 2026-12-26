//! The controls and marks the app and the installer share.

use egui::{Color32, FontId, Stroke};

use super::{colour, motion, shape, size, space};
use crate::fonts::Face;
use crate::text::{caps_at, caps_width};

/// The app saying something, as a washed band in `tint` indented by the
/// screen's own `gutter`.
pub fn say(ui: &mut egui::Ui, gutter: f32, tint: Color32, message: &str) {
    let wide = ui.available_width();
    let galley = ui.painter().layout(
        message.to_owned(),
        Face::Body.at(size::MICRO),
        tint,
        2.0f32.mul_add(-(gutter + space::LG), wide).max(NARROWEST),
    );
    let tall = (galley.size().y + space::MD + space::SM).max(space::ROW);
    let (rect, _response) = ui.allocate_exact_size(egui::vec2(wide, tall), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    let band = egui::Rect::from_min_max(
        egui::pos2(rect.left() + gutter, rect.top()),
        egui::pos2(rect.right() - gutter, rect.bottom() - space::SM),
    );
    painter.add(shape::cut_filled(band, 4.0, tint.gamma_multiply(0.10)));
    painter.galley(
        egui::pos2(
            band.left() + space::LG,
            band.center().y - galley.size().y / 2.0,
        ),
        galley,
        tint,
    );
}

// In less room than this, words would be set one letter to a line.
const NARROWEST: f32 = 160.0;

/// A row that can be switched on, true when clicked.
pub fn choice(
    ui: &mut egui::Ui,
    name: &str,
    about: &str,
    on: bool,
    one_of: bool,
    still: bool,
) -> bool {
    let wide = ui.available_width();
    let font = Face::Display.at(size::BODY + 1.0);
    let named = space::LG + caps_width(ui.painter(), name, font.clone());
    let (galley, at, beside) = explanation(ui, about, named);
    let tall = if beside {
        (galley.size().y + space::LG).max(ROW_CHOICE)
    } else {
        galley.size().y + ROW_CHOICE
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(wide, tall), egui::Sense::click());
    let kind = if one_of {
        egui::WidgetType::RadioButton
    } else {
        egui::WidgetType::Checkbox
    };
    response.widget_info(|| egui::WidgetInfo::selected(kind, true, on, name));
    ui.add_space(space::SM);
    if !ui.is_rect_visible(rect) {
        return response.clicked();
    }
    let painter = ui.painter().clone();
    let lift = motion::eased(ui.ctx().animate_bool_with_time(
        response.id,
        response.hovered(),
        if still {
            motion::EFFICIENT
        } else {
            motion::INSTANT
        },
    ));
    let slab = rect.shrink2(egui::vec2(space::LG, 0.0));
    let ground = if on && one_of {
        colour::BG_SELECTED
    } else {
        colour::BG_RAISED
    };
    painter.rect_filled(slab, 0, shape::blend(ground, colour::BG_HOVER, lift * 0.7));
    painter.hline(
        slab.x_range(),
        slab.top() + 0.5,
        (
            1.0,
            colour::TEXT_STRONG.gamma_multiply(0.05f32.mul_add(lift, 0.05)),
        ),
    );
    let name_y = if beside {
        slab.center().y
    } else {
        slab.top() + ROW_CHOICE / 2.0
    };
    let pip = egui::Rect::from_center_size(
        egui::pos2(slab.left() + MARKED - 6.0, name_y),
        egui::vec2(12.0, 16.0),
    );
    mark(&painter, pip, on, one_of);
    caps_at(
        &painter,
        egui::pos2(pip.right() + space::LG, name_y),
        egui::Align2::LEFT_CENTER,
        name,
        font,
        if on || lift > 0.0 {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        },
    );
    let top = if beside {
        slab.center().y - galley.size().y / 2.0
    } else {
        slab.top() + ROW_CHOICE - space::SM
    };
    painter.galley(
        egui::pos2(slab.left() + at, top),
        galley,
        colour::TEXT_FAINT,
    );
    response.clicked()
}

/// Where a choice's mark ends, from its slab's left edge.
const MARKED: f32 = space::XL + 12.0;

const ROW_CHOICE: f32 = 32.0;

/// Narrower than this, a choice is in one of two columns.
const HALF: f32 = 440.0;

/// A choice's explanation wrapped, how far in it starts, and whether it goes beside the name.
fn explanation(
    ui: &egui::Ui,
    about: &str,
    named: f32,
) -> (std::sync::Arc<egui::Galley>, f32, bool) {
    let end = 3.0f32.mul_add(-space::LG, ui.available_width());
    // Half a page wide has no room to line up with the full rows.
    let least = if ui.available_width() < HALF {
        0.0
    } else {
        190.0
    };
    let at = (MARKED + widest_name(ui, named)).max(least) + space::LG;
    let font = Face::Body.at(size::LABEL + 1.0);
    let whole = ui
        .painter()
        .layout_no_wrap(about.to_owned(), font.clone(), colour::TEXT_FAINT)
        .size()
        .x;
    let beside = whole <= end - at || end - at >= NARROWEST;
    let at = if beside { at } else { MARKED + space::LG };
    let galley = ui.painter().layout(
        about.to_owned(),
        font,
        colour::TEXT_FAINT,
        (end - at).max(1.0),
    );
    (galley, at, beside)
}

fn widest_name(ui: &egui::Ui, named: f32) -> f32 {
    let key = egui::Id::new(("choice-names", ui.id()));
    let before = ui
        .ctx()
        .data(|store| store.get_temp::<f32>(key))
        .unwrap_or(0.0);
    if named > before {
        ui.ctx().data_mut(|store| store.insert_temp(key, named));
        ui.ctx().request_repaint();
    }
    named.max(before)
}

/// The mark that says a switch is on, `on`, or off, for anything else that is
/// on or done, so the app says it one way.
pub fn pip(painter: &egui::Painter, rect: egui::Rect, on: bool) {
    mark(painter, rect, on, false);
}

/// A leaning tick box for a switch and a round dot for one of several. The
/// tick is in it so it never reads as a game's result, which has none.
fn mark(painter: &egui::Painter, pip: egui::Rect, on: bool, one_of: bool) {
    let centre = pip.center();
    let edge = Stroke::new(
        1.5,
        if on {
            colour::TEXT_STRONG
        } else {
            colour::EDGE
        },
    );
    if one_of {
        painter.circle_stroke(centre, 7.0, edge);
        if on {
            painter.circle_filled(centre, 3.5, colour::TEXT_STRONG);
        }
        return;
    }
    let (half, lean) = (7.0, 1.5);
    let corners = |inset: f32| {
        let half = half - inset;
        vec![
            centre + egui::vec2(lean - half, -half),
            centre + egui::vec2(lean + half, -half),
            centre + egui::vec2(half - lean, half),
            centre + egui::vec2(-half - lean, half),
        ]
    };
    if on {
        painter.add(egui::Shape::convex_polygon(
            corners(0.0),
            colour::ALLY,
            Stroke::NONE,
        ));
        painter.add(egui::Shape::line(
            vec![
                centre + egui::vec2(-3.5, 0.0),
                centre + egui::vec2(-1.0, 2.5),
                centre + egui::vec2(3.5, -2.5),
            ],
            Stroke::new(1.75, colour::VOID),
        ));
    } else {
        painter.add(egui::Shape::closed_line(corners(0.75), edge));
    }
}

/// One key, drawn as a plate with its letter on it.
#[must_use]
pub fn keycap(painter: &egui::Painter, at: egui::Pos2, key: &str) -> egui::Rect {
    let galley = painter.layout_no_wrap(key.to_uppercase(), keycap_face(key), colour::TEXT_DIM);
    let plate = egui::Rect::from_min_size(
        egui::pos2(at.x, at.y - 8.0),
        egui::vec2(keycap_width(painter, key), 16.0),
    );
    painter.add(egui::Shape::gradient_rect(
        plate,
        egui::Direction::TopDown,
        [colour::BG_HOVER, colour::BG_INSET],
    ));
    painter.rect_stroke(
        plate,
        0,
        Stroke::new(1.0, colour::LINE),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            plate.center().x - galley.size().x / 2.0,
            plate.center().y - galley.size().y / 2.0,
        ),
        galley,
        colour::TEXT_DIM,
    );
    plate
}

/// How wide [`keycap`] will draw a key, so a row of hints can check the next
/// one fits before drawing it.
#[must_use]
pub fn keycap_width(painter: &egui::Painter, key: &str) -> f32 {
    let galley = painter.layout_no_wrap(key.to_uppercase(), keycap_face(key), colour::TEXT_DIM);
    (galley.size().x + space::MD).max(16.0)
}

fn keycap_face(key: &str) -> FontId {
    if key.is_ascii() {
        Face::Display.at(size::MICRO)
    } else {
        Face::Body.at(size::MICRO)
    }
}
