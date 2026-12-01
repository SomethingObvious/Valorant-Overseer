//! What an ability covers on the ground where a lineup throws it, drawn to
//! the map's scale. Sizes are in game units, a hundredth of a metre, from
//! Riot's wiki. An ability that covers no ground, like a dash or a gun, has
//! none, and its lineup is only its pins.

use egui::{Color32, Pos2, Shape, Stroke, Vec2};
use overseer_ui::colour;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Reach {
    Round(f32, Option<f32>),
    Strip(f32, f32, f32),
    Fan(f32, f32),
    Sweep(f32, f32),
    Across(f32),
    Cross(f32),
    Wire(f32),
    Bent(f32),
    Divide,
    Lanes(f32, f32, f32),
    Aim(f32),
    Bounce(f32),
}

/// How close you have to be to the Spike to defuse it. Riot publishes no
/// number for it, so this is a metre and a half for now.
pub(super) const DEFUSE: Reach = Reach::Round(150.0, None);

const ROUND: &[(&str, f32, f32)] = &[
    ("Incendiary", 450.0, 0.0),
    ("Snake Bite", 450.0, 0.0),
    ("Nanoswarm", 450.0, 0.0),
    ("Hot Hands", 450.0, 0.0),
    ("Poison Cloud", 450.0, 0.0),
    ("FRAG/ment", 400.0, 100.0),
    ("Mosh Pit", 620.0, 550.0),
    ("Paint Shells", 550.0, 250.0),
    ("Showstopper", 700.0, 400.0),
    ("Blast Pack", 500.0, 200.0),
    ("Shock Bolt", 400.0, 150.0),
    ("Special Delivery", 525.0, 125.0),
    ("Guided Salvo", 450.0, 250.0),
    ("Orbital Strike", 900.0, 0.0),
    ("Sky Smoke", 415.0, 0.0),
    ("Dark Cover", 410.0, 0.0),
    ("Nebula / Dissipate", 475.0, 0.0),
    ("Ruse", 400.0, 0.0),
    ("Cyber Cage", 372.0, 0.0),
    ("Cove", 460.0, 0.0),
    ("Cloudburst", 335.0, 0.0),
    ("Waveform", 472.0, 0.0),
    ("Viper's Pit", 900.0, 0.0),
    ("Stim Beacon", 600.0, 0.0),
    ("Slow Orb", 800.0, 0.0),
    ("Gravity Well", 475.0, 0.0),
    ("Nova Pulse", 475.0, 0.0),
    ("Aftershock", 300.0, 0.0),
    ("Meddle", 400.0, 0.0),
    ("GravNet", 650.0, 0.0),
    ("Seize", 658.0, 0.0),
    ("Thrash", 500.0, 0.0),
    ("Storm Surge", 600.0, 0.0),
    ("M-pulse", 550.0, 0.0),
    ("Saturate", 600.0, 0.0),
    ("Razorvine", 625.0, 0.0),
    ("Chokehold", 658.0, 0.0),
    ("Trademark", 600.0, 0.0),
    ("Tour De Force", 600.0, 0.0),
    ("ALARMBOT", 550.0, 0.0),
    ("ZERO/point", 1500.0, 0.0),
    ("Regrowth", 1800.0, 0.0),
    ("Rendezvous", 1800.0, 0.0),
    ("Interceptor", 1800.0, 0.0),
    ("Steel Garden", 2800.0, 0.0),
    ("Haunt", 3000.0, 0.0),
    ("Recon Bolt", 3000.0, 0.0),
    ("Lockdown", 3250.0, 0.0),
    ("NULL/cmd", 4250.0, 0.0),
];

/// Strips out from where they're thrown: where they start, how long they
/// run and how wide they are. A wall the wiki gives no thickness for is 0,
/// and drawn as a line.
const STRIP: &[(&str, f32, f32, f32)] = &[
    ("Fault Line", 800.0, 5600.0, 800.0),
    ("Rolling Thunder", 800.0, 3200.0, 1800.0),
    ("Reckoning", 800.0, 3400.0, 2100.0),
    ("Convergent Paths", 300.0, 3600.0, 1350.0),
    ("Paranoia", 0.0, 2500.0, 860.0),
    ("Nightfall", 0.0, 4000.0, 2000.0),
    ("Annihilation", 0.0, 4000.0, 600.0),
    ("Undercut", 0.0, 3487.5, 600.0),
    ("Kill Contract", 0.0, 3600.0, 1500.0),
    ("Hunter's Fury", 0.0, 6600.0, 352.0),
    ("Toxic Screen", 0.0, 6000.0, 0.0),
];

const SPOTS: &[(&str, usize, Option<f32>)] = &[
    ("Sky Smoke", 3, Some(5500.0)),
    ("Dark Cover", 2, Some(8000.0)),
    ("Ruse", 2, Some(6000.0)),
    ("Guided Salvo", 2, Some(4500.0)),
    ("Orbital Strike", 1, Some(6000.0)),
    ("Armageddon", 1, Some(5250.0)),
    ("Nebula / Dissipate", 5, None),
    ("Gravity Well", 5, None),
    ("Nova Pulse", 5, None),
];

fn same(a: &str, b: &str) -> bool {
    let words = |s: &str| {
        s.split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    words(a) == words(b)
}

pub(super) fn spots(ability: Option<&str>) -> Option<(usize, Option<f32>)> {
    let ability = ability?;
    SPOTS
        .iter()
        .find(|r| same(r.0, ability))
        .map(|&(_, most, range)| (most, range))
}

pub(super) fn reach(ability: &str) -> Option<Reach> {
    let same = |name: &str| same(name, ability);
    if let Some(&(_, edge, inner)) = ROUND.iter().find(|r| same(r.0)) {
        return Some(Reach::Round(edge, (inner > 0.0).then_some(inner)));
    }
    if let Some(&(_, start, length, wide)) = STRIP.iter().find(|r| same(r.0)) {
        return Some(Reach::Strip(start, length, wide));
    }
    [
        ("Bassquake", Reach::Fan(4000.0, 60.0)),
        ("Barrier Orb", Reach::Across(1040.0)),
        ("Barrier Mesh", Reach::Cross(1000.0)),
        ("Trapwire", Reach::Wire(1500.0)),
        ("High Tide", Reach::Bent(6000.0)),
        ("Fast Lane", Reach::Lanes(150.0, 4500.0, 350.0)),
        ("TURRET", Reach::Aim(100.0)),
        ("Relay Bolt", Reach::Bounce(500.0)),
        ("Blaze", Reach::Bent(2100.0)),
        ("Armageddon", Reach::Sweep(3200.0, 1200.0)),
        ("Astral Form / Cosmic Divide", Reach::Divide),
    ]
    .into_iter()
    .find(|r| same(r.0))
    .map(|r| r.1)
}

const THINNEST: f32 = 3.0;

pub(super) type Run<'a> = &'a dyn Fn(Pos2, Vec2, f32) -> Option<f32>;

const ENDLESS: f32 = 50_000.0;

pub(super) fn draw(
    painter: &egui::Painter,
    at: (Option<Pos2>, Pos2, &[Pos2]),
    reach: (Reach, f32),
    (ink, run): (Color32, Run<'_>),
) {
    painter.extend(outline(at, reach, (ink, run)));
}

fn outline(
    (stand, land, points): (Option<Pos2>, Pos2, &[Pos2]),
    (reach, units): (Reach, f32),
    (ink, run): (Color32, Run<'_>),
) -> Vec<Shape> {
    let (fill, edge) = (
        ink.gamma_multiply(0.14),
        Stroke::new(1.5, ink.gamma_multiply(0.7)),
    );
    let line = (edge.color, edge);
    let ahead = stand.map(|s| land - s).filter(|d| d.length() > 1.0);
    match (reach, ahead) {
        (Reach::Round(outer, inner), _) => {
            round(land, (outer * units, inner.map(|i| i * units)), ink)
        }
        (Reach::Wire(length), _) => match points {
            [a, b, ..] if a.distance(*b) > 0.0 => wire((*a, *b), length * units, run, line),
            _ => Vec::new(),
        },
        (Reach::Bent(length), _) => stand.map_or_else(Vec::new, |from| {
            let path = bent(from, points, land, length * units);
            vec![Shape::line(path, Stroke::new(THINNEST, edge.color))]
        }),
        (Reach::Cross(arm), _) => cross(land, ahead, arm * units, (line, run)),
        (Reach::Strip(start, length, wide), Some(ahead)) => vec![band(
            land - ahead,
            ahead.normalized(),
            (start * units, (start + length) * units, wide * units),
            (fill, edge),
        )],
        (Reach::Sweep(length, wide), Some(ahead)) => vec![band(
            land,
            ahead.normalized(),
            (0.0, length * units, wide * units),
            (fill, edge),
        )],
        (Reach::Fan(far, degrees), Some(ahead)) => {
            vec![fan(
                land - ahead,
                ahead,
                (far * units, degrees),
                (fill, edge),
            )]
        }
        (Reach::Across(length), Some(ahead)) => {
            let half = length * units / 2.0;
            vec![band(
                land,
                ahead.normalized().rot90(),
                (-half, half, 150.0 * units),
                (fill, edge),
            )]
        }
        (Reach::Bounce(radius), _) => points
            .first()
            .into_iter()
            .chain([&land])
            .flat_map(|at| round(*at, (radius * units, None), ink))
            .collect(),
        (Reach::Aim(degrees), _) => points
            .first()
            .filter(|p| p.distance(land) > 0.0)
            .map_or_else(Vec::new, |p| {
                sight(
                    (land, *p - land),
                    (degrees, ENDLESS * units),
                    run,
                    (fill, edge),
                )
            }),
        (Reach::Lanes(behind, far, apart), Some(ahead)) => lanes(
            (land - ahead, ahead),
            (behind * units, far * units, apart * units),
            (line, run),
        ),
        (Reach::Divide, Some(ahead)) => {
            let far = ENDLESS * units;
            vec![band(land, ahead.normalized(), (-far, far, 0.0), line)]
        }
        _ => Vec::new(),
    }
}

pub(super) fn bent(from: Pos2, bends: &[Pos2], to: Pos2, most: f32) -> Vec<Pos2> {
    wall(from, bends, to, most)
        .into_iter()
        .map(|(at, _)| at)
        .collect()
}

/// [`bent`], with each point's stretch: 0 from `from` to the first bend, 1 on
/// to the next, and so on, which is where a bend added there goes.
pub(super) fn wall(from: Pos2, bends: &[Pos2], to: Pos2, most: f32) -> Vec<(Pos2, usize)> {
    let mut knots = vec![from];
    knots.extend_from_slice(bends);
    knots.push(to);
    let knot = |i: usize| knots.get(i).copied().unwrap_or(to);
    let mut out = vec![(from, 0)];
    let mut gone = 0.0;
    for span in 0..knots.len().saturating_sub(1) {
        let (p1, p2) = (knot(span), knot(span + 1));
        let p0 = span.checked_sub(1).map_or(p1, knot);
        let p3 = if span + 2 < knots.len() {
            knot(span + 2)
        } else {
            p2
        };
        for i in 1..=STEPS {
            let t = f32::from(i) / f32::from(STEPS);
            let next = catmull_rom([p0, p1, p2, p3], t);
            let last = out.last().map_or(from, |l| l.0);
            let step = last.distance(next);
            if step > 0.0 && gone + step >= most {
                out.push((last + (next - last) * ((most - gone) / step), span));
                return out;
            }
            gone += step;
            out.push((next, span));
        }
    }
    out
}

/// The point `t` of the way from `p1` to `p2` on a curve through all four.
fn catmull_rom([p0, p1, p2, p3]: [Pos2; 4], t: f32) -> Pos2 {
    let (p0, p1, p2, p3) = (p0.to_vec2(), p1.to_vec2(), p2.to_vec2(), p3.to_vec2());
    let (t2, t3) = (t * t, t * t * t);
    ((p1 * 2.0
        + (p2 - p0) * t
        + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2
        + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * t3)
        * 0.5)
        .to_pos2()
}

const STEPS: u8 = 16;

fn round(land: Pos2, (outer, inner): (f32, Option<f32>), ink: Color32) -> Vec<Shape> {
    let edge = Stroke::new(1.5, ink.gamma_multiply(0.7));
    let mut out = vec![
        Shape::circle_filled(land, outer, ink.gamma_multiply(0.14)),
        Shape::circle_stroke(land, outer, edge),
    ];
    if let Some(inner) = inner {
        out.push(Shape::circle_stroke(
            land,
            inner,
            Stroke::new(1.0, ink.gamma_multiply(0.5)),
        ));
    }
    out
}

fn cross(
    land: Pos2,
    ahead: Option<Vec2>,
    most: f32,
    (line, run): ((Color32, Stroke), Run<'_>),
) -> Vec<Shape> {
    let towards = ahead.map_or(0.0, Vec2::angle);
    (0..4_u8)
        .map(|i| {
            let turn = f32::from(i).mul_add(90.0, 45.0).to_radians();
            let way = Vec2::angled(towards + turn);
            band(
                land,
                way,
                (0.0, run(land, way, most).unwrap_or(most), 0.0),
                line,
            )
        })
        .collect()
}

fn lanes(
    (from, ahead): (Pos2, Vec2),
    (behind, far, apart): (f32, f32, f32),
    (line, run): ((Color32, Stroke), Run<'_>),
) -> Vec<Shape> {
    let way = ahead.normalized();
    let side = way.rot90() * (apart / 2.0);
    [from + side, from - side]
        .into_iter()
        .map(|start| {
            let back = run(start, -way, behind).unwrap_or(behind);
            let on = run(start, way, far).unwrap_or(far);
            band(start, way, (-back, on, 0.0), line)
        })
        .collect()
}

fn wire((a, b): (Pos2, Pos2), most: f32, run: Run<'_>, line: (Color32, Stroke)) -> Vec<Shape> {
    let (way, between) = ((b - a).normalized(), a.distance(b));
    let spare = most - between;
    // A wall between the ends blocks it too. An end put on a wall line meets
    // it just short of the end, which is fine.
    let clear = run(a, way, between).is_none_or(|t| t >= 2.0f32.mul_add(-THINNEST, between));
    match (run(a, -way, spare), run(b, way, spare)) {
        (Some(back), Some(on)) if clear && back + on <= spare => {
            vec![band(a, way, (-back, between + on, 0.0), line)]
        }
        _ => Shape::dashed_line(&[a, b], Stroke::new(THINNEST, colour::ENEMY), 6.0, 4.0),
    }
}

/// How many rays a whole turn of a turret's sight is traced in. They are
/// fixed to the map rather than to the cone, so turning it only adds and drops
/// rays at its two edges, and what it sees inside stays the same.
const RAYS: u16 = 360;

fn sight(
    (from, ahead): (Pos2, Vec2),
    (degrees, far): (f32, f32),
    run: Run<'_>,
    (fill, edge): (Color32, Stroke),
) -> Vec<Shape> {
    let (towards, half) = (ahead.angle(), degrees.to_radians() / 2.0);
    let (low, high) = (towards - half, towards + half);
    let step = std::f32::consts::TAU / f32::from(RAYS);
    let (first, last) = (
        (low / step).floor() as i32 + 1,
        (high / step).ceil() as i32 - 1,
    );
    let ends: Vec<Pos2> = std::iter::once(low)
        .chain((first..=last).map(|k| k as f32 * step))
        .chain(std::iter::once(high))
        .map(|turn| {
            let way = Vec2::angled(turn);
            from + way * run(from, way, far).unwrap_or(far)
        })
        .collect();
    view(from, ends, (fill, edge))
}

pub(super) fn seen(from: Pos2, ends: Vec<Pos2>, ink: Color32) -> Vec<Shape> {
    view(
        from,
        ends,
        (
            ink.gamma_multiply(0.14),
            Stroke::new(1.5, ink.gamma_multiply(0.7)),
        ),
    )
}

fn view(from: Pos2, ends: Vec<Pos2>, (fill, edge): (Color32, Stroke)) -> Vec<Shape> {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(from, fill);
    for end in &ends {
        mesh.colored_vertex(*end, fill);
    }
    for i in 1..u32::try_from(ends.len()).unwrap_or(0) {
        mesh.add_triangle(0, i, i + 1);
    }
    let mut rim = vec![from];
    rim.extend(ends);
    vec![Shape::mesh(mesh), Shape::closed_line(rim, edge)]
}

fn fan(
    from: Pos2,
    ahead: Vec2,
    (far, degrees): (f32, f32),
    (fill, edge): (Color32, Stroke),
) -> Shape {
    let (towards, half) = (ahead.angle(), degrees.to_radians() / 2.0);
    let mut points = vec![from];
    points.extend((0..=16_u8).map(|i| {
        let turn = (f32::from(i) / 16.0).mul_add(2.0 * half, towards - half);
        from + Vec2::angled(turn) * far
    }));
    Shape::convex_polygon(points, fill, edge)
}

fn band(
    origin: Pos2,
    way: Vec2,
    (near, far, wide): (f32, f32, f32),
    (fill, edge): (Color32, Stroke),
) -> Shape {
    let side = way.rot90() * wide.max(THINNEST) / 2.0;
    let (a, b) = (origin + way * near, origin + way * far);
    Shape::convex_polygon(vec![a + side, b + side, b - side, a - side], fill, edge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn every_kind_of_area_reads_from_its_name() {
        assert_eq!(reach("Incendiary"), Some(Reach::Round(450.0, None)));
        assert_eq!(reach("FRAG/ment"), Some(Reach::Round(400.0, Some(100.0))));
        assert_eq!(
            reach("Nebula  / Dissipate"),
            Some(Reach::Round(475.0, None))
        );
        assert_eq!(
            reach("fault line"),
            Some(Reach::Strip(800.0, 5600.0, 800.0))
        );
        assert_eq!(reach("Trapwire"), Some(Reach::Wire(1500.0)));
        assert_eq!(reach("Bassquake"), Some(Reach::Fan(4000.0, 60.0)));
        assert_eq!(reach("Astral Form / Cosmic Divide"), Some(Reach::Divide));
        assert_eq!(reach("Barrier Mesh"), Some(Reach::Cross(1000.0)));
        assert_eq!(reach("High Tide"), Some(Reach::Bent(6000.0)));
        assert_eq!(spots(Some("Sky Smoke")), Some((3, Some(5500.0))));
        assert_eq!(spots(Some("Nebula  / Dissipate")), Some((5, None)));
        assert_eq!(spots(Some("Incendiary")), None);
        assert_eq!(reach("Updraft"), None);
    }

    fn corners(shapes: &[Shape]) -> Vec<Pos2> {
        shapes
            .iter()
            .filter_map(|s| match s {
                Shape::Path(path) => Some(path.points.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    fn same_corners(found: &[Pos2], wanted: &[[f32; 2]]) -> bool {
        found.len() == wanted.len()
            && found
                .iter()
                .zip(wanted)
                .all(|(f, w)| (f.x - w[0]).abs() < 1e-3 && (f.y - w[1]).abs() < 1e-3)
    }

    fn open(_: Pos2, _: Vec2, _: f32) -> Option<f32> {
        None
    }

    fn corridor(from: Pos2, way: Vec2, most: f32) -> Option<f32> {
        if way.y.abs() < 1e-6 {
            return None;
        }
        let wall = if way.y > 0.0 { 5.0 } else { -5.0 };
        Some((wall - from.y) / way.y).filter(|t| *t <= most)
    }

    /// A trip runs on from its two ends to the walls either side, and one
    /// that can't reach a wall each way within its 15 metres is red and
    /// dashed between its ends.
    #[test]
    fn a_trip_reaches_the_walls_or_turns_red() {
        let ends = [pos2(100.0, -2.0), pos2(100.0, 2.0)];
        let walled: (Color32, Run<'_>) = (Color32::WHITE, &corridor);
        let trip = outline(
            (None, pos2(100.0, 0.0), &ends),
            (Reach::Wire(1500.0), 0.01),
            walled,
        );
        let span = corners(&trip);
        assert!(
            same_corners(
                &span,
                &[[101.5, -5.0], [101.5, 5.0], [98.5, 5.0], [98.5, -5.0]]
            ),
            "{span:?}"
        );
        let short = outline(
            (None, pos2(100.0, 0.0), &ends),
            (Reach::Wire(900.0), 0.01),
            walled,
        );
        assert!(
            short.iter().all(
                |s| matches!(s, Shape::LineSegment { stroke, .. } if stroke.color == colour::ENEMY)
            ),
            "{short:?}"
        );
        let floor: (Color32, Run<'_>) = (Color32::WHITE, &open);
        let loose = outline(
            (None, pos2(100.0, 0.0), &ends),
            (Reach::Wire(1500.0), 0.01),
            floor,
        );
        assert!(
            !loose.is_empty() && loose.iter().all(|s| matches!(s, Shape::LineSegment { .. })),
            "{loose:?}"
        );
        assert!(
            outline(
                (None, pos2(0.0, 0.0), &[]),
                (Reach::Wire(1500.0), 0.01),
                floor
            )
            .is_empty()
        );
    }
}
