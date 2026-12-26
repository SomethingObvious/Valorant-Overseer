//! How the lineups on a map are painted.

use egui::{Align2, Color32, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use overseer_core::{Atlas, Lineup, Plan};
use overseer_ui::fonts::Face;
use overseer_ui::{art, colour, size, space};

use super::draw::DOT;
use super::floor::{floor_of, walls_of};
use crate::lineups::areas::Reach;
use crate::lineups::draft::Place;
use crate::lineups::faces::{ROOM, TILT, ability, bullet, gun, portrait, spike, weapon};
use crate::lineups::shapes::{self, Square};
use crate::lineups::{GUNS, Mode, SPIKE, View, areas, sight};

pub(super) const FACE: f32 = 13.0;
const RING: f32 = 11.0;

pub(super) fn pins(
    painter: &egui::Painter,
    (square, room): (Square, Rect),
    atlas: &Atlas,
    view: &View,
    plan: &Plan,
) {
    let (scale, floor) = (plan.scale, floor_of(painter.ctx(), square, plan));
    let main = view.main.as_deref();
    let form = match &view.mode {
        Mode::Edit(draft) => Some(draft),
        Mode::Browse | Mode::Draw(_) => None,
    };
    let writing = form.map(|draft| &draft.lineup);
    let own = form.and_then(|draft| draft.id());
    let (picked, rest): (Vec<&Lineup>, Vec<&Lineup>) = view
        .shown(atlas)
        .into_iter()
        .filter(|l| own.is_none() || own != l.id.as_ref())
        .partition(|l| writing.is_none() && l.id.is_some() && l.id == view.selected);
    let dim = writing.is_some() || !picked.is_empty();
    let run = |from: Pos2, way: Vec2, most: f32| floor.run(square, (from, way), most);
    let walls = walls_of(painter.ctx(), plan);
    let inside = painter.with_clip_rect(square.rect.intersect(painter.clip_rect()));
    let areas = |lineup: &Lineup, ink: Color32| {
        area(
            &inside,
            square,
            lineup,
            scale,
            (ink, &run, walls.as_deref()),
        );
    };
    let dimmed = if dim { 0.45 } else { 0.9 };
    let faint = |lineup: &Lineup| tint(lineup.side.as_deref()).gamma_multiply(dimmed);
    let shade = |l: &Lineup| view.area.unwrap_or_else(|| tint(l.side.as_deref()));
    for lineup in &rest {
        areas(lineup, shade(lineup).gamma_multiply(dimmed));
    }
    for drawing in view.shapes(atlas) {
        shapes::paint(painter, square, drawing);
    }
    for lineup in &picked {
        areas(lineup, shade(lineup));
    }
    if let Some(lineup) = writing {
        areas(lineup, view.area.unwrap_or(colour::TEXT_STRONG));
    }
    for lineup in &rest {
        throw(painter, square, lineup, faint(lineup));
    }
    for lineup in &rest {
        marks(painter, square, atlas, lineup, (faint(lineup), main));
    }
    let shown: Vec<&Lineup> = rest.iter().chain(&picked).copied().chain(writing).collect();
    let mut taken = covered(square, &shown);
    let painter = &egui::Painter::new(painter.ctx().clone(), painter.layer_id(), room);
    for lineup in &picked {
        pin(
            painter,
            square,
            atlas,
            lineup,
            (tint(lineup.side.as_deref()), main),
        );
        label(
            painter,
            (square, room),
            lineup,
            (&mut taken, colour::TEXT_STRONG),
        );
    }
    if view.naming() {
        for lineup in &rest {
            label(
                painter,
                (square, room),
                lineup,
                (&mut taken, colour::TEXT_DIM),
            );
        }
    }
    badges(painter, square, (atlas, view), rest.iter().chain(&picked));
    if let Some((draft, lineup)) = form.zip(writing) {
        pin(painter, square, atlas, lineup, (colour::TEXT_STRONG, main));
        handles(painter, square, draft, scale);
    }
}

fn tint(side: Option<&str>) -> Color32 {
    crate::board::paint::side_tint(side, colour::TEXT_DIM)
}

pub(crate) fn badge(painter: &egui::Painter, at: Pos2) {
    painter.circle_filled(at, 7.0, colour::WARN);
    painter.circle_stroke(at, 7.0, Stroke::new(1.5, colour::VOID));
    painter.text(
        at,
        Align2::CENTER_CENTER,
        "!",
        Face::Heavy.at(size::LABEL),
        colour::VOID,
    );
}

fn handles(
    painter: &egui::Painter,
    square: Square,
    draft: &crate::lineups::draft::Draft,
    scale: Option<f32>,
) {
    let lineup = &draft.lineup;
    let units = scale.map(|s| s * square.width());
    let stand = lineup.stand.map(|p| shapes::at(square, p));
    if let Some((_, Some(range))) = areas::spots(lineup.ability.as_deref())
        && let (Some(from), Some(units)) = (stand, units)
    {
        painter.circle_stroke(from, range * units, Stroke::new(1.0, colour::TEXT_FAINT));
    }
    let dot = |at: Pos2| {
        painter.circle_filled(at, DOT, colour::TEXT_STRONG);
        painter.circle_stroke(at, DOT, Stroke::new(1.5, colour::VOID));
    };
    match lineup.ability.as_deref().and_then(areas::reach) {
        Some(Reach::Wire(_) | Reach::Aim(..) | Reach::Bounce(_)) => {
            lineup
                .points
                .iter()
                .for_each(|p| dot(shapes::at(square, *p)));
        }
        Some(Reach::Bent(length)) => {
            if let (Some(from), Some(to), Some(units)) =
                (stand, lineup.land.map(|p| shapes::at(square, p)), units)
            {
                let bends: Vec<Pos2> = lineup
                    .points
                    .iter()
                    .map(|p| shapes::at(square, *p))
                    .collect();
                // The wall only bends while its landing is picked.
                if bends.is_empty() && draft.placing == Place::Land {
                    let path = areas::bent(from, &bends, to, length * units);
                    path.get(path.len() >> 1).copied().into_iter().for_each(dot);
                }
                bends.into_iter().for_each(dot);
            }
        }
        _ => {}
    }
}

fn area(
    painter: &egui::Painter,
    square: Square,
    lineup: &Lineup,
    scale: Option<f32>,
    (ink, run, walls): (Color32, areas::Run<'_>, Option<&sight::Walls>),
) {
    let reach = if lineup.agent == SPIKE {
        Some(areas::DEFUSE)
    } else {
        lineup.ability.as_deref().and_then(areas::reach)
    };
    let (Some(land), Some(reach), Some(scale)) = (lineup.land, reach, scale) else {
        return;
    };
    let stand = lineup.stand.map(|s| shapes::at(square, s));
    let points: Vec<Pos2> = lineup
        .points
        .iter()
        .map(|p| shapes::at(square, *p))
        .collect();
    // A turret's view is worked out on the traced walls once there are any.
    if let (Reach::Aim(degrees), Some(walls), Some(aim)) = (reach, walls, points.first()) {
        let at = shapes::at(square, land);
        let bits = |v: f32| v.to_bits();
        let slot = egui::Id::new(("turret-sight", &lineup.id));
        let asked = egui::Id::new((
            [at.x, at.y, aim.x, aim.y, degrees].map(bits),
            [square.rect.min.x, square.rect.min.y, square.rect.width()].map(bits),
            square.turn,
            std::ptr::from_ref(walls) as usize,
        ));
        let ctx = painter.ctx();
        let kept = ctx.data(|d| d.get_temp::<(egui::Id, (Pos2, Vec<Pos2>))>(slot));
        let (stands, rim) = match kept {
            Some((was, cast)) if was == asked => cast,
            _ => {
                let cast = sight::cone(walls, square, (at, *aim), degrees);
                ctx.data_mut(|d| d.insert_temp(slot, (asked, cast.clone())));
                cast
            }
        };
        painter.extend(areas::seen(stands, rim, ink));
        return;
    }
    let afar = areas::spots(lineup.ability.as_deref()).is_some();
    let (lands, own): (Vec<Pos2>, &[Pos2]) = if afar {
        (
            std::iter::once(shapes::at(square, land))
                .chain(points.iter().copied())
                .collect(),
            &[],
        )
    } else {
        (vec![shapes::at(square, land)], &points)
    };
    for at in lands {
        areas::draw(
            painter,
            (stand, at, own),
            (reach, scale * square.width()),
            (ink, run),
        );
    }
}

pub(super) fn more_lands(lineup: &Lineup) -> &[[f32; 2]] {
    if areas::spots(lineup.ability.as_deref()).is_some() {
        &lineup.points
    } else {
        &[]
    }
}

fn badges<'a>(
    painter: &egui::Painter,
    square: Square,
    (atlas, view): (&Atlas, &View),
    lineups: impl Iterator<Item = &'a &'a Lineup>,
) {
    for lineup in lineups {
        if let Some(at) = lineup
            .stand
            .or(lineup.land)
            .filter(|_| view.marked(atlas, lineup))
        {
            badge(painter, shapes::at(square, at) + vec2(FACE, -FACE));
        }
    }
}

fn pin(
    painter: &egui::Painter,
    square: Square,
    atlas: &Atlas,
    lineup: &Lineup,
    (ink, main): (Color32, Option<&str>),
) {
    throw(painter, square, lineup, ink);
    marks(painter, square, atlas, lineup, (ink, main));
}

fn throw(painter: &egui::Painter, square: Square, lineup: &Lineup, ink: Color32) {
    let stand = lineup.stand.map(|p| shapes::at(square, p));
    let land = lineup.land.map(|p| shapes::at(square, p));
    if let (Some(from), Some(to)) = (stand, land)
        && from.distance(to) > FACE + RING
    {
        let along = (to - from).normalized();
        painter.add(Shape::dashed_line(
            &[from + along * FACE, to - along * RING],
            Stroke::new(1.5, ink),
            5.0,
            4.0,
        ));
    }
}

fn marks(
    painter: &egui::Painter,
    square: Square,
    atlas: &Atlas,
    lineup: &Lineup,
    (ink, main): (Color32, Option<&str>),
) {
    let stand = lineup.stand.map(|p| shapes::at(square, p));
    let land = lineup.land.map(|p| shapes::at(square, p));
    if let Some(to) = land {
        land_mark(painter, to, RING, atlas, lineup, ink);
    }
    for more in more_lands(lineup) {
        land_mark(painter, shapes::at(square, *more), RING, atlas, lineup, ink);
    }
    if let Some(from) = stand {
        stand_mark(painter, from, FACE, lineup, (ink, main));
    }
}

pub(crate) fn land_mark(
    painter: &egui::Painter,
    at: Pos2,
    radius: f32,
    atlas: &Atlas,
    lineup: &Lineup,
    ink: Color32,
) {
    if lineup.agent == SPIKE {
        spike(painter, at, radius * 0.75, ink);
        return;
    }
    painter.circle_filled(at, radius, colour::VOID.gamma_multiply(0.85));
    painter.circle_stroke(at, radius, Stroke::new(2.0, ink));
    if lineup.agent == GUNS {
        bullet(painter, at, radius * 1.3, ink);
        return;
    }
    let side = radius * 1.27;
    let icon = lineup
        .ability
        .as_deref()
        .and_then(|name| ability(atlas, &lineup.agent, name))
        .and_then(|(_, a)| a.icon.as_deref())
        .and_then(|path| art::file_near(painter.ctx(), path, side));
    if let Some(icon) = icon {
        painter.image(
            icon.id(),
            Rect::from_center_size(at, vec2(side, side)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            ink,
        );
    }
}

pub(crate) fn stand_mark(
    painter: &egui::Painter,
    at: Pos2,
    half: f32,
    lineup: &Lineup,
    (ink, main): (Color32, Option<&str>),
) {
    let square = Rect::from_center_size(at, vec2(half * 2.0, half * 2.0));
    painter.rect_filled(square, 0, colour::VOID);
    let lit = f32::from(ink.a()) / 255.0;
    if lineup.agent == GUNS {
        // Solid, like an ability icon, since Riot's grey picture fades into
        // the map this small.
        let room = square.shrink(1.5).scale_from_center(ROOM);
        let ink = Color32::WHITE.gamma_multiply(lit);
        gun(
            painter,
            room,
            (weapon(lineup.ability.as_deref()), true),
            (ink, TILT),
        );
    } else {
        portrait(painter, square.shrink(2.0), lineup, lit, main);
    }
    painter.rect_stroke(square, 0, Stroke::new(1.5, ink), egui::StrokeKind::Inside);
}

fn label(
    painter: &egui::Painter,
    (square, room): (Square, Rect),
    lineup: &Lineup,
    (taken, ink): (&mut Vec<Rect>, Color32),
) {
    let Some(at) = lineup.land.or(lineup.stand).map(|p| shapes::at(square, p)) else {
        return;
    };
    let font = Face::Display.at(size::LABEL);
    let wide = space::MD.mul_add(
        2.0,
        overseer_ui::text::typed_width(painter, &lineup.title, font.clone()),
    ) + BAR;
    let plate = clear_of(
        taken,
        Rect::from_center_size(at - vec2(0.0, RING + 14.0), vec2(wide, 20.0)),
        room,
    );
    taken.push(plate);
    let side = tint(lineup.side.as_deref());
    painter.rect(
        plate,
        0,
        colour::VOID.gamma_multiply(0.95),
        Stroke::new(1.0, side.gamma_multiply(0.8)),
        egui::StrokeKind::Inside,
    );
    let bar = Rect::from_min_size(plate.min, vec2(BAR, plate.height()));
    painter.rect_filled(bar, 0, side);
    let _title = overseer_ui::text::typed_text(
        painter,
        pos2(plate.center().x + BAR / 2.0, plate.center().y),
        Align2::CENTER_CENTER,
        &lineup.title,
        font,
        ink,
    );
}

fn covered(square: Square, lineups: &[&Lineup]) -> Vec<Rect> {
    let mut out = Vec::new();
    for lineup in lineups {
        if let Some(stand) = lineup.stand {
            out.push(Rect::from_center_size(
                shapes::at(square, stand),
                Vec2::splat(FACE * 2.0),
            ));
        }
        let Some(land) = lineup.land else {
            continue;
        };
        out.push(Rect::from_center_size(
            shapes::at(square, land),
            Vec2::splat(RING * 2.0),
        ));
    }
    out
}

const BAR: f32 = 3.0;

const APART: f32 = 4.0;

fn clear_of(taken: &[Rect], plate: Rect, bounds: Rect) -> Rect {
    let inside = |r: Rect| {
        let dx = (bounds.left() - r.left()).max(0.0) + (bounds.right() - r.right()).min(0.0);
        let dy = (bounds.top() - r.top()).max(0.0) + (bounds.bottom() - r.bottom()).min(0.0);
        r.translate(vec2(dx, dy))
    };
    let overlap = |r: Rect| -> f32 {
        taken
            .iter()
            .map(|t| t.expand(APART).intersect(r))
            .filter(Rect::is_positive)
            .map(|i| i.area())
            .sum()
    };
    let (up, across) = (plate.height() + APART, (plate.width() + APART) / 4.0);
    let mut shifts: Vec<Vec2> = (-5_i8..=5)
        .flat_map(|row| {
            (-6_i8..=6).map(move |step| vec2(f32::from(step) * across, f32::from(row) * up))
        })
        .collect();
    let cost = |v: &Vec2| v.x.hypot(if v.y > 0.0 { v.y * 1.15 } else { v.y });
    shifts.sort_by(|a, b| cost(a).total_cmp(&cost(b)));
    let mut best = (f32::INFINITY, inside(plate));
    for shift in shifts {
        let moved = inside(plate.translate(shift));
        let covered = overlap(moved);
        if covered <= 0.0 {
            return moved;
        }
        if covered < best.0 {
            best = (covered, moved);
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use crate::lineups::plan::testing::{BIG, form};
    use crate::lineups::plan::{Mode, Place};

    #[test]
    fn an_unbent_wall_shows_its_dot_only_while_it_would_bend() {
        let circles = |placing: Place| {
            let mut view = form("High Tide", [0.2, 0.5], [0.5, 0.5]);
            let Mode::Edit(draft) = &mut view.mode else {
                panic!("the lineup should still be open");
            };
            draft.placing = placing;
            let ctx = egui::Context::default();
            let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::handles(ui.painter(), BIG, draft, Some(0.000_07));
            });
            drawn.textures_delta.clear();
            let shapes = drawn.shapes.iter();
            shapes
                .filter(|s| matches!(s.shape, egui::Shape::Circle(_)))
                .count()
        };
        assert_eq!(circles(Place::Land), circles(Place::Stand) + 2);
    }
}
