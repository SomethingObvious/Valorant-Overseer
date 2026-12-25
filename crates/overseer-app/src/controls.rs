//! Buttons, chips and text boxes in the board's slant, for the screens that
//! take input. egui's own look like a web form next to everything else.

use egui::{Align2, Key, Rect, Response, RichText, Sense, Ui, pos2, vec2};
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{colour, motion, size, space};

use crate::board::paint;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Primary,
    Danger,
}

const HEIGHT: f32 = 24.0;

/// A button waiting for its second press, and how many frames have shown it, up to two.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Armed {
    since: f64,
    shown: u8,
}

/// Whether a button waits for its second press. Asked once a frame, before it's drawn.
// The time counts from the second frame, when the first is on screen, since a
// frame drawn in software can take longer than a double click.
pub(crate) fn is_armed(ctx: &egui::Context, armed: &mut Option<Armed>) -> bool {
    let now = ctx.input(|i| i.time);
    if let Some(waiting) = armed.as_mut().filter(|a| a.shown < 2) {
        waiting.shown = waiting.shown.saturating_add(1);
        waiting.since = now;
        ctx.request_repaint();
    }
    *armed = armed.filter(|a| motion::still_up(ctx, a.since, crate::lineups::ARMED));
    armed.is_some()
}

/// True for the second press of a button that asks twice.
// It counts from half a second after the first, so a double click isn't both.
pub(crate) fn pressed_twice(ctx: &egui::Context, armed: &mut Option<Armed>) -> bool {
    if held(ctx) {
        return false;
    }
    let since = ctx.input(|i| i.time);
    match armed {
        Some(waiting) if since - waiting.since < 0.5 => false,
        Some(_) => {
            *armed = None;
            true
        }
        None => {
            *armed = Some(Armed { since, shown: 0 });
            ctx.request_repaint();
            false
        }
    }
}

// egui takes each repeat of a held Enter or Space for a press.
pub(crate) fn held(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        let pressed = |again: bool| {
            i.events.iter().any(|event| {
                matches!(event, egui::Event::Key { key, pressed: true, repeat, .. }
                    if *repeat == again && matches!(key, Key::Enter | Key::Space))
            })
        };
        pressed(true) && !pressed(false)
    })
}

/// Whether `key` went down in this frame. egui counts each repeat of a held
/// key as a press, which would flip whatever it turns on and off.
pub(crate) fn tapped(i: &egui::InputState, key: Key) -> bool {
    i.events.iter().any(|event| {
        matches!(event, egui::Event::Key { key: hit, pressed: true, repeat: false, .. } if *hit == key)
    })
}

pub(crate) fn width(ui: &Ui, text: &str) -> f32 {
    space::XL.mul_add(2.0, caps_width(ui.painter(), text, paint::label()))
}

pub(crate) fn named(response: &Response, label: &str) {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
}

pub(crate) fn button(ui: &mut Ui, text: &str, tone: Tone, enabled: bool) -> Response {
    let wide = width(ui, text);
    button_wide(ui, text, (tone, enabled), wide)
}

pub(crate) fn button_wide(
    ui: &mut Ui,
    text: &str,
    (tone, enabled): (Tone, bool),
    wide: f32,
) -> Response {
    let painter = ui.painter().clone();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(wide, HEIGHT), sense);
    let hot = enabled && response.hovered();
    let (fill, ink) = match (tone, enabled) {
        (_, false) => (colour::BG_INSET, colour::TEXT_FAINT.gamma_multiply(0.6)),
        (Tone::Primary, true) if hot => (
            colour::TEXT_STRONG.gamma_multiply(0.16),
            colour::TEXT_STRONG,
        ),
        (Tone::Primary, true) => (colour::BG_INSET, colour::TEXT_STRONG),
        (Tone::Danger, true) if hot => (colour::ENEMY, colour::BG),
        (Tone::Danger, true) => (colour::BG_INSET, colour::BAD),
        (Tone::Plain, true) if hot => (colour::BG_HOVER, colour::TEXT_STRONG),
        (Tone::Plain, true) => (colour::BG_INSET, colour::TEXT),
    };
    if ui.is_rect_visible(rect) {
        painter.add(paint::slant(rect, true, true, fill));
        if enabled && tone == Tone::Primary {
            paint::outline(
                &painter,
                paint::slanted(rect.shrink(0.75), true, true),
                (1.5, colour::TEXT_STRONG),
            );
        }
        let _drawn = caps_text(
            &painter,
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            paint::label(),
            ink,
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub(crate) fn select(ui: &mut Ui, text: &str, wide: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(wide, 32.0), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let hot = response.hovered() || open;
        painter.rect(
            rect,
            4.0,
            if hot {
                colour::BG_HOVER
            } else {
                colour::BG_INSET
            },
            egui::Stroke::new(1.0, if hot { colour::TEXT_DIM } else { colour::LINE }),
            egui::StrokeKind::Inside,
        );
        let arrow = pos2(rect.right() - 16.0, rect.center().y);
        let tip = if open { -3.0 } else { 3.0 };
        painter.add(egui::Shape::line(
            vec![
                arrow + vec2(-5.0, -tip),
                arrow + vec2(0.0, tip),
                arrow + vec2(5.0, -tip),
            ],
            egui::Stroke::new(1.5, colour::TEXT_STRONG),
        ));
        let room = Rect::from_min_max(
            rect.min + vec2(12.0, 0.0),
            pos2(rect.right() - 32.0, rect.bottom()),
        );
        let ink = if hot {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        };
        painter.with_clip_rect(room).text(
            room.left_center(),
            Align2::LEFT_CENTER,
            overseer_ui::bidi::in_order(text),
            Face::Body.at(size::BODY),
            ink,
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, text));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn menu_card() -> egui::Frame {
    egui::Frame::NONE
        .fill(colour::BG_RAISED)
        .stroke(egui::Stroke::new(1.0, colour::LINE))
        .corner_radius(6)
        .inner_margin(4)
}

pub(crate) fn menu_row(ui: &mut Ui, text: &str, on: bool, wide: f32) -> Response {
    let (rect, row) = ui.allocate_exact_size(vec2(wide, 26.0), Sense::click());
    let row = row.on_hover_cursor(egui::CursorIcon::PointingHand);
    row.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, text));
    let painter = ui.painter();
    if row.hovered() {
        painter.rect_filled(rect, 4.0, colour::BG_HOVER);
    } else if on {
        painter.rect_filled(rect, 4.0, colour::BG_SELECTED);
    }
    if on {
        let mark =
            Rect::from_center_size(pos2(rect.left() + 4.0, rect.center().y), vec2(3.0, 14.0));
        painter.rect_filled(mark, 1.5, colour::TEXT_STRONG);
    }
    let ink = if on || row.hovered() {
        colour::TEXT_STRONG
    } else {
        colour::TEXT
    };
    painter.text(
        rect.left_center() + vec2(12.0, 0.0),
        Align2::LEFT_CENTER,
        overseer_ui::bidi::in_order(text),
        Face::Body.at(size::BODY),
        ink,
    );
    row
}

pub(crate) fn chip_width(ui: &Ui, text: &str) -> f32 {
    space::LG.mul_add(2.0, caps_width(ui.painter(), text, paint::label()))
}

pub(crate) fn chip(ui: &mut Ui, text: &str, on: bool) -> Response {
    let painter = ui.painter().clone();
    let wide = chip_width(ui, text);
    let (rect, response) = ui.allocate_exact_size(vec2(wide, HEIGHT), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if on {
            colour::TEXT_STRONG
        } else if response.hovered() {
            colour::BG_HOVER
        } else {
            colour::BG_INSET
        };
        painter.add(paint::slant(rect, true, true, fill));
        if !on {
            paint::chip_edge(&painter, rect, colour::EDGE);
        }
        let _drawn = caps_text(
            &painter,
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            paint::label(),
            if on { colour::BG } else { colour::TEXT_DIM },
        );
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, text));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn word_chip(ui: &mut Ui, text: &str, on: bool) -> Response {
    let painter = ui.painter().clone();
    let wide = chip_width(ui, text);
    let (rect, response) = ui.allocate_exact_size(vec2(wide, HEIGHT), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() {
            colour::BG_HOVER
        } else {
            colour::BG_INSET
        };
        painter.add(paint::slant(rect, true, true, fill));
        paint::chip_edge(&painter, rect, if on { colour::EDGE } else { colour::LINE });
        let ink = if on { colour::TEXT } else { colour::HINT };
        let drawn = caps_text(
            &painter,
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            paint::label(),
            ink,
        );
        if !on {
            painter.hline(drawn.x_range(), drawn.center().y, (1.0, ink));
        }
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, text));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn chip_with(
    ui: &mut Ui,
    icon: Option<&egui::TextureHandle>,
    text: &str,
    on: bool,
) -> Response {
    let painter = ui.painter().clone();
    let room = if icon.is_some() {
        14.0 + space::SM
    } else {
        0.0
    };
    let wide = chip_width(ui, text) + room;
    let (rect, response) = ui.allocate_exact_size(vec2(wide, HEIGHT), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if on {
            colour::TEXT_STRONG
        } else if response.hovered() {
            colour::BG_HOVER
        } else {
            colour::BG_INSET
        };
        let ink = if on { colour::BG } else { colour::TEXT };
        painter.add(paint::slant(rect, true, true, fill));
        if !on {
            paint::chip_edge(&painter, rect, colour::EDGE);
        }
        if let Some(icon) = icon {
            painter.image(
                icon.id(),
                Rect::from_center_size(
                    pos2(rect.left() + space::LG + 7.0, rect.center().y),
                    vec2(14.0, 14.0),
                ),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                ink,
            );
        }
        let _drawn = caps_text(
            &painter,
            pos2(rect.left() + space::LG + room, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            paint::label(),
            ink,
        );
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, text));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(space::MD);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XL), Sense::hover());
    if ui.is_rect_visible(rect) {
        let _drawn = caps_text(
            ui.painter(),
            pos2(rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            text,
            paint::label(),
            colour::TEXT_FAINT,
        );
    }
}

pub(crate) fn field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    // An id counted from the widgets before it changes when one of them comes
    // or goes, and the box loses the keyboard in the middle of a word.
    let id = ui.make_persistent_id(("field", hint));
    let (rect, _response) = ui.allocate_exact_size(vec2(width, HEIGHT + 2.0), Sense::hover());
    ui.painter()
        .add(paint::slant(rect, false, true, colour::BG_INSET));
    let edit = egui::TextEdit::singleline(text)
        .id(id)
        .frame(egui::Frame::NONE)
        .vertical_align(egui::Align::Center)
        .font(Face::Body.at(size::BODY))
        .hint_text(hint_text(hint));
    let response = ui.put(rect.shrink2(vec2(space::MD, 2.0)), edit);
    underline(ui, rect, &response);
    response
}

pub(crate) fn notes(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    let id = ui.make_persistent_id(("notes", hint));
    notes_named(ui, text, hint, id)
}

pub(crate) fn notes_named(ui: &mut Ui, text: &mut String, hint: &str, id: egui::Id) -> Response {
    let plate = ui.painter().add(egui::Shape::Noop);
    let margin = egui::Margin::symmetric(space::MD as i8, space::SM as i8);
    let response = ui.add(
        egui::TextEdit::multiline(text)
            .id(id)
            .frame(egui::Frame::NONE.inner_margin(margin))
            .desired_width(f32::INFINITY)
            .desired_rows(1)
            .min_size(vec2(0.0, HEIGHT * 3.0))
            .font(Face::Body.at(size::BODY))
            .hint_text(hint_text(hint)),
    );
    let rect = response.rect;
    ui.painter()
        .set(plate, paint::slant(rect, false, true, colour::BG_INSET));
    underline(ui, rect, &response);
    response
}

fn underline(ui: &Ui, rect: Rect, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_filled(
            Rect::from_min_size(
                pos2(rect.left(), rect.bottom() - 2.0),
                vec2(rect.width() - 6.0, 2.0),
            ),
            0,
            colour::TEXT_STRONG,
        );
    }
}

fn hint_text(hint: &str) -> RichText {
    RichText::new(hint)
        .color(colour::HINT)
        .font(Face::Body.at(size::BODY))
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, Modifiers, RawInput};

    use super::{Armed, is_armed, pressed_twice};

    /// A frame at `time` with the button in it, pressed or not.
    fn frame(
        ctx: &egui::Context,
        time: f64,
        events: Vec<Event>,
        press: bool,
        armed: &mut Option<Armed>,
    ) -> bool {
        let mut done = false;
        let input = RawInput {
            time: Some(time),
            events,
            ..RawInput::default()
        };
        let mut drawn = ctx.run_ui(input, |ui| {
            let _asking = is_armed(ui.ctx(), armed);
            done = press && pressed_twice(ui.ctx(), armed);
        });
        drawn.textures_delta.clear();
        done
    }

    #[test]
    fn a_double_click_is_one_press() {
        let ctx = egui::Context::default();
        let mut armed = None;
        let mut at = |time: f64, press: bool| frame(&ctx, time, Vec::new(), press, &mut armed);
        assert!(!at(10.0, true));
        assert!(!at(10.1, false));
        assert!(!at(10.2, true), "still the same press");
        assert!(at(11.0, true));
        assert!(!at(11.1, true), "the next one starts over");
        assert!(!at(11.2, false) && !at(11.3, false));
        assert!(!at(17.0, true), "too late, so it asks again");
        assert!(!at(17.1, false) && !at(17.2, false));
        assert!(at(18.0, true));
    }

    #[test]
    fn a_double_click_over_slow_frames_is_one_press() {
        let ctx = egui::Context::default();
        let mut armed = None;
        assert!(!frame(&ctx, 10.0, Vec::new(), true, &mut armed));
        assert!(!frame(&ctx, 10.7, Vec::new(), true, &mut armed));
        assert!(!frame(&ctx, 11.4, Vec::new(), true, &mut armed));
        assert!(frame(&ctx, 12.1, Vec::new(), true, &mut armed));
    }

    #[test]
    fn a_held_key_is_one_press() {
        let ctx = egui::Context::default();
        let mut armed = None;
        let key = |pressed: bool| {
            vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]
        };
        for tick in 0..30 {
            let time = f64::from(tick).mul_add(0.1, 10.0);
            assert!(!frame(&ctx, time, key(true), true, &mut armed), "{time}");
        }
        assert!(!frame(&ctx, 13.1, key(false), false, &mut armed));
        assert!(frame(&ctx, 13.2, key(true), true, &mut armed));
        assert!(!frame(&ctx, 13.3, key(true), true, &mut armed));
        assert_eq!(armed, None, "the end of a press doesn't ask again");
    }
}
