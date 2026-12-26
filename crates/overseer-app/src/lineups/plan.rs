mod draw;
mod floor;
pub(super) mod pins;
mod place;
mod redrawn;
pub(super) mod step;

use egui::{Align2, Color32, Pos2, Rect, Response, Sense, Ui, pos2, vec2};
use overseer_core::{Atlas, Lineup, Plan};
use overseer_ui::fonts::Face;
use overseer_ui::{art, colour, motion, size, space};

use super::areas::Reach;
use super::draft::Place;
use super::shapes::{self, KINDS, Square};
use super::{Mode, SPIKE, View, areas};
use crate::controls;
use crate::settings::{MapTurn, Showing};
use draw::{draw, let_go};
use floor::{callouts, plantable};
use pins::{more_lands, pins};
use place::{REACH, edit, put_back, tidy};
use redrawn::{PLANTABLE, drop_old};

const NAMED: f32 = 440.0;

pub(super) fn show(ui: &mut Ui, atlas: &Atlas, view: &mut View) -> bool {
    ui.add_space(space::LG);
    maps(ui, atlas, view);
    tidy(ui.ctx(), atlas, view);
    let Some(plan) = view
        .map
        .as_ref()
        .and_then(|m| atlas.maps.iter().find(|p| &p.name == m))
    else {
        return false;
    };
    view.ruler.on_map(&plan.name);
    drop_old(ui.ctx(), plan);
    redrawn::notice(ui, atlas, view, plan);
    let room = ui
        .available_rect_before_wrap()
        .shrink2(vec2(space::XL, space::LG));
    let side = room.width().min(room.height());
    if side < 120.0 {
        return false;
    }
    let shown = motion::enter(ui.ctx(), egui::Id::new(("lineups-map", &plan.name)), 0.0);
    let square = Square {
        rect: Rect::from_min_size(
            pos2(
                room.center().x - side / 2.0,
                motion::RISE.mul_add(1.0 - shown, room.top()),
            ),
            vec2(side, side),
        ),
        turn: (turn_for(plan, view.turn_to) + view.turned) % 4,
    };
    let response = ui.allocate_rect(*square, Sense::click_and_drag());
    let mut painter = ui.painter_at(square.expand(space::XL));
    painter.multiply_opacity(shown);
    let mapped = backdrop(&painter, square, plan);
    if side >= NAMED {
        callouts(&painter, square, plan);
    }
    pins(&painter, (square, ui.clip_rect()), atlas, view, plan);
    let retry = !mapped && try_again(ui, &painter, square, plan);
    if view.export.is_some() {
        if view.shot.is_none() {
            view.shot = Some(*square);
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
    } else {
        prompt(&painter, square, view);
    }
    let response = response.on_hover_cursor(egui::CursorIcon::Crosshair);
    let scale = plan.scale.filter(|_| view.export.is_none());
    if view.ruler.over(ui, (&painter, square), &response, scale) {
        match &mut view.mode {
            Mode::Browse => {}
            Mode::Edit(draft) => put_back(draft),
            Mode::Draw(sketch) => let_go(sketch),
        }
        return retry;
    }
    match &mut view.mode {
        Mode::Draw(_) => draw(ui, &painter, square, &response, view),
        Mode::Edit(draft) => edit(ui, atlas, draft, square, &response),
        Mode::Browse => browse(atlas, view, square, &response),
    }
    retry
}

/// Picks the lineup that is clicked, and shows the notes of those under the
/// pointer.
fn browse(atlas: &Atlas, view: &mut View, square: Square, response: &Response) {
    if response.clicked()
        && let Some(at) = response.interact_pointer_pos()
    {
        pick(atlas, view, square, at);
    }
    let found = response
        .hover_pos()
        .map(|at| under(atlas, view, square, at));
    if let Some(found) = found.filter(|f| !f.is_empty()) {
        notes(response, atlas, &found);
    }
}

fn try_again(ui: &Ui, painter: &egui::Painter, square: Square, plan: &Plan) -> bool {
    let plate = missing(painter, square, &plan.name);
    let asked = ui.interact(
        plate,
        ui.id().with("minimap-retry"),
        Sense::click_and_drag(),
    );
    asked.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Try the Minimap Again")
    });
    let asked = asked
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked();
    if asked && let Some(path) = plan.minimap.as_deref() {
        art::forget(ui.ctx(), path, PLANTABLE);
    }
    asked
}

fn maps(ui: &mut Ui, atlas: &Atlas, view: &mut View) {
    let (names, turn) = ("Names (T)", "Turn (R)");
    let chips = controls::chip_width(ui, names)
        + controls::chip_width(ui, turn)
        + controls::chip_width(ui, Showing::Wallbangs.chip().0);
    let tools = space::SM.mul_add(2.0, chips);
    let room = space::XL.mul_add(-2.0, ui.available_width() - tools);
    if room < TOOLS_BESIDE {
        let wide = ui.available_width();
        ui.allocate_ui(vec2(wide, 0.0), |ui| map_chips(ui, atlas, view));
        ui.add_space(space::SM);
        ui.allocate_ui_with_layout(
            vec2(wide, space::ROW),
            egui::Layout::right_to_left(egui::Align::Min),
            |ui| map_tools(ui, view, (names, turn)),
        );
        return;
    }
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(room, 0.0), |ui| map_chips(ui, atlas, view));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            map_tools(ui, view, (names, turn));
        });
    });
}

const TOOLS_BESIDE: f32 = 160.0;

fn map_chips(ui: &mut Ui, atlas: &Atlas, view: &mut View) {
    let browsing = matches!(view.mode, Mode::Browse);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(space::XL);
        ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
        for plan in &atlas.maps {
            let on = view.map.as_ref() == Some(&plan.name);
            if controls::chip(ui, &plan.name, on).clicked() && browsing && !on {
                view.map = Some(plan.name.clone());
                view.selected = None;
                view.confirm = None;
            }
        }
    });
}

fn map_tools(ui: &mut Ui, view: &mut View, (names, turn): (&str, &str)) {
    ui.add_space(space::XL);
    ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
    let shown = view.naming();
    if controls::chip(ui, names, shown).clicked() {
        view.names = Some(!shown);
    }
    if controls::chip(ui, turn, view.turned != 0).clicked() {
        view.turned = (view.turned + 1) % 4;
    }
    let showing = view.showing();
    let (label, hover) = showing.chip();
    if controls::chip(ui, label, showing != Showing::Both)
        .on_hover_text(hover)
        .clicked()
    {
        view.showing = Some(showing.next());
    }
}

fn turn_for(plan: &Plan, turn_to: MapTurn) -> u8 {
    let (Some(attack), Some(defend)) = (plan.attack, plan.defend) else {
        return 0;
    };
    let (from, to) = match turn_to {
        MapTurn::Attack => (defend, attack),
        MapTurn::Defend => (attack, defend),
        MapTurn::Drawn => return 0,
    };
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let down = [dy, dx, -dy, -dx];
    down.iter()
        .zip(0..4u8)
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
        .map_or(0, |(_, turn)| turn)
}

fn turned_image(painter: &egui::Painter, square: Square, texture: egui::TextureId, tint: Color32) {
    let mut mesh = egui::Mesh::with_texture(texture);
    for corner in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] {
        let [u, v] = shapes::turned(corner, 4 - square.turn % 4);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: square.min + vec2(corner[0], corner[1]) * square.width(),
            uv: pos2(u, v),
            color: tint,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

fn backdrop(painter: &egui::Painter, square: Square, plan: &Plan) -> bool {
    painter.rect_filled(*square, 0, colour::VOID);
    match plan
        .minimap
        .as_deref()
        .and_then(|path| art::file(painter.ctx(), path))
    {
        Some(texture) => {
            turned_image(painter, square, texture.id(), Color32::from_gray(118));
            if let Some(plantable) = plan
                .minimap
                .as_deref()
                .and_then(|path| art::file_where(painter.ctx(), path, PLANTABLE, plantable))
            {
                turned_image(
                    painter,
                    square,
                    plantable.id(),
                    colour::WARN.gamma_multiply(0.42),
                );
            }
        }
        None => return false,
    }
    true
}

fn missing(painter: &egui::Painter, square: Square, name: &str) -> Rect {
    let mut job = egui::text::LayoutJob::simple(
        format!("The {name} minimap hasn't downloaded. Click here to try again."),
        Face::Body.at(size::BODY),
        colour::TEXT,
        square.width() * 0.7,
    );
    job.halign = egui::Align::Center;
    let words = painter.layout_job(job);
    let plate = Rect::from_center_size(
        square.center(),
        words.size() + vec2(space::XXL * 2.0, space::XL),
    );
    painter.add(crate::board::paint::slant(
        plate,
        true,
        true,
        colour::BG_RAISED,
    ));
    painter.galley(
        pos2(plate.center().x, plate.center().y - words.size().y / 2.0),
        words,
        colour::TEXT,
    );
    plate
}

fn prompt(painter: &egui::Painter, square: Square, view: &View) {
    let drawing;
    let words = match &view.mode {
        _ if view.ruler.on => "Drag across the map to measure, or click to clear it",
        Mode::Browse => "Click a lineup to see it, or rest on one for its notes",
        Mode::Edit(draft) => {
            let reach = draft.lineup.ability.as_deref().and_then(areas::reach);
            match (draft.placing, draft.lineup.land.is_some(), reach) {
                _ if draft.lineup.agent == SPIKE => "Click where the Spike is planted",
                (Place::Stand, ..) => "Click or drag from where you stand",
                (Place::Land, false, _) => "Now click where it lands",
                (Place::More, ..) => "Click to put down another, or click one to take it off",
                (_, true, Some(Reach::Wire(_))) => "Drag the small dots to set the trip's two ends",
                (_, true, Some(Reach::Bent(_))) => {
                    "Click the wall to bend it there, or a bend to take it off"
                }
                (_, true, Some(Reach::Aim(..))) => "Drag the small dot to turn the turret",
                (_, true, Some(Reach::Bounce(_))) => "Drag the small dot to where it bounces",
                _ => "Drag either pin to move it",
            }
        }
        Mode::Draw(sketch) => {
            let name = KINDS.get(sketch.kind).map_or("shape", |(_, name)| name);
            drawing = match sketch.tool() {
                "text" => "Type the words on the right, then click where they go".to_owned(),
                "brush" => "Drag to draw freehand, or drag a dot to move a stroke".to_owned(),
                "erase" => "Click a drawing to erase it, or drag across several".to_owned(),
                "stamp" => "Click the map to put it down, or drag one to move it".to_owned(),
                _ => format!(
                    "Drag to draw a {name}, drag a dot to move one, or a square to resize it"
                ),
            };
            &drawing
        }
    };
    let Some((font, wide)) = [size::BODY + 2.0, size::LABEL]
        .into_iter()
        .map(|at| {
            let font = Face::Body.at(at);
            let shown = painter
                .layout_no_wrap(words.to_owned(), font.clone(), colour::TEXT_STRONG)
                .size()
                .x;
            (font, space::XL.mul_add(2.0, shown))
        })
        .find(|(_, wide)| *wide <= 2.0f32.mul_add(-super::ruler::ROOM, square.width()))
    else {
        return;
    };
    let plate = Rect::from_center_size(
        pos2(square.center().x, square.bottom() - 28.0),
        vec2(wide, 30.0),
    );
    painter.add(crate::board::paint::slant(
        plate,
        true,
        true,
        colour::VOID.gamma_multiply(0.9),
    ));
    let _words = painter.text(
        plate.center(),
        Align2::CENTER_CENTER,
        words,
        font,
        colour::TEXT_STRONG,
    );
}

fn focus_lost(ui: &Ui) -> bool {
    let left = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(false));
    ui.input(|i| i.events.iter().any(left))
}

/// Whether a press on the map is over without its release, which went to
/// another screen or another window, or was given up with Escape. egui ends
/// the drag on that key as if the button had been let go.
fn cut_off(ui: &Ui, response: &Response) -> bool {
    (!response.dragged() && !response.drag_stopped())
        || focus_lost(ui)
        || ui.input(|i| i.key_pressed(egui::Key::Escape))
}

fn under<'a>(atlas: &'a Atlas, view: &View, square: Square, at: Pos2) -> Vec<&'a Lineup> {
    let mut found: Vec<(f32, &Lineup)> = view
        .shown(atlas)
        .into_iter()
        .filter_map(|l| {
            let reach = [l.stand, l.land]
                .into_iter()
                .flatten()
                .chain(more_lands(l).iter().copied())
                .map(|p| shapes::at(square, p).distance(at))
                .fold(f32::INFINITY, f32::min);
            (reach <= REACH).then_some((reach, l))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, l)| l).collect()
}

/// Picks the lineup at `at`, or the next one of several there.
fn pick(atlas: &Atlas, view: &mut View, square: Square, at: Pos2) {
    view.confirm = None;
    let ids: Vec<String> = under(atlas, view, square, at)
        .iter()
        .filter_map(|l| l.id.clone())
        .collect();
    let mut ring = ids.clone();
    ring.sort_unstable();
    view.selected = ring
        .iter()
        .position(|id| view.selected.as_ref() == Some(id))
        .map_or_else(
            || ids.first().cloned(),
            |on| ring.get((on + 1) % ring.len()).cloned(),
        );
}

fn notes(response: &Response, atlas: &Atlas, found: &[&Lineup]) {
    let _shown = response.clone().on_hover_ui_at_pointer(|ui| {
        for (index, lineup) in found.iter().enumerate() {
            if index > 0 {
                ui.add_space(space::SM);
                ui.separator();
            }
            note(ui, atlas, lineup);
        }
        if found.len() > 1 {
            ui.add_space(space::SM);
            ui.label(
                egui::RichText::new("Click again for the next one.")
                    .font(Face::Body.at(size::MICRO + 1.0))
                    .color(colour::TEXT_DIM),
            );
        }
    });
}

fn note(ui: &mut Ui, atlas: &Atlas, lineup: &Lineup) {
    ui.set_max_width(300.0);
    ui.label(overseer_ui::text::caps(
        &lineup.title,
        Face::Display.at(size::TITLE),
        colour::TEXT_STRONG,
    ));
    let about = super::side::about(atlas, lineup);
    if !about.is_empty() {
        ui.label(overseer_ui::text::caps(
            &about,
            Face::Display.at(size::MICRO),
            colour::TEXT_DIM,
        ));
    }
    if let Some(notes) = lineup
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        ui.add_space(space::SM);
        super::side::words(ui, notes, colour::TEXT);
    }
}

/// What the tests of the modules here share.
#[cfg(test)]
mod testing {
    use egui::{Rect, pos2};

    use super::{Mode, Square, View};
    use crate::lineups::draft::{Draft, Place};

    pub(super) const BIG: Square = Square {
        rect: Rect {
            min: egui::Pos2::ZERO,
            max: pos2(1000.0, 1000.0),
        },
        turn: 0,
    };

    pub(super) fn form(ability: &str, stand: [f32; 2], land: [f32; 2]) -> View {
        let mut view = View::default();
        let mut draft = view.draft();
        draft.lineup.ability = Some(ability.to_owned());
        (draft.lineup.stand, draft.lineup.land) = (Some(stand), Some(land));
        draft.placing = Place::Land;
        view.mode = Mode::Edit(Box::new(draft));
        view
    }

    pub(super) fn open(view: &mut View) -> &mut Draft {
        let Mode::Edit(draft) = &mut view.mode else {
            panic!("the form should still be open");
        };
        draft
    }

    pub(super) fn close(got: Option<[f32; 2]>, want: [f32; 2]) -> bool {
        got.is_some_and(|g| (g[0] - want[0]).hypot(g[1] - want[1]) < 1e-4)
    }
}
