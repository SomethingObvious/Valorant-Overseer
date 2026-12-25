//! Drawing on the map with the tools.

use egui::{Pos2, Rect, Response, Stroke, Ui, vec2};
use overseer_ui::colour;

use super::cut_off;
use crate::lineups::drawing::{Held, Sketch};
use crate::lineups::shapes::{self, Square};
use crate::lineups::{Mode, View};

const MOST_POINTS: usize = 4000;

pub(super) const DOT: f32 = 5.0;
const GRIP: f32 = 4.0;

// In seconds. egui's own long touch never comes, since it goes by the time a
// click may take, and that has no end here.
const LONG_TOUCH: f64 = 0.8;

pub(super) fn draw(
    ui: &Ui,
    painter: &egui::Painter,
    square: Square,
    response: &Response,
    view: &mut View,
) {
    let map = view.map.clone().unwrap_or_default();
    let Mode::Draw(sketch) = &mut view.mode else {
        return;
    };
    let changed = if sketch.tool() == "erase" {
        let_go(sketch);
        erase(sketch, square, response)
    } else {
        edit(ui, painter, square, response, sketch)
    };
    if changed {
        sketch.confirm = None;
        if !sketch.scratch {
            let shapes = sketch.shapes.clone();
            view.drawings.drew(map, shapes);
        }
    }
}

/// Every tool but the eraser, true once a shape has changed.
fn edit(
    ui: &Ui,
    painter: &egui::Painter,
    square: Square,
    response: &Response,
    sketch: &mut Sketch,
) -> bool {
    if response.drag_started() || response.clicked() {
        // Or Ctrl+Z and Delete would go on to the words last typed.
        ui.memory_mut(egui::Memory::stop_text_input);
        // A box with nothing in it yet gets it back.
        sketch.other_words |= sketch.untyped;
    }
    // A right click ends a drag in the same frame.
    let held = sketch.held.anything();
    if ui.input(|i| i.pointer.any_pressed()) {
        sketch.finger = ui.input(|i| {
            let origin = i.pointer.press_origin();
            origin.filter(|_| i.events.iter().any(starts_touch))
        });
    }
    let spent = matches!(sketch.held, Held::Spent);
    if !spent && cut_off(ui, response) {
        let_go(sketch);
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && !spent
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        take_hold(sketch, square, origin);
    }
    let at = response.interact_pointer_pos();
    let clicked = at.filter(|_| response.clicked() && !spent);
    let mut changed = clicked.is_some_and(|at| click(sketch, square, at));
    // A finger or a pen has no latest position in the frame it lets go.
    let hover = ui.input(|i| i.pointer.interact_pos());
    let now = hover.map(|at| shapes::spot(square, at));
    let stopped = response.drag_stopped();
    changed |= shift(sketch, square, now, stopped);
    changed |= resize(sketch, square, hover, stopped);
    changed |= brush(painter, sketch, square, now, stopped);
    changed |= stretch(painter, sketch, square, now, stopped);
    if response.secondary_clicked() && !held {
        changed |= at.is_some_and(|at| take_off(sketch, square, at));
    }
    if !spent
        && let Some(from) = sketch.finger
        && long_touch(ui, response)
        && grip_on(square, sketch, from).is_none()
        && take_off(sketch, square, from)
    {
        sketch.held = Held::Spent;
        changed = true;
        // The map was painted before this, with the shape still on it.
        ui.ctx().request_repaint();
    }
    if spent && !ui.input(|i| i.pointer.any_down()) {
        sketch.held = Held::Nothing;
    }
    dots(painter, square, sketch);
    pointer(ui, square, sketch, hover.filter(|_| response.hovered()));
    changed
}

const fn starts_touch(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Touch {
            phase: egui::TouchPhase::Start,
            ..
        }
    )
}

/// Whether a press on the map has been still for [`LONG_TOUCH`] seconds.
fn long_touch(ui: &Ui, response: &Response) -> bool {
    if !response.is_pointer_button_down_on() || response.dragged() {
        return false;
    }
    let Some(since) = ui.input(|i| Some(i.time - i.pointer.press_start_time()?)) else {
        return false;
    };
    if since < LONG_TOUCH {
        let left = std::time::Duration::from_secs_f64(LONG_TOUCH - since);
        ui.ctx().request_repaint_after(left);
    }
    since >= LONG_TOUCH
}

/// Picks the shape whose dot is at `at`, or puts down a stamp or a label.
fn click(sketch: &mut Sketch, square: Square, at: Pos2) -> bool {
    if grip_on(square, sketch, at).is_some() {
    } else if let Some(index) = dot_at(square, &sketch.shapes, at) {
        sketch.pick(index);
    } else if sketch.stamping() || (sketch.lettering() && !sketch.label().is_empty()) {
        let spot = shapes::spot(square, at);
        sketch.shapes.push(sketch.drawing(spot, spot));
        pick_placed(sketch);
        return true;
    } else {
        sketch.unpick();
    }
    false
}

fn take_off(sketch: &mut Sketch, square: Square, at: Pos2) -> bool {
    let Some(index) = shape_at(square, &sketch.shapes, at) else {
        return false;
    };
    sketch.shapes.remove(index);
    sketch.unpick();
    true
}

/// Shows the shape being drawn, and puts it down once it is let go.
fn stretch(
    painter: &egui::Painter,
    sketch: &mut Sketch,
    square: Square,
    now: Option<[f32; 2]>,
    stopped: bool,
) -> bool {
    let (&Held::Shape(start), Some(end)) = (&sketch.held, now) else {
        return false;
    };
    let put = sketch.stamping() || sketch.lettering();
    let drawn = sketch.drawing(if put { end } else { start }, end);
    shapes::paint(painter, square, &drawn);
    if !stopped {
        return false;
    }
    sketch.held = Held::Nothing;
    let placed = put || shapes::long_enough(square, start, end);
    if placed {
        sketch.shapes.push(drawn);
        pick_placed(sketch);
    }
    placed
}

fn erase(sketch: &mut Sketch, square: Square, response: &Response) -> bool {
    let Some(at) = response
        .interact_pointer_pos()
        .filter(|_| response.clicked() || response.dragged())
    else {
        return false;
    };
    let before = sketch.shapes.len();
    let mut from = at - response.drag_delta();
    if response.clicked() || response.drag_started() {
        from = response
            .ctx
            .input(|i| i.pointer.press_origin())
            .unwrap_or(at);
        let top = sketch.shapes.iter();
        if let Some(index) = top.rev().position(|s| shapes::hit(square, s, from)) {
            sketch.shapes.remove(before - 1 - index);
        }
    }
    // What lies under one that was just taken off stays, until the pointer
    // comes onto it from outside.
    if response.dragged() {
        sketch
            .shapes
            .retain(|s| shapes::hit(square, s, from) || !shapes::hit(square, s, at));
    }
    if sketch.shapes.len() == before {
        return false;
    }
    sketch.unpick();
    true
}

fn take_hold(sketch: &mut Sketch, square: Square, origin: Pos2) {
    if let Some((index, grip)) = grip_on(square, sketch, origin) {
        if let Some(shape) = sketch.shapes.get(index)
            && let Some(&corner) = shapes::grips(shape).get(grip)
        {
            let off = shapes::at(square, corner) - origin;
            sketch.held = Held::Grip(index, grip, off, shape.clone());
        }
        return;
    }
    match dot_at(square, &sketch.shapes, origin) {
        Some(index) => {
            if let Some(shape) = sketch.shapes.get(index) {
                sketch.held = Held::Dot(index, shapes::spot(square, origin), shape.clone());
            }
            sketch.pick(index);
        }
        None if sketch.lettering() && sketch.label().is_empty() => {}
        None if sketch.tool() == "brush" => {
            sketch.held = Held::Stroke(vec![shapes::spot(square, origin)]);
        }
        None => sketch.held = Held::Shape(shapes::spot(square, origin)),
    }
}

/// Drops what is held and puts the shape back where it was.
pub(super) fn let_go(sketch: &mut Sketch) {
    if let Held::Dot(index, _, was) | Held::Grip(index, _, _, was) =
        std::mem::take(&mut sketch.held)
        && let Some(shape) = sketch.shapes.get_mut(index)
    {
        *shape = was;
    }
}

fn brush(
    painter: &egui::Painter,
    sketch: &mut Sketch,
    square: Square,
    now: Option<[f32; 2]>,
    stopped: bool,
) -> bool {
    let Held::Stroke(points) = &mut sketch.held else {
        return false;
    };
    let (Some(&first), Some(&(mut last))) = (points.first(), points.last()) else {
        return false;
    };
    if let Some(to) = now
        && points.len() < MOST_POINTS
        && shapes::at(square, last).distance(shapes::at(square, to)) >= 2.0
    {
        points.push(to);
        last = to;
    }
    let drawn = sketch.drawing(first, last);
    shapes::paint(painter, square, &drawn);
    if !stopped {
        return false;
    }
    sketch.held = Held::Nothing;
    let (low, high) = drawn
        .points
        .iter()
        .fold(([1.0_f32; 2], [0.0_f32; 2]), |(l, h), p| {
            (
                [l[0].min(p[0]), l[1].min(p[1])],
                [h[0].max(p[0]), h[1].max(p[1])],
            )
        });
    if drawn.points.len() < 2 || !shapes::long_enough(square, low, high) {
        return false;
    }
    sketch.shapes.push(drawn);
    sketch.picked = sketch.shapes.len().checked_sub(1);
    sketch.untyped = false;
    true
}

fn shift(sketch: &mut Sketch, square: Square, now: Option<[f32; 2]>, stopped: bool) -> bool {
    let (Held::Dot(index, [fx, fy], was), Some([x, y])) = (&sketch.held, now) else {
        return false;
    };
    if let Some(shape) = sketch.shapes.get_mut(*index) {
        *shape = shapes::moved(was, [x - fx, y - fy]);
    }
    if stopped {
        // A click that slipped picks it and nothing more.
        let went = shapes::long_enough(square, [*fx, *fy], [x, y]);
        let whole = went && placed_whole(was);
        sketch.held = Held::Nothing;
        if whole {
            sketch.unpick();
        }
    }
    stopped
}

fn resize(sketch: &mut Sketch, square: Square, now: Option<Pos2>, stopped: bool) -> bool {
    let (Held::Grip(index, grip, off, was), Some(now)) = (&sketch.held, now) else {
        return false;
    };
    let to = shapes::spot(square, now + *off);
    let bigger = shapes::resized(was, *grip, to);
    if let Some(shape) = sketch.shapes.get_mut(*index)
        && shapes::long_enough(square, bigger.a, bigger.b)
    {
        *shape = bigger;
    }
    if stopped {
        sketch.held = Held::Nothing;
    }
    stopped
}

/// Picks the shape just put down, so its look can still be changed, but not a
/// label, or the next one would rename it. A text box is typed into once it
/// is down, and takes what was typed before that with it.
fn pick_placed(sketch: &mut Sketch) {
    let Some(index) = sketch.shapes.len().checked_sub(1) else {
        return;
    };
    match sketch.tool() {
        "text" | "stamp" => sketch.unpick(),
        "textbox" => {
            sketch.words.clear();
            sketch.pick(index);
        }
        _ => {
            sketch.picked = Some(index);
            sketch.untyped = false;
        }
    }
}

/// Whether a shape has nothing left to set once it is where it goes.
fn placed_whole(shape: &overseer_core::Drawing) -> bool {
    match shape.kind.as_str() {
        "text" | "stamp" => true,
        "textbox" => !shape.text.is_empty(),
        _ => false,
    }
}

fn shape_at(square: Square, shapes: &[overseer_core::Drawing], at: Pos2) -> Option<usize> {
    let under = || shapes.iter().rposition(|s| shapes::hit(square, s, at));
    // All of a stamp counts as its dot, also where something lies over it.
    let dot = dot_at(square, shapes, at);
    dot.filter(|&i| shapes.get(i).is_some_and(|s| s.kind != "stamp"))
        .or_else(under)
}

/// The shape whose dot is nearest to `at`, and the top one of two as near.
fn dot_at(square: Square, shapes: &[overseer_core::Drawing], at: Pos2) -> Option<usize> {
    let far = |s: &overseer_core::Drawing| shapes::handle(square, s).distance(at);
    let on = |s: &overseer_core::Drawing| match s.kind.as_str() {
        "stamp" => shapes::hit(square, s, at),
        _ => far(s) <= DOT + 4.0,
    };
    let near = shapes.iter().enumerate().rev().filter(|(_, s)| on(s));
    near.min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
        .map(|(index, _)| index)
}

fn grip_on(square: Square, sketch: &Sketch, at: Pos2) -> Option<(usize, usize)> {
    let index = sketch.picked?;
    let shape = sketch.shapes.get(index)?;
    // One as near as the dot is under it, like a text box's own corner.
    let dot = shapes::handle(square, shape).distance(at);
    shapes::grips(shape)
        .iter()
        .map(|&g| shapes::at(square, g).distance(at))
        .enumerate()
        .filter(|(_, far)| *far < dot && *far <= GRIP + 8.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(grip, _)| (index, grip))
}

fn dots(painter: &egui::Painter, square: Square, sketch: &Sketch) {
    for (index, shape) in sketch.shapes.iter().enumerate() {
        let picked = sketch.picked == Some(index);
        if shape.kind == "stamp" {
            if picked {
                painter.rect_stroke(
                    shapes::stamp(square, shapes::at(square, shape.a)).expand(4.0),
                    0,
                    Stroke::new(1.5, colour::TEXT_STRONG),
                    egui::StrokeKind::Outside,
                );
            }
            continue;
        }
        let fill = if picked {
            shapes::ink(&shape.colour)
        } else {
            colour::VOID.gamma_multiply(0.85)
        };
        let at = shapes::handle(square, shape);
        painter.circle(at, DOT, fill, Stroke::new(1.5, colour::TEXT_STRONG));
        if !picked {
            continue;
        }
        for grip in shapes::grips(shape) {
            // The dot of a text box is on one of its corners.
            if shapes::at(square, grip).distance(at) <= DOT {
                continue;
            }
            let spot =
                Rect::from_center_size(shapes::at(square, grip), vec2(GRIP * 2.0, GRIP * 2.0));
            painter.rect(
                spot,
                1.0,
                colour::TEXT_STRONG,
                Stroke::new(1.5, colour::VOID),
                egui::StrokeKind::Outside,
            );
        }
    }
}

fn pointer(ui: &Ui, square: Square, sketch: &Sketch, hover: Option<Pos2>) {
    let gripped = match sketch.held {
        // Resizing puts the corner being dragged at the far end of the shape.
        Held::Grip(index, ..) => Some((index, 2)),
        _ => hover.and_then(|at| grip_on(square, sketch, at)),
    };
    if matches!(sketch.held, Held::Dot(..)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if let Some((index, grip)) = gripped {
        ui.ctx()
            .set_cursor_icon(grip_cursor(sketch.shapes.get(index), grip, square.turn));
    } else if hover.is_some_and(|at| dot_at(square, &sketch.shapes, at).is_some()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
}

fn grip_cursor(shape: Option<&overseer_core::Drawing>, grip: usize, turn: u8) -> egui::CursorIcon {
    let Some(shape) = shape.filter(|s| matches!(s.kind.as_str(), "rect" | "oval" | "textbox"))
    else {
        return egui::CursorIcon::Move;
    };
    let ([ax, ay], [bx, by]) = (shape.a, shape.b);
    let leans = ((bx - ax) * (by - ay) >= 0.0) == turn.is_multiple_of(2);
    if grip.is_multiple_of(2) == leans {
        egui::CursorIcon::ResizeNwSe
    } else {
        egui::CursorIcon::ResizeNeSw
    }
}

#[cfg(test)]
mod tests {
    use crate::lineups::drawing::{Held, Sketch};
    use crate::lineups::plan::testing::{BIG, close};
    use crate::lineups::plan::{Mode, Square, View};
    use crate::lineups::shapes::{self, KINDS};
    use egui::{Pos2, Rect, pos2, vec2};
    use overseer_core::Atlas;

    #[test]
    fn a_small_shape_moves_by_its_dot_and_grows_by_its_nearest_square() {
        let mut sketch = View::default().sketch(&Atlas::default());
        sketch.shapes = vec![
            overseer_core::Drawing {
                b: [0.209, 0.2],
                ..a_shape("circle", "")
            },
            overseer_core::Drawing {
                a: [0.3, 0.4],
                b: [0.4, 0.408],
                ..a_shape("rect", "")
            },
        ];
        sketch.pick(0);
        super::take_hold(&mut sketch, BIG, pos2(200.0, 200.0));
        assert!(matches!(sketch.held, Held::Dot(..)));
        super::let_go(&mut sketch);
        sketch.pick(1);
        super::take_hold(&mut sketch, BIG, pos2(400.0, 408.0));
        assert!(matches!(sketch.held, Held::Grip(1, 2, ..)));
    }

    #[test]
    fn picking_a_shape_keeps_what_was_typed_for_the_next() {
        let mut sketch = View::default().sketch(&Atlas::default());
        let tool = |name: &str| KINDS.iter().position(|(kind, _)| *kind == name);
        sketch.choose(tool("textbox").unwrap());
        "Smoke first".clone_into(&mut sketch.words);
        sketch.shapes.push(a_shape("textbox", "Smoke first"));
        super::pick_placed(&mut sketch);
        assert_eq!(sketch.picked, Some(0));
        sketch.unpick();
        assert_eq!(sketch.drawing([0.6, 0.6], [0.8, 0.8]).text, "");

        sketch.pick(0);
        sketch.choose(tool("text").unwrap());
        assert_eq!(sketch.picked, None, "typing would rewrite the box");
        "Flash".clone_into(&mut sketch.words);
        sketch.shapes.push(a_shape("text", "Smoke"));
        sketch.pick(1);
        assert_eq!(sketch.label(), "Smoke");
        sketch.unpick();
        assert_eq!(sketch.label(), "Flash");
    }

    #[test]
    fn the_nearest_dot_is_taken() {
        let rect = overseer_core::Drawing {
            a: [0.1, 0.1],
            b: [0.31, 0.31],
            ..a_shape("rect", "")
        };
        let shapes = [a_shape("circle", ""), rect.clone(), rect];
        let at = |x: f32| super::dot_at(BIG, &shapes, pos2(x, x));
        assert_eq!((at(200.0), at(205.0)), (Some(0), Some(2)));
    }

    #[test]
    fn a_right_click_finds_what_lies_over_a_stamp() {
        let stamp = overseer_core::Drawing {
            a: [0.3, 0.25],
            ..a_shape("stamp", "Viper")
        };
        let shapes = [stamp.clone(), a_shape("textbox", "Smoke")];
        let at = pos2(300.0, 250.0);
        assert_eq!(super::shape_at(BIG, &shapes, at), Some(1));
        assert_eq!(super::shape_at(BIG, &[stamp], at), Some(0));
    }

    #[test]
    fn a_corner_keeps_its_distance_from_the_pointer() {
        let mut sketch = View::default().sketch(&Atlas::default());
        sketch.shapes = vec![overseer_core::Drawing {
            b: [0.5, 0.5],
            ..a_shape("rect", "")
        }];
        sketch.pick(0);
        super::take_hold(&mut sketch, BIG, pos2(507.0, 507.0));
        super::resize(&mut sketch, BIG, Some(pos2(507.0, 507.0)), false);
        let far = |sketch: &Sketch| sketch.shapes.first().map(|s| s.b);
        assert!(close(far(&sketch), [0.5, 0.5]));
        super::resize(&mut sketch, BIG, Some(pos2(607.0, 507.0)), true);
        assert!(close(far(&sketch), [0.6, 0.5]));

        super::take_hold(&mut sketch, BIG, pos2(607.0, 507.0));
        super::resize(&mut sketch, BIG, Some(pos2(1100.0, 507.0)), true);
        assert!(
            close(far(&sketch), [1.0, 0.5]),
            "it stops short of the edge"
        );
    }

    /// The map alone, with `shapes` on it and the tool `kind` picked.
    fn canvas(
        kind: &str,
        shapes: Vec<overseer_core::Drawing>,
    ) -> egui_kittest::Harness<'static, View> {
        let mut view = View::default();
        let mut sketch = view.sketch(&Atlas::default());
        sketch.choose(KINDS.iter().position(|(k, _)| *k == kind).unwrap());
        sketch.shapes = shapes;
        view.mode = Mode::Draw(Box::new(sketch));
        let square = Square {
            rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 500.0)),
            turn: 0,
        };
        let shot = egui_kittest::Harness::builder()
            .with_size(vec2(500.0, 500.0))
            .build_ui_state(
                move |ui, view: &mut View| {
                    let map = ui.allocate_rect(*square, egui::Sense::click_and_drag());
                    super::draw(ui, ui.painter(), square, &map, view);
                },
                view,
            );
        shot.ctx
            .options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
        shot
    }

    type Shot<'a> = egui_kittest::Harness<'a, View>;

    fn left(shot: &Shot<'_>) -> Vec<String> {
        let Mode::Draw(sketch) = &shot.state().mode else {
            panic!("the drawing should still be open");
        };
        sketch.shapes.iter().map(|s| s.kind.clone()).collect()
    }

    fn touch(phase: egui::TouchPhase, pos: Pos2) -> egui::Event {
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos,
            force: None,
        }
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn press(shot: &mut Shot<'_>, at: Pos2, finger: bool) {
        // The window hands a touch and its press over in one frame, where the
        // harness gives every event a frame of its own.
        let events = &mut shot.input_mut().events;
        if finger {
            events.push(touch(egui::TouchPhase::Start, at));
        }
        events.extend([egui::Event::PointerMoved(at), button(at, true)]);
        shot.step();
    }

    fn rest(shot: &mut Shot<'_>, seconds: f32) {
        let frames = (seconds / shot.ctx.input(|i| i.predicted_dt)) as usize;
        for _frame in 0..frames {
            shot.step();
        }
    }

    fn lift(shot: &mut Shot<'_>, at: Pos2, finger: bool) {
        if finger {
            shot.event(touch(egui::TouchPhase::End, at));
        }
        shot.event(button(at, false));
        shot.step();
        shot.step();
    }

    fn sketch<'a>(shot: &'a mut Shot<'_>) -> &'a mut Sketch {
        let Mode::Draw(sketch) = &mut shot.state_mut().mode else {
            panic!("the drawing should still be open");
        };
        sketch
    }

    #[test]
    fn a_finger_held_on_a_shape_takes_it_off() {
        let at = pos2(180.0, 130.0);
        let hold = |finger: bool, stuck: bool, seconds: f32| {
            let mut shot = canvas("text", vec![a_shape("rect", "")]);
            "Smoke".clone_into(&mut sketch(&mut shot).words);
            if stuck {
                shot.event(touch(egui::TouchPhase::Start, pos2(5.0, 5.0)));
            }
            shot.step();
            press(&mut shot, at, finger);
            rest(&mut shot, seconds);
            lift(&mut shot, at, finger);
            left(&shot)
        };
        assert_eq!(
            hold(true, false, 1.5),
            Vec::<String>::new(),
            "and puts nothing down"
        );
        assert_eq!(hold(true, false, 0.3), ["rect", "text"], "a tap");
        assert_eq!(hold(false, false, 1.5), ["rect", "text"], "a slow click");
        assert_eq!(
            hold(false, true, 1.5),
            ["rect", "text"],
            "a slow click, with a touch Windows never ended"
        );
    }

    #[test]
    fn a_hold_goes_by_where_the_finger_came_down() {
        let mut shot = canvas("rect", nested());
        shot.step();
        let square = Square {
            rect: shot.ctx.content_rect(),
            turn: 0,
        };
        let edge = (0..500_u16)
            .map(|x| pos2(f32::from(x), 250.0))
            .find(|at| super::shape_at(square, &nested(), *at).is_some())
            .expect("the rectangle should be under some of these");
        let beside = edge - vec2(3.0, 0.0);
        press(&mut shot, beside, true);
        rest(&mut shot, 1.0);
        shot.event(egui::Event::PointerMoved(edge + vec2(2.0, 0.0)));
        shot.step();
        assert_eq!(left(&shot).len(), 2, "it came down beside the shape");
        lift(&mut shot, edge, true);

        sketch(&mut shot).pick(1);
        shot.step();
        let shape = nested().pop().unwrap();
        let corner = shapes::grips(&shape).get(2).copied().unwrap();
        let corner = shapes::at(square, corner);
        press(&mut shot, corner, true);
        rest(&mut shot, 1.5);
        assert_eq!(left(&shot).len(), 2, "it came down on a square");
    }

    #[test]
    fn a_hold_ends_when_the_eraser_is_picked() {
        let mut shot = canvas("rect", vec![a_shape("rect", "")]);
        let at = pos2(180.0, 130.0);
        shot.step();
        press(&mut shot, at, true);
        rest(&mut shot, 1.0);
        assert_eq!(left(&shot), Vec::<String>::new());
        assert!(sketch(&mut shot).held.anything(), "the press is spent");
        let eraser = KINDS.iter().position(|(kind, _)| *kind == "erase").unwrap();
        sketch(&mut shot).choose(eraser);
        shot.step();
        assert!(!sketch(&mut shot).held.anything(), "Ctrl+Z works again");
    }

    fn nested() -> Vec<overseer_core::Drawing> {
        let boxed = |kind: &str, a: f32, b: f32| overseer_core::Drawing {
            a: [a, a],
            b: [b, b],
            ..a_shape(kind, "")
        };
        vec![boxed("rect", 0.1, 0.9), boxed("textbox", 0.4, 0.6)]
    }

    #[test]
    fn the_eraser_takes_one_drawing_and_not_the_ones_under_it() {
        for slip in [0.0, 9.0] {
            let mut shot = canvas("erase", nested());
            let at = pos2(250.0, 250.0);
            shot.hover_at(at);
            shot.run();
            shot.drag_at(at);
            for step in 0..12_u8 {
                shot.hover_at(at + vec2(slip * f32::from(step.min(3)), 0.0));
                shot.step();
            }
            shot.drop_at(at + vec2(slip * 3.0, 0.0));
            shot.run();
            assert_eq!(left(&shot), ["rect"], "{slip}");
        }
        let mut shot = canvas("erase", nested());
        shot.hover_at(pos2(10.0, 250.0));
        shot.run();
        shot.drag_at(pos2(10.0, 250.0));
        for x in [20.0, 100.0, 250.0] {
            shot.hover_at(pos2(x, 250.0));
            shot.step();
        }
        assert!(left(&shot).is_empty(), "it was dragged across both");
    }

    #[test]
    fn a_right_click_on_a_dot_takes_its_own_shape_off() {
        let label = overseer_core::Drawing {
            a: [0.5, 0.5],
            ..a_shape("text", "Stack here")
        };
        let mut shapes = nested();
        shapes.truncate(1);
        shapes.push(label);
        let mut shot = canvas("rect", shapes);
        let pos = pos2(250.0, 250.0);
        shot.hover_at(pos);
        shot.run();
        for pressed in [true, false] {
            shot.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            shot.step();
        }
        assert_eq!(left(&shot), ["rect"]);
    }

    fn a_shape(kind: &str, text: &str) -> overseer_core::Drawing {
        overseer_core::Drawing {
            kind: kind.to_owned(),
            text: text.to_owned(),
            a: [0.2, 0.2],
            b: [0.4, 0.3],
            ..overseer_core::Drawing::default()
        }
    }

    #[test]
    fn a_second_text_box_starts_empty_and_stays_picked() {
        let mut sketch = View::default().sketch(&Atlas::default());
        sketch.kind = KINDS
            .iter()
            .position(|(kind, _)| *kind == "textbox")
            .unwrap();
        sketch.shapes.push(a_shape("textbox", "First"));
        sketch.pick(0);
        sketch.other_words = false;
        super::take_hold(&mut sketch, BIG, pos2(600.0, 600.0));
        assert!(
            sketch.held.anything(),
            "nothing says that a box is being drawn"
        );
        let drawn = sketch.drawing([0.6, 0.6], [0.8, 0.8]);
        assert_eq!(drawn.text, "");
        sketch.shapes.push(drawn);
        super::pick_placed(&mut sketch);
        assert_eq!(sketch.picked, Some(1));
        assert!(sketch.other_words, "it undoes into the first box");
    }

    #[test]
    fn a_text_box_moves_by_its_dot_every_time() {
        let mut sketch = View::default().sketch(&Atlas::default());
        sketch.shapes.push(a_shape("textbox", ""));
        sketch.pick(0);
        super::take_hold(&mut sketch, BIG, pos2(200.0, 200.0));
        assert!(matches!(sketch.held, Held::Dot(..)));
        super::let_go(&mut sketch);
        super::take_hold(&mut sketch, BIG, pos2(400.0, 300.0));
        assert!(
            matches!(sketch.held, Held::Grip(..)),
            "the other corners resize it"
        );
    }

    #[test]
    fn a_label_is_let_go_of_once_it_is_moved() {
        let mut sketch = View::default().sketch(&Atlas::default());
        sketch.shapes.push(a_shape("text", "Smoke"));
        for (to, picked) in [([0.202, 0.2], Some(0)), ([0.3, 0.3], None)] {
            super::take_hold(&mut sketch, BIG, pos2(200.0, 200.0));
            assert!(super::shift(&mut sketch, BIG, Some(to), true));
            assert_eq!(sketch.picked, picked);
            if let Some(label) = sketch.shapes.first_mut() {
                label.a = [0.2, 0.2];
            }
        }
    }
}
