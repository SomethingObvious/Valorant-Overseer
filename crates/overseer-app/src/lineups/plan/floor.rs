//! What a minimap's picture says: where there is ground, where the Spike goes, and where a callout fits.

use egui::{Align2, Color32, Pos2, Rect, Vec2, vec2};
use overseer_core::Plan;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{art, colour, motion, size};

use super::redrawn::drawn;
use crate::lineups::shapes::{self, Square};
use crate::lineups::sight;

pub(super) const STICKY: f32 = 200.0;

pub(super) fn stick(image: &egui::ColorImage, at: [f32; 2], reach: f32) -> [f32; 2] {
    let [w, h] = image.size;
    let on = |x: i64, y: i64| {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return false;
        };
        x < w && y < h && image.pixels.get(y * w + x).is_some_and(|p| plantable(*p))
    };
    let (x, y) = ((at[0] * w as f32) as i64, (at[1] * h as f32) as i64);
    if on(x, y) {
        return at;
    }
    let far = (reach * w as f32).ceil() as i64;
    let mut best: Option<(i64, i64, i64)> = None;
    for dy in -far..=far {
        for dx in -far..=far {
            let gap = dx * dx + dy * dy;
            if gap <= far * far && best.is_none_or(|b| gap < b.0) && on(x + dx, y + dy) {
                best = Some((gap, dx, dy));
            }
        }
    }
    best.map_or(at, |(_, dx, dy)| {
        [
            ((x + dx) as f32 + 0.5) / w as f32,
            ((y + dy) as f32 + 0.5) / h as f32,
        ]
    })
}

const PLATE: f32 = 14.0;
const CELLS: u16 = 256;
/// How far a name may move from Riot's spot to find floor, in cells, about
/// a tenth of the map.
const NEAR: i32 = 26;
const GAP: f32 = 6.0;

pub(super) fn plantable(pixel: Color32) -> bool {
    let [r, g, b, a] = pixel.to_srgba_unmultiplied();
    a > 200 && r.abs_diff(g) < 6 && r > b.saturating_add(20)
}

pub(super) fn callouts(painter: &egui::Painter, square: Square, plan: &Plan) {
    let font = Face::Display.at(size::MICRO);
    let count = plan.callouts.len();
    let spots = spots(painter, square, plan, &font);
    for (index, (callout, spot)) in plan.callouts.iter().zip(spots).enumerate() {
        let id = egui::Id::new(("callout", &plan.name, index));
        let shown = motion::enter(painter.ctx(), id, 0.15 + motion::stagger(index, count));
        let mut painter = painter.clone();
        painter.multiply_opacity(shown);
        let painter = &painter;
        let at = square.min
            + vec2(spot[0], spot[1]) * square.width()
            + vec2(0.0, motion::RISE * 0.5 * (1.0 - shown));
        if let Some(letter) = callout.name.strip_suffix(" Site") {
            let _letter = caps_text(
                painter,
                at,
                Align2::CENTER_CENTER,
                letter,
                Face::Heavy.at(28.0),
                colour::WARN.gamma_multiply(0.9),
            );
        } else {
            let wide = caps_width(painter, &callout.name, font.clone());
            let plate = Rect::from_center_size(at, vec2(wide + 8.0, PLATE));
            painter.rect_filled(plate, 3.0, Color32::from_black_alpha(150));
            let _name = caps_text(
                painter,
                plate.center(),
                Align2::CENTER_CENTER,
                &callout.name,
                font.clone(),
                colour::TEXT_DIM,
            );
        }
    }
}

/// Where each callout goes on the map as it is turned, 0 to 1 each way.
/// Riot's own spots put a few names half on a wall or off the drawn map into
/// the dark. Each name therefore goes on the nearest spot to Riot's where all
/// of it is on the floor and clear of the names before it, with the site
/// letters first. It is worked out once for each map, turn and size.
fn spots(
    painter: &egui::Painter,
    square: Square,
    plan: &Plan,
    font: &egui::FontId,
) -> Vec<[f32; 2]> {
    let side = square.width();
    let id = egui::Id::new((
        "callout-spots",
        &plan.name,
        drawn(plan),
        square.turn,
        side.round() as i32,
        plan.callouts
            .iter()
            .map(|c| (c.name.as_str(), c.at.map(f32::to_bits)))
            .collect::<Vec<_>>(),
    ));
    let ctx = painter.ctx();
    if let Some(kept) = ctx.data(|store| store.get_temp::<Vec<[f32; 2]>>(id)) {
        return kept;
    }
    let image = plan
        .minimap
        .as_deref()
        .and_then(|path| art::file_pixels(ctx, path));
    let floor = Floor::new(image.as_deref(), square.turn, false);
    let cells = f32::from(CELLS);
    let cell = side / cells;
    let labels: Vec<Label> = plan
        .callouts
        .iter()
        .map(|c| {
            let at = shapes::turned(c.at, square.turn);
            let letter = c.name.ends_with(" Site");
            let backing = if letter {
                vec2(24.0, 32.0)
            } else {
                vec2(caps_width(painter, &c.name, font.clone()) + 8.0, PLATE)
            };
            Label {
                at: [at[0] * cells, at[1] * cells],
                size: [(backing.x + GAP) / cell, (backing.y + GAP) / cell],
                letter,
            }
        })
        .collect();
    let placed: Vec<[f32; 2]> = floor
        .place(&labels)
        .into_iter()
        .map(|[x, y]| [x / cells, y / cells])
        .collect();
    if image.is_some() {
        ctx.data_mut(|store| store.insert_temp(id, placed.clone()));
    }
    placed
}

struct Label {
    at: [f32; 2],
    size: [f32; 2],
    letter: bool,
}

pub(super) fn floor_of(ctx: &egui::Context, square: Square, plan: &Plan) -> std::sync::Arc<Floor> {
    let id = egui::Id::new(("walled-floor", drawn(plan), square.turn));
    if let Some(kept) = ctx.data(|store| store.get_temp::<std::sync::Arc<Floor>>(id)) {
        return kept;
    }
    let image = plan
        .minimap
        .as_deref()
        .and_then(|path| art::file_pixels(ctx, path));
    let floor = std::sync::Arc::new(Floor::new(image.as_deref(), square.turn, true));
    if image.is_some() {
        ctx.data_mut(|store| store.insert_temp(id, std::sync::Arc::clone(&floor)));
    }
    floor
}

pub(super) fn walls_of(ctx: &egui::Context, plan: &Plan) -> Option<std::sync::Arc<sight::Walls>> {
    let id = egui::Id::new(("walls", drawn(plan)));
    if let Some(kept) = ctx.data(|store| store.get_temp::<std::sync::Arc<sight::Walls>>(id)) {
        return Some(kept);
    }
    let image = plan
        .minimap
        .as_deref()
        .and_then(|path| art::file_pixels(ctx, path))?;
    let walls = std::sync::Arc::new(sight::walls(&image));
    ctx.data_mut(|store| store.insert_temp(id, std::sync::Arc::clone(&walls)));
    Some(walls)
}

type Cells = [i32; 4];

pub(super) struct Floor {
    sums: Vec<u32>,
}

impl Floor {
    /// The floor of `image` turned `turn` quarter turns, or all floor when
    /// the minimap isn't on disk. With `lines`, the white lines Riot draws
    /// for walls inside the floor are wall too. They are a pixel or two wide,
    /// so then a cell is only floor when every pixel across it is.
    fn new(image: Option<&egui::ColorImage>, turn: u8, lines: bool) -> Self {
        let row = usize::from(CELLS) + 1;
        let cells = f32::from(CELLS);
        let across: &[f32] = if lines {
            &[0.125, 0.375, 0.625, 0.875]
        } else {
            &[0.5]
        };
        let floor = |image: &egui::ColorImage, shown: [f32; 2]| {
            let [w, h] = image.size;
            let [x, y] = shapes::turned(shown, 4 - turn % 4);
            let px = ((x * w as f32) as usize).min(w.saturating_sub(1));
            let py = ((y * h as f32) as usize).min(h.saturating_sub(1));
            image
                .pixels
                .get(py * w + px)
                .is_some_and(|p| p.a() > 128 && !(lines && p.r() > 190 && p.g() > 190))
        };
        let on = |gx: u16, gy: u16| {
            image.is_none_or(|image| {
                across.iter().all(|dy| {
                    across.iter().all(|dx| {
                        floor(
                            image,
                            [(f32::from(gx) + dx) / cells, (f32::from(gy) + dy) / cells],
                        )
                    })
                })
            })
        };
        let mut sums = vec![0_u32; row];
        for gy in 0..CELLS {
            let above = sums.len() - row;
            let mut line = 0;
            sums.push(0);
            for gx in 0..CELLS {
                line += u32::from(on(gx, gy));
                let over = sums.get(above + usize::from(gx) + 1).copied().unwrap_or(0);
                sums.push(line + over);
            }
        }
        Self { sums }
    }

    fn upto(&self, x: i32, y: i32) -> u32 {
        let row = i32::from(CELLS) + 1;
        usize::try_from(y * row + x)
            .ok()
            .and_then(|at| self.sums.get(at))
            .copied()
            .unwrap_or(0)
    }

    fn wall(&self, x: i32, y: i32) -> bool {
        self.count([x, y, x + 1, y + 1]) == 0
    }

    pub(super) fn run(&self, square: Square, (from, way): (Pos2, Vec2), most: f32) -> Option<f32> {
        let cell = square.width() / f32::from(CELLS);
        let wall = |t: f32| {
            let at = (from + way * t - square.min) / cell;
            self.wall(at.x.floor() as i32, at.y.floor() as i32)
        };
        let step = cell / 2.0;
        let Some(start) = (0..=6_u8).map(|i| f32::from(i) * step).find(|&t| !wall(t)) else {
            return Some(0.0);
        };
        std::iter::successors(Some(start), |t| Some(t + step))
            .take_while(|&t| t <= most)
            .find(|&t| wall(t))
    }

    fn count(&self, [x0, y0, x1, y1]: Cells) -> u32 {
        (self.upto(x1, y1) + self.upto(x0, y0))
            .saturating_sub(self.upto(x0, y1) + self.upto(x1, y0))
    }

    fn place(&self, labels: &[Label]) -> Vec<[f32; 2]> {
        let mut near: Vec<(i32, i32)> = (-NEAR..=NEAR)
            .flat_map(|dy| (-NEAR..=NEAR).map(move |dx| (dx, dy)))
            .filter(|(dx, dy)| dx * dx + dy * dy <= NEAR * NEAR)
            .collect();
        near.sort_by_key(|(dx, dy)| dx * dx + dy * dy);
        let mut taken: Vec<Cells> = Vec::new();
        let mut placed: Vec<[f32; 2]> = labels.iter().map(|l| l.at).collect();
        for letters in [true, false] {
            for (spot, label) in placed.iter_mut().zip(labels) {
                if label.letter != letters {
                    continue;
                }
                if let Some(b) = self.best(label, &near, &taken) {
                    taken.push(b);
                    *spot = [(b[0] + b[2]) as f32 / 2.0, (b[1] + b[3]) as f32 / 2.0];
                }
            }
        }
        placed
    }

    fn best(&self, label: &Label, near: &[(i32, i32)], taken: &[Cells]) -> Option<Cells> {
        let edge = i32::from(CELLS);
        let (wide, tall) = (label.size[0].ceil() as i32, label.size[1].ceil() as i32);
        let left = (label.at[0] - label.size[0] / 2.0).round() as i32;
        let top = (label.at[1] - label.size[1] / 2.0).round() as i32;
        let whole = u32::try_from(wide * tall).unwrap_or(u32::MAX);
        let mut best: Option<(u32, Cells)> = None;
        for &(dx, dy) in near {
            let at = [left + dx, top + dy, left + dx + wide, top + dy + tall];
            let inside = at[0] >= 0 && at[1] >= 0 && at[2] <= edge && at[3] <= edge;
            let clear = !taken
                .iter()
                .any(|t| at[0] < t[2] && t[0] < at[2] && at[1] < t[3] && t[1] < at[3]);
            if !inside || !clear {
                continue;
            }
            let floor = self.count(at);
            if best.is_none_or(|(most, _)| floor > most) {
                best = Some((floor, at));
            }
            if floor >= whole {
                break;
            }
        }
        best.map(|(_, b)| b)
    }
}

#[cfg(test)]
mod tests {
    use super::stick;
    use crate::lineups::plan::testing::BIG;
    use egui::Color32;
    use overseer_core::Plan;

    #[test]
    fn a_callout_that_moved_gets_a_new_spot() {
        let floor = std::env::temp_dir().join(format!("overseer-floor-{}.png", std::process::id()));
        let image = egui::ColorImage::filled([64, 64], Color32::WHITE);
        crate::lineups::plan::art::save_png(&floor, &image).unwrap();
        let plan = |x: f32| -> Plan {
            serde_json::from_value(serde_json::json!({
                "name": "Ascent",
                "minimap": floor,
                "callouts": [{"name": "A Main", "at": [x, 0.5]}],
            }))
            .unwrap()
        };
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = egui::FontId::default();
            let spots = |x| super::spots(ui.painter(), BIG, &plan(x), &font);
            assert_ne!(spots(0.2), spots(0.7));
        });
        frame.textures_delta.clear();
        drop(std::fs::remove_file(&floor));
    }

    #[test]
    fn the_spike_sticks_to_plantable_ground_nearby() {
        let olive = Color32::from_rgb(152, 152, 118);
        let mut image = egui::ColorImage::new([10, 10], vec![Color32::TRANSPARENT; 100]);
        for y in 0..10 {
            for x in 5..10 {
                if let Some(p) = image.pixels.get_mut(y * 10 + x) {
                    *p = olive;
                }
            }
        }
        let lands = |at: [f32; 2], want: [f32; 2]| {
            let got = stick(&image, at, 0.2);
            assert!(
                (got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6,
                "{at:?} went to {got:?}"
            );
        };
        lands([0.45, 0.55], [0.55, 0.55]);
        lands([0.15, 0.55], [0.15, 0.55]);
        lands([0.72, 0.31], [0.72, 0.31]);
    }
}
