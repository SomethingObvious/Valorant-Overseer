use egui::{Sense, Stroke, Ui, vec2};
use overseer_core::Atlas;
use overseer_ui::colour;

use super::drawing::Sketch;
use super::shapes::{COLOURS, KINDS, colour_name, ink};
use super::side::{title, words};
use super::{Mode, SPIKE, View, pick};
use crate::controls::{self, Tone};

pub(super) fn show(ui: &mut Ui, atlas: &Atlas, view: &mut View) {
    let map = view.map.clone().unwrap_or_default();
    let Mode::Draw(sketch) = &mut view.mode else {
        return;
    };
    // What was typed is a step of its own, apart from what this press does.
    if ui.input(|i| i.pointer.any_pressed()) && !sketch.held.anything() {
        sketch.remember();
    }
    if sketch.scratch {
        title(ui, "Sandbox", &map);
        words(
            ui,
            "Nothing here is kept, and the lineups are hidden. Draw, or pick an agent and click the map to put them down.",
            colour::TEXT_DIM,
        );
    } else {
        title(ui, "Draw on the Map", &map);
        words(
            ui,
            "Pick a shape and a colour, then drag on the map. Right-click a drawing, hold a finger on it, or press Delete to take it off.",
            colour::TEXT_DIM,
        );
    }
    controls::heading(ui, "Shape");
    ui.horizontal_wrapped(|ui| {
        for (index, (_, name)) in KINDS.iter().enumerate() {
            let on = sketch.kind == index && !sketch.stamping();
            if controls::chip(ui, name, on).clicked() {
                sketch.choose(index);
            }
        }
    });
    if sketch.scratch {
        stamps(ui, atlas, sketch);
    }
    let widened = cone_width(ui, sketch);
    let sized = brush_size(ui, sketch);
    let retyped = lettering(ui, sketch);
    let restyled = sketch.tool() != "erase" && look(ui, sketch);
    let mut changed = widened || restyled || retyped || sized;
    ui.add_space(overseer_ui::space::MD);
    let count = sketch.shapes.len();
    words(
        ui,
        &match count {
            0 => format!("Nothing drawn on {map} yet."),
            1 => format!("1 shape on {map}."),
            n => format!("{n} shapes on {map}."),
        },
        colour::TEXT_FAINT,
    );
    let (more, done) = buttons(ui, sketch, count);
    changed |= more;
    if changed && !sketch.scratch {
        let shapes = sketch.shapes.clone();
        view.drawings.drew(map, shapes);
    }
    if done {
        view.mode = Mode::Browse;
    }
}

fn stamps(ui: &mut Ui, atlas: &Atlas, sketch: &mut Sketch) {
    controls::heading(ui, "Agents");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        let names = std::iter::once(SPIKE).chain(atlas.agents.iter().map(|k| k.name.as_str()));
        for name in names {
            let on = sketch.stamp.as_deref() == Some(name);
            if pick::tile(ui, name, on, None) {
                sketch.stamp = (!on).then(|| name.to_owned());
                sketch.unpick();
            }
        }
    });
}

fn buttons(ui: &mut Ui, sketch: &mut Sketch, count: usize) -> (bool, bool) {
    let (mut changed, mut done) = (false, false);
    // A held shape is known by its place in the list, so nothing leaves the
    // list while a button is down, or before the map has let go of the shape,
    // which is after this in the frame of the release.
    let typing = (ui.ctx().text_edit_focused() && !sketch.untyped)
        || sketch.held.anything()
        || ui.input(|i| i.pointer.any_down());
    let pressed = !typing && ui.input(|i| i.key_pressed(egui::Key::Delete));
    let undo = !typing
        && ui.input_mut(|i| {
            let undo = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Z);
            !i.modifiers.shift && i.consume_shortcut(&undo)
        });
    if (undo || pressed) && sketch.untyped {
        // The box goes, and the next of these keys is for the drawing too.
        ui.memory_mut(egui::Memory::stop_text_input);
    }
    if !typing {
        sketch.remember();
    }
    ui.horizontal_wrapped(|ui| {
        let back = !sketch.history.is_empty();
        if (controls::button(ui, "Undo", Tone::Plain, back).clicked() || undo)
            && let Some(before) = sketch.history.pop()
        {
            sketch.shapes.clone_from(&before);
            sketch.settled = before;
            sketch.unpick();
            sketch.confirm = None;
            changed = true;
        }
        let picked = sketch.picked.filter(|&i| i < count);
        let delete = controls::button(ui, "Delete Shape", Tone::Danger, picked.is_some()).clicked();
        if let Some(index) = picked
            && (delete || pressed)
        {
            sketch.shapes.remove(index);
            sketch.unpick();
            sketch.confirm = None;
            changed = true;
        }
        let armed = controls::is_armed(ui.ctx(), &mut sketch.confirm);
        let clear = if armed {
            "Click Again to Clear"
        } else {
            "Clear All"
        };
        if controls::button(ui, clear, Tone::Danger, count > 0).clicked()
            && controls::pressed_twice(ui.ctx(), &mut sketch.confirm)
        {
            sketch.shapes.clear();
            sketch.unpick();
            changed = true;
        }
        done = controls::button(ui, "Done", Tone::Primary, true).clicked();
    });
    (changed, done)
}

fn picked_kind(sketch: &Sketch) -> Option<&str> {
    sketch
        .picked
        .and_then(|i| sketch.shapes.get(i))
        .map(|s| s.kind.as_str())
}

/// `value` on the slider's own steps, which would otherwise move it there and
/// call that a change in every frame.
pub(super) fn on_step(value: f32, (least, most, step): (f32, f32, f32)) -> f32 {
    ((value / step).round() * step).clamp(least, most)
}

fn slide(ui: &mut Ui, sketch: &Sketch, slider: egui::Slider<'_>) -> egui::Response {
    let slid = ui.add(slider);
    // A drag across the number beside it marks the digits.
    if slid.drag_started() && !slid.has_focus() && !sketch.untyped {
        // Or Ctrl+Z and Delete would go on to the words last typed.
        ui.memory_mut(egui::Memory::stop_text_input);
    }
    slid
}

fn cone_width(ui: &mut Ui, sketch: &mut Sketch) -> bool {
    let cone = picked_kind(sketch) == Some("cone");
    if sketch.tool() != "cone" && !cone {
        return false;
    }
    controls::heading(ui, "Cone Width");
    let mut spread = on_step(sketch.spread, (10.0, 180.0, 5.0));
    let slid = slide(
        ui,
        sketch,
        egui::Slider::new(&mut spread, 10.0..=180.0)
            .suffix("\u{b0}")
            .step_by(5.0),
    );
    slid.widget_info(|| egui::WidgetInfo::slider(true, f64::from(spread), "Cone Width"));
    if !slid.changed() {
        return false;
    }
    sketch.spread = spread;
    if cone && let Some(shape) = sketch.picked.and_then(|i| sketch.shapes.get_mut(i)) {
        shape.spread = spread;
        return true;
    }
    false
}

fn brush_size(ui: &mut Ui, sketch: &mut Sketch) -> bool {
    let stroke = picked_kind(sketch) == Some("brush");
    if sketch.tool() != "brush" && !stroke {
        return false;
    }
    controls::heading(ui, "Brush Size");
    // Shown from 1 to 20, kept as a share of the map so a stroke keeps its
    // look at any window size.
    let mut size = on_step(sketch.width * 400.0, (1.0, 20.0, 1.0));
    let slid = slide(
        ui,
        sketch,
        egui::Slider::new(&mut size, 1.0..=20.0)
            .step_by(1.0)
            .fixed_decimals(0),
    );
    slid.widget_info(|| egui::WidgetInfo::slider(true, f64::from(size), "Brush Size"));
    if !slid.changed() {
        return false;
    }
    sketch.width = size / 400.0;
    if stroke && let Some(shape) = sketch.picked.and_then(|i| sketch.shapes.get_mut(i)) {
        shape.width = sketch.width;
        return true;
    }
    false
}

fn lettering(ui: &mut Ui, sketch: &mut Sketch) -> bool {
    let picked = match picked_kind(sketch) {
        Some("text") => Some(false),
        Some("textbox") => Some(true),
        _ => None,
    };
    let boxed = picked.unwrap_or_else(|| sketch.tool() == "textbox");
    if picked.is_none() && !matches!(sketch.tool(), "text" | "textbox") {
        return false;
    }
    controls::heading(ui, "Words");
    let said = if picked.is_some() {
        &mut sketch.picked_words
    } else {
        &mut sketch.words
    };
    let (typed, longest) = if boxed {
        (controls::notes(ui, said, "Type what the box says"), 400)
    } else {
        let wide = ui.available_width();
        (controls::field(ui, said, "Type the label", wide), 40)
    };
    if let Some((cut, _)) = said.char_indices().nth(longest) {
        said.truncate(cut);
    }
    let words = if boxed { said.trim_end() } else { said.trim() };
    let other = std::mem::take(&mut sketch.other_words);
    if other && sketch.untyped {
        typed.request_focus();
    }
    let elsewhere = !typed.has_focus() && ui.ctx().text_edit_focused();
    if typed.changed() || elsewhere {
        sketch.untyped = false;
    }
    if other && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), typed.id) {
        state.clear_undoer();
        state.store(ui.ctx(), typed.id);
    }

    if typed.changed()
        && picked.is_some()
        && (boxed || !words.is_empty())
        && let Some(shape) = sketch.picked.and_then(|i| sketch.shapes.get_mut(i))
    {
        words.clone_into(&mut shape.text);
        return true;
    }
    false
}

fn look(ui: &mut Ui, sketch: &mut Sketch) -> bool {
    let mut changed = false;
    controls::heading(ui, "Colour");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (index, hex) in COLOURS.iter().enumerate() {
            if swatch(ui, hex, sketch.colour == index).clicked() {
                sketch.colour = index;
                if let Some(shape) = sketch.picked.and_then(|i| sketch.shapes.get_mut(i)) {
                    (*hex).clone_into(&mut shape.colour);
                    changed = true;
                }
            }
        }
    });
    controls::heading(ui, "Opacity");
    let mut percent = on_step(sketch.opacity * 100.0, (10.0, 100.0, 5.0));
    let slid = slide(
        ui,
        sketch,
        egui::Slider::new(&mut percent, 10.0..=100.0)
            .suffix("%")
            .step_by(5.0)
            .fixed_decimals(0),
    );
    slid.widget_info(|| egui::WidgetInfo::slider(true, f64::from(percent), "Opacity"));
    if slid.changed() {
        sketch.opacity = percent / 100.0;
        if let Some(shape) = sketch.picked.and_then(|i| sketch.shapes.get_mut(i)) {
            shape.opacity = sketch.opacity;
            changed = true;
        }
    }
    changed
}

pub(crate) fn swatch(ui: &mut Ui, hex: &str, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect.shrink(3.0), 0, ink(hex));
    if on {
        painter.rect_stroke(
            rect,
            0,
            Stroke::new(2.0, colour::TEXT_STRONG),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_stroke(
            rect,
            0,
            Stroke::new(1.0, colour::TEXT_DIM),
            egui::StrokeKind::Inside,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, colour_name(hex))
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
