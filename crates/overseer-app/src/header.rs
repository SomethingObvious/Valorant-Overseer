//! The masthead, laid out like a broadcast scorebug. The map's art is dimmed
//! across the width, with its name as the title, the queue and side as
//! plates, the score in the middle and the connection light at the right. The
//! window draws its own title bar and this is it, so it drags the window, and
//! the settings and window buttons end it.

use egui::epaint::Vertex;
use egui::{Align2, Color32, Mesh, Rect, Sense, Shape, Ui, pos2, vec2};
use overseer_core::Board;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{art, chrome, colour, motion, space};

use crate::board::paint;

pub(crate) const HEIGHT: f32 = 56.0;

#[derive(Debug)]
pub(crate) struct Masthead<'a> {
    pub(crate) board: &'a Board,
    pub(crate) light: Light,
    pub(crate) still: bool,
    pub(crate) maximized: bool,
    pub(crate) open: Option<Chrome>,
    pub(crate) edge: bool,
}

pub(crate) use overseer_ui::chrome::Button as Chrome;

#[derive(Debug)]
pub(crate) struct Light {
    pub(crate) radius: f32,
    pub(crate) tint: Color32,
    pub(crate) word: &'static str,
    pub(crate) why: String,
}

pub(crate) fn draw(ui: &mut Ui, head: &Masthead<'_>) -> (Option<Chrome>, bool) {
    let (rect, bar) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    let pressed = (!head.edge && chrome::drag(ui, &bar)).then_some(Chrome::Maximize);
    if !ui.is_rect_visible(rect) {
        return (pressed, false);
    }
    let painter = ui.painter().clone();
    backdrop(&painter, rect, head.board.map.as_deref());
    let middle = rect.center().y;
    let (buttons_at, clicked) = chrome::buttons(
        ui,
        rect,
        &[
            Chrome::Close,
            Chrome::Maximize,
            Chrome::Minimize,
            Chrome::Settings,
            Chrome::History,
            Chrome::Lineups,
        ],
        chrome::State {
            maximized: head.maximized,
            open: head.open,
        },
    );
    let state_t = motion::enter(
        ui.ctx(),
        egui::Id::new((
            "header-state",
            head.board.map.as_deref(),
            head.board.state.as_deref(),
            head.board.side.as_deref(),
        )),
        0.0,
    );
    let mut state_paint = painter.clone();
    state_paint.multiply_opacity(state_t);
    let rise = (motion::RISE * 0.4) * (1.0 - state_t);
    let start = pos2(rect.left() + space::XL + space::SM, middle + rise);
    let (named, base) = title(&state_paint, head.board, start);
    let right = light(
        &painter,
        rect.with_max_x(buttons_at),
        (named, &head.light),
        head.still,
    );
    let spoken = ui
        .interact(
            Rect::from_x_y_ranges(right..=buttons_at, rect.y_range()),
            ui.id().with("connection"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    spoken.widget_info(|| {
        let said = light_said(head.light.word, &head.light.why);
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, said)
    });
    let refresh = spoken.clicked();
    if !head.light.why.is_empty() {
        let _why = spoken.on_hover_text(&head.light.why);
    }
    let right = reading(ui, &painter, rect, (named, right), head);
    let left = plates(&state_paint, head.board, (named + space::LG, base), right);
    score(
        &state_paint,
        head,
        rect.center().x,
        middle + rise,
        (left, right),
    );
    (clicked.or(pressed), refresh)
}

fn light_said(word: &str, why: &str) -> String {
    match (word, why) {
        ("", "") => "Connected".to_owned(),
        ("", why) => why.to_owned(),
        (word, "") => word.to_owned(),
        (word, why) => format!("{word}. {why}"),
    }
}

pub(crate) fn backdrop(painter: &egui::Painter, rect: Rect, map: Option<&str>) {
    let t = motion::enter(painter.ctx(), egui::Id::new(("header-map", map)), 0.0);
    band(
        painter,
        rect,
        map,
        (150.0 * t).round() as u8,
        &[(0.0, 215), (0.5, 90), (1.0, 140)],
    );
    painter.hline(rect.x_range(), rect.bottom() - 0.5, (1.0, colour::VOID));
}

/// A map's art lit to `light`, under a ramp that is as dark as `shade` says at
/// each share of the width.
pub(crate) fn band(
    painter: &egui::Painter,
    rect: Rect,
    map: Option<&str>,
    light: u8,
    shade: &[(f32, u8)],
) {
    painter.rect_filled(rect, 0, colour::BG_RAISED);
    if let Some(strip) = map.and_then(|m| art::map(painter.ctx(), m)) {
        let texture = strip.size_vec2();
        let band = (texture.x / texture.y) / (rect.width() / rect.height()).max(0.01);
        let band = band.clamp(0.0, 1.0);
        let top = 0.5 - band / 2.0;
        let mut mesh = Mesh::with_texture(strip.id());
        mesh.add_rect_with_uv(
            rect,
            Rect::from_min_max(pos2(0.0, top), pos2(1.0, top + band)),
            Color32::from_gray(light),
        );
        painter.add(Shape::mesh(mesh));
    }
    let mut ramp = Mesh::default();
    for (across, alpha) in shade {
        let x = rect.width().mul_add(*across, rect.left());
        for y in [rect.top(), rect.bottom()] {
            ramp.vertices.push(Vertex {
                pos: pos2(x, y),
                uv: egui::epaint::WHITE_UV,
                color: colour::BG.gamma_multiply_u8(*alpha),
            });
        }
    }
    for at in 1..shade.len() as u32 {
        let from = 2 * (at - 1);
        ramp.add_triangle(from, from + 1, from + 3);
        ramp.add_triangle(from, from + 3, from + 2);
    }
    painter.add(Shape::mesh(ramp));
}

/// The map's name, or Overseer's. Returns where it ends and the bottom of its capitals.
fn title(painter: &egui::Painter, board: &Board, at: egui::Pos2) -> (f32, f32) {
    let (mut start, middle) = (at.x, at.y);
    let name = board.map.as_deref().unwrap_or("Overseer");
    let font = Face::Heavy.at(28.0);
    let galley = painter.layout_job(overseer_ui::text::caps(
        name,
        font.clone(),
        colour::TEXT_STRONG,
    ));
    let caps = galley.mesh_bounds;
    let top = middle - galley.size().y / 2.0;
    if board.map.is_none()
        && let Some(mark) = art::mark(painter.ctx())
    {
        let centre = top + caps.center().y;
        let tall = caps.height() * art::MARK_OVER_CAPS;
        let wide = tall * mark.aspect_ratio();
        let at = Rect::from_min_size(pos2(start, centre - tall / 2.0), vec2(wide, tall));
        let mut mesh = Mesh::with_texture(mark.id());
        mesh.add_rect_with_uv(
            at,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.add(Shape::mesh(mesh));
        start = at.right() + space::MD;
    }
    let drawn = caps_text(
        painter,
        pos2(start, middle),
        Align2::LEFT_CENTER,
        name,
        font,
        colour::TEXT_STRONG,
    );
    (drawn.right(), top + caps.max.y)
}

fn plates(painter: &egui::Painter, board: &Board, (start, base): (f32, f32), limit: f32) -> f32 {
    let mut x = start;
    let state = board
        .state_label
        .as_deref()
        .or(board.state.as_deref())
        .unwrap_or("Waiting");
    for (text, tint, solid) in [
        (
            board.score.is_none().then_some(state),
            colour::TEXT_DIM,
            false,
        ),
        (
            board
                .mode
                .as_deref()
                // With the game closed, the lobby it names isn't one you're in.
                .filter(|_| board.waiting.is_none())
                .filter(|mode| !state.to_lowercase().contains(&mode.to_lowercase())),
            colour::TEXT,
            false,
        ),
        (
            board.side.as_deref(),
            paint::side_tint(board.side.as_deref(), colour::TEXT_STRONG),
            true,
        ),
    ] {
        let Some(text) = text else { continue };
        let width = plate_width(painter, text);
        if x + width > limit {
            break;
        }
        x = plate(painter, x, base, text, tint, solid).right() + space::SM;
    }
    x
}

pub(crate) fn plate(
    painter: &egui::Painter,
    x: f32,
    bottom: f32,
    text: &str,
    tint: Color32,
    solid: bool,
) -> Rect {
    let width = plate_width(painter, text);
    let rect = Rect::from_min_size(pos2(x, bottom - 22.0), vec2(width, 22.0));
    let (fill, ink) = if solid {
        (tint, colour::BG)
    } else {
        (tint.gamma_multiply(0.16), tint)
    };
    painter.add(paint::slant(rect, true, true, fill));
    let _drawn = caps_text(
        painter,
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        paint::label(),
        ink,
    );
    rect
}

fn plate_width(painter: &egui::Painter, text: &str) -> f32 {
    space::XL.mul_add(2.0, caps_width(painter, text, paint::label()))
}

/// The score in the middle, or the lock count during agent select, if there
/// is room for it between the two ends.
fn score(painter: &egui::Painter, head: &Masthead<'_>, centre: f32, middle: f32, ends: (f32, f32)) {
    let (left, right) = ends;
    let board = head.board;
    if let Some(score) = board.score.as_ref() {
        if centre - 90.0 < left || centre + 150.0 > right {
            return;
        }
        let (ally, enemy) = (score.ally.unwrap_or(0), score.enemy.unwrap_or(0));
        let font = Face::Heavy.at(36.0);
        let ours = caps_text(
            painter,
            pos2(centre - space::LG, middle),
            Align2::RIGHT_CENTER,
            &ally.to_string(),
            font.clone(),
            colour::ALLY,
        );
        flare(painter, ours, ally, colour::ALLY, head.still);
        let cut = Rect::from_center_size(pos2(centre, middle), vec2(8.0, 30.0));
        painter.add(paint::slant(
            cut,
            true,
            true,
            colour::TEXT_FAINT.gamma_multiply(0.6),
        ));
        let theirs = caps_text(
            painter,
            pos2(centre + space::LG, middle),
            Align2::LEFT_CENTER,
            &enemy.to_string(),
            font,
            colour::ENEMY,
        );
        flare(painter, theirs, enemy, colour::ENEMY, head.still);
        if let Some(round) = score.round {
            let _drawn = caps_text(
                painter,
                pos2(theirs.right() + space::LG, middle + 2.0),
                Align2::LEFT_CENTER,
                &format!("Round {round}"),
                paint::label(),
                // Brighter than a label usually is, because dim grey on a
                // bright map falls under 4.5 to 1 contrast.
                colour::TEXT,
            );
        }
    } else if let Some(lock) = board.lock_progress.as_ref() {
        let text = format!(
            "{} of {} locked",
            lock.locked.unwrap_or(0),
            lock.total.unwrap_or(0)
        );
        let width = plate_width(painter, &text);
        if centre - width / 2.0 > left && centre + width / 2.0 < right {
            let _plate = plate(
                painter,
                centre - width / 2.0,
                middle + 11.0,
                &text,
                colour::TEXT_STRONG,
                false,
            );
        }
    }
}

/// A glow behind a score digit, for as long as the animator takes to catch up
/// with a new value.
fn flare(painter: &egui::Painter, digit: Rect, value: u32, tint: Color32, still: bool) {
    let id = egui::Id::new(("score", tint.to_array()));
    let target = value as f32;
    let previous = painter.ctx().data(|d| d.get_temp::<f32>(id));
    // A score that falls is a new match, not a round won, so it snaps to the
    // new value without a glow.
    if previous.is_some_and(|p| target < p) || still {
        painter
            .ctx()
            .animate_value_with_time(id.with("eased"), target, 0.0);
    }
    painter.ctx().data_mut(|d| d.insert_temp(id, target));
    // Asking again straight after the snap starts the animation over each
    // frame, and its value can miss the target by a rounding error, which
    // egui reads as still moving and repaints for without end.
    if still {
        return;
    }
    let settled = painter
        .ctx()
        .animate_value_with_time(id.with("eased"), target, motion::MEASURE);
    let strength = (target - settled).abs().min(1.0);
    if strength > 0.01 {
        painter.add(paint::glow(
            digit.center(),
            digit.height() * 1.1,
            tint,
            0.5 * strength,
        ));
    }
}

const RING: f32 = 6.0;

fn ring(painter: &egui::Painter, centre: egui::Pos2, shown: f32) {
    painter.circle_stroke(centre, RING, (2.0, colour::EDGE));
    // Clockwise from the top, as a clock fills.
    let sweep = shown.clamp(0.0, 1.0) * std::f32::consts::TAU;
    let points: Vec<egui::Pos2> = (0..=32)
        .map(|i| {
            let angle = sweep.mul_add(i as f32 / 32.0, -std::f32::consts::FRAC_PI_2);
            centre + RING * vec2(angle.cos(), angle.sin())
        })
        .collect();
    painter.add(Shape::line(
        points,
        egui::Stroke::new(2.0, colour::TEXT_STRONG),
    ));
}

/// Leaves itself out where it would run into the title, which ends at `named`.
fn reading(
    ui: &Ui,
    painter: &egui::Painter,
    rect: Rect,
    (named, right): (f32, f32),
    head: &Masthead<'_>,
) -> f32 {
    let Some(reading) = head.board.reading.as_ref() else {
        return right;
    };
    let now = crate::update::since_epoch().as_secs_f64();
    let left = (reading.done_at - now).max(0.0);
    ui.ctx()
        .request_repaint_after(motion::turn_over(tick(left, head.still)));
    let middle = rect.center().y;
    let when = countdown(left, head.still);
    let games = reading.games.unwrap_or(20);
    let count = format!("{games} Games");
    let words = caps_width(painter, &when, paint::label())
        + space::SM
        + caps_width(painter, &count, paint::label());
    let centre = pos2(right - words - space::MD - RING, middle);
    if centre.x - RING - space::SM < named {
        return right;
    }
    let time = caps_text(
        painter,
        pos2(right, middle),
        Align2::RIGHT_CENTER,
        &when,
        paint::label(),
        colour::TEXT,
    );
    let _what = caps_text(
        painter,
        pos2(time.left() - space::SM, middle),
        Align2::RIGHT_CENTER,
        &count,
        paint::label(),
        colour::TEXT_DIM,
    );
    let id = ui.id().with("reading");
    let shown = if head.still {
        reading.progress
    } else {
        ui.ctx().animate_value_with_time(id, reading.progress, 0.4)
    };
    ring(painter, centre, shown);
    let area = Rect::from_min_max(
        pos2(centre.x - RING - space::SM, middle - 12.0),
        pos2(right, middle + 12.0),
    );
    let hover = ui.interact(area, id, Sense::hover());
    hover.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::ProgressIndicator,
            true,
            format!("Reading {games} games, {when}"),
        )
    });
    if hover.hovered() {
        crate::board::tip::mark_hovered(ui.ctx(), ui.layer_id(), area);
        let pace = if left < 1.0 {
            "The last of them are on their way.".to_owned()
        } else {
            format!("About {when} to go, at the pace Riot allows.")
        };
        crate::board::tip::say_under(
            ui.ctx(),
            id.with("card"),
            area,
            &format!(
                "Reading each player's last {games} games, {:.0}% so far. {pace}",
                reading.progress * 100.0
            ),
        );
    }
    centre.x - RING - space::LG
}

/// How long until the countdown reads differently: its next second, or its
/// next minute when `minutes`, since on Windows' software renderer every tick
/// costs most of a second.
fn tick(left: f64, minutes: bool) -> f64 {
    let step = if minutes { 60.0 } else { 1.0 };
    if left > 0.0 {
        left.rem_euclid(step)
    } else {
        step
    }
}

fn countdown(left: f64, minutes: bool) -> String {
    match left.ceil() {
        s if s < 1.0 => "Finishing".to_owned(),
        s if minutes => format!("{:.0} min", (s / 60.0).ceil()),
        s if s < 60.0 => format!("{s:.0}s"),
        s => format!("{:.0}:{:02.0}", (s / 60.0).floor(), s.rem_euclid(60.0)),
    }
}

/// Leaves its word out where that would run into the title, as its hover says it too.
fn light(painter: &egui::Painter, rect: Rect, (named, light): (f32, &Light), still: bool) -> f32 {
    let Light {
        radius, tint, word, ..
    } = light;
    let wide = caps_width(painter, word, paint::label()) + space::MD + radius + space::LG;
    let fits = named + wide <= rect.right() - space::XL;
    let word = if fits { *word } else { "" };
    let drawn = caps_text(
        painter,
        pos2(rect.right() - space::XL, rect.center().y),
        Align2::RIGHT_CENTER,
        word,
        paint::label(),
        colour::TEXT_DIM,
    );
    let dot = pos2(drawn.left() - space::MD, rect.center().y);
    if !still {
        painter.add(paint::glow(dot, radius * 3.5, *tint, 0.55));
    }
    painter.circle_filled(dot, *radius, *tint);
    dot.x - radius - space::LG
}

#[cfg(test)]
mod tests {
    use egui::{Color32, Rect, pos2, vec2};
    use overseer_core::Board;

    use super::{Light, Masthead, light_said, reading};

    #[test]
    fn a_light_with_no_word_says_why() {
        assert_eq!(light_said("", ""), "Connected");
        assert_eq!(
            light_said("", "VALORANT isn't running."),
            "VALORANT isn't running."
        );
        assert_eq!(light_said("Offline", "No answer."), "Offline. No answer.");
    }

    #[test]
    fn the_light_drops_its_word_before_it_meets_the_title() {
        let light = Light {
            radius: 4.0,
            tint: Color32::WHITE,
            word: "Reconnecting",
            why: String::new(),
        };
        let ctx = egui::Context::default();
        overseer_ui::fonts::install_fonts(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, super::HEIGHT));
            let left = |named: f32| super::light(ui.painter(), rect, (named, &light), true);
            let with_word = left(0.0);
            assert!(left(with_word) < with_word + 1.0, "it just fits");
            assert!(
                left(with_word + 1.0) > with_word + 1.0,
                "only the dot is left"
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn the_countdown_gives_way_to_the_title() {
        let board = Board {
            reading: Some(overseer_core::Reading::default()),
            ..Board::default()
        };
        let head = Masthead {
            board: &board,
            light: Light {
                radius: 4.0,
                tint: Color32::WHITE,
                word: "",
                why: String::new(),
            },
            still: true,
            maximized: false,
            open: None,
            edge: false,
        };
        let ctx = egui::Context::default();
        overseer_ui::fonts::install_fonts(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(520.0, super::HEIGHT));
            let painter = ui.painter().clone();
            let ends = |named: f32| reading(ui, &painter, rect, (named, 300.0), &head);
            assert!(ends(100.0) < 300.0);
            assert!((ends(250.0) - 300.0).abs() < f32::EPSILON, "nothing drawn");
        });
        output.textures_delta.clear();
    }
}
