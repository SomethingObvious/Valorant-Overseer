//! Placing a lineup's pins, and fitting them to what its ability allows.

use egui::{Pos2, Response, Ui, Vec2, pos2, vec2};
use overseer_core::{Atlas, Lineup};
use overseer_ui::art;

use super::cut_off;
use super::floor::{STICKY, stick};
use super::pins::FACE;
use crate::lineups::areas::Reach;
use crate::lineups::draft::{Draft, Hold, Pins, Place};
use crate::lineups::shapes::{self, Square};
use crate::lineups::{Mode, SPIKE, View, areas};

pub(super) const REACH: f32 = 16.0;

const SAME_SPOT: f32 = 100.0;

const BENDS: usize = 8;

const TRIP_DOT: f32 = 300.0;
const AIM_DOT: f32 = 1000.0;
const CLOSEST_DOT: f32 = 150.0;

/// Fits the open form's pins to what its agent and ability allow. It runs
/// whatever else is on the map, so a save never has another ability's points.
pub(super) fn tidy(ctx: &egui::Context, atlas: &Atlas, view: &mut View) {
    let Mode::Edit(draft) = &mut view.mode else {
        return;
    };
    let held = match draft.grab {
        Some(Hold {
            place: Place::Point(index),
            ..
        }) => Some(index),
        _ => None,
    };
    let scale = scale_of(atlas, &draft.lineup.map);
    let untouched = draft.grab.is_none() && !draft.started();
    settle(&mut draft.lineup, scale, held);
    if draft.lineup.agent == SPIKE {
        draft.lineup.stand = None;
        draft.lineup.ability = None;
        draft.lineup.points.clear();
        if draft.placing == Place::Stand {
            draft.placing = Place::Land;
        }
        let image = atlas
            .maps
            .iter()
            .find(|p| p.name == draft.lineup.map)
            .and_then(|p| p.minimap.as_deref())
            .and_then(|path| art::file_pixels(ctx, path));
        if let (Some(image), Some(land), Some(scale)) = (image, draft.lineup.land, scale) {
            draft.lineup.land = Some(stick(&image, land, STICKY * scale));
        }
    }
    // Fitting what was saved to its ability again isn't a change.
    if untouched && let Some(before) = &mut draft.before {
        Pins::of(&draft.lineup).put(before);
    }
    let one = areas::spots(draft.lineup.ability.as_deref()).is_none_or(|(most, _)| most < 2);
    if draft.placing == Place::More && one {
        draft.placing = Place::Land;
    }
}

/// Drags the open form's pins, and puts one down where the map is clicked.
pub(super) fn edit(ui: &Ui, atlas: &Atlas, draft: &mut Draft, square: Square, response: &Response) {
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        grab(atlas, draft, square, origin);
    }
    if cut_off(ui, response) {
        put_back(draft);
    } else if let Some(now) = ui.input(|i| i.pointer.interact_pos()) {
        follow(atlas, draft, square, now, response.drag_stopped());
    }
    if draft.grab.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    if response.clicked()
        && let Some(at) = response.interact_pointer_pos()
    {
        click(atlas, draft, square, at);
    }
}

/// Drops a held pin and puts the pins back where they were.
pub(super) fn put_back(draft: &mut Draft) {
    if let Some(hold) = draft.grab.take() {
        hold.before.put(&mut draft.lineup);
    }
}

fn grab(atlas: &Atlas, draft: &mut Draft, square: Square, origin: Pos2) {
    let scale = scale_of(atlas, &draft.lineup.map);
    let before = Pins::of(&draft.lineup);
    let mut thrown = false;
    let place = if let Some(place) = nearest(&draft.lineup, square, origin) {
        place
    } else if draft.lineup.agent == SPIKE {
        draft.lineup.land = Some(shapes::spot(square, origin));
        Place::Land
    } else if draft.placing == Place::Land
        && let Some(at) = on_wall(&draft.lineup, square, scale, origin)
    {
        if draft.lineup.points.len() >= BENDS {
            return;
        }
        draft.lineup.points.insert(at, shapes::spot(square, origin));
        Place::Point(at)
    } else {
        thrown = true;
        let spot = shapes::spot(square, origin);
        draft.lineup.stand = Some(snapped(atlas, draft, spot, Place::Stand));
        // These are worked out from the throw, so they wait for all of it.
        if matches!(
            draft.lineup.ability.as_deref().and_then(areas::reach),
            Some(Reach::Wire(_) | Reach::Aim(..) | Reach::Bounce(_) | Reach::Bent(_))
        ) {
            draft.lineup.points.clear();
        }
        Place::Land
    };
    let middle = match place {
        Place::Stand => draft.lineup.stand,
        Place::Land => draft.lineup.land,
        Place::Point(index) => draft.lineup.points.get(index).copied(),
        Place::More => None,
    };
    let off = middle
        .filter(|_| !thrown)
        .map_or(Vec2::ZERO, |p| shapes::at(square, p) - origin);
    draft.grab = Some(Hold {
        place,
        base: Pins::of(&draft.lineup),
        before,
        off,
        thrown,
    });
}

/// The pin within reach of `at` that is closest to it, since a trip's ends
/// sit within reach of where it lands.
fn nearest(lineup: &Lineup, square: Square, at: Pos2) -> Option<Place> {
    let points = lineup.points.iter().enumerate();
    points
        .map(|(index, p)| (Place::Point(index), *p))
        .chain(lineup.land.map(|p| (Place::Land, p)))
        .chain(lineup.stand.map(|p| (Place::Stand, p)))
        .map(|(place, p)| (shapes::at(square, p) - at, place))
        // The stand pin is a square, whose corners are further out.
        .filter(|(off, place)| {
            off.length() <= REACH || (*place == Place::Stand && off.abs().max_elem() <= FACE)
        })
        .min_by(|a, b| a.0.length().total_cmp(&b.0.length()))
        .map(|(_, place)| place)
}

fn follow(atlas: &Atlas, draft: &mut Draft, square: Square, now: Pos2, done: bool) {
    let scale = scale_of(atlas, &draft.lineup.map);
    let Some(hold) = &draft.grab else {
        return;
    };
    hold.base.put(&mut draft.lineup);
    let spot = shapes::spot(square, now + hold.off);
    match hold.place {
        Place::Stand => {
            draft.lineup.stand = Some(snapped(atlas, draft, spot, Place::Stand));
        }
        Place::Land => {
            let spot = snapped(atlas, draft, spot, Place::Land);
            land_at(&mut draft.lineup, scale, spot);
        }
        Place::Point(index) => {
            if let Some(at) = draft.lineup.points.get_mut(index) {
                *at = spot;
            }
            // Fitted while it is known which end is held, or letting go would
            // fit the held end to the other one.
            settle(&mut draft.lineup, scale, Some(index));
        }
        Place::More => {}
    }
    if !done {
        return;
    }
    // Only a new throw is checked, because moving a pin or turning a turret
    // can leave the two close together when that is what you want.
    let Some(Hold { before, .. }) = draft.grab.take_if(|hold| hold.thrown) else {
        draft.grab = None;
        return;
    };
    if let (Some(from), Some(to)) = (draft.lineup.stand, draft.lineup.land)
        && shapes::at(square, from).distance(shapes::at(square, to)) < FACE
    {
        // Too short for a throw, so it was a click that slipped.
        before.put(&mut draft.lineup);
        click(atlas, draft, square, now);
    } else {
        draft.placing = Place::Land;
    }
}

fn bend(draft: &mut Draft, scale: Option<f32>, square: Square, at: Pos2) -> bool {
    if !matches!(
        draft.lineup.ability.as_deref().and_then(areas::reach),
        Some(Reach::Bent(_))
    ) || draft.placing != Place::Land
        || draft.lineup.land.is_none()
    {
        return false;
    }
    match nearest(&draft.lineup, square, at) {
        Some(Place::Point(index)) => {
            draft.lineup.points.remove(index);
            return true;
        }
        // The wall runs under both pins, and a bend there would hide the pin.
        Some(_) => return true,
        None => {}
    }
    let Some(index) = on_wall(&draft.lineup, square, scale, at) else {
        return false;
    };
    if draft.lineup.points.len() < BENDS {
        draft.lineup.points.insert(index, shapes::spot(square, at));
    }
    true
}

fn scale_of(atlas: &Atlas, map: &str) -> Option<f32> {
    atlas
        .maps
        .iter()
        .find(|p| p.name == map)
        .and_then(|p| p.scale)
}

fn on_wall(lineup: &Lineup, square: Square, scale: Option<f32>, at: Pos2) -> Option<usize> {
    let Some(Reach::Bent(length)) = lineup.ability.as_deref().and_then(areas::reach) else {
        return None;
    };
    let (Some(from), Some(to), Some(scale)) = (lineup.stand, lineup.land, scale) else {
        return None;
    };
    let bends: Vec<Pos2> = lineup
        .points
        .iter()
        .map(|p| shapes::at(square, *p))
        .collect();
    areas::wall(
        shapes::at(square, from),
        &bends,
        shapes::at(square, to),
        length * scale * square.width(),
    )
    .into_iter()
    .map(|(p, stretch)| (p.distance(at), stretch))
    .filter(|(far, _)| *far <= REACH)
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(_, stretch)| stretch)
}

const fn on_map(at: Pos2) -> [f32; 2] {
    [at.x.clamp(0.0, 1.0), at.y.clamp(0.0, 1.0)]
}

fn settle(lineup: &mut Lineup, scale: Option<f32>, held: Option<usize>) {
    let ability = lineup.ability.clone();
    let reach = ability.as_deref().and_then(areas::reach);
    if let Some((most, range)) = areas::spots(ability.as_deref()) {
        lineup.points.truncate(most.saturating_sub(1));
        if let (Some(stand), Some(range), Some(scale)) = (lineup.stand, range, scale) {
            let within = |p: [f32; 2]| within(stand, p, range * scale);
            lineup.land = lineup.land.map(within);
            lineup.points.iter_mut().for_each(|p| *p = within(*p));
        }
        return;
    }
    let Some(scale) = scale else {
        return;
    };
    match reach {
        Some(Reach::Wire(_)) => {
            let Some(land) = lineup.land.map(|l| pos2(l[0], l[1])) else {
                lineup.points.clear();
                return;
            };
            let at = |p: [f32; 2]| pos2(p[0], p[1]);
            let way = match (lineup.points.as_slice(), held) {
                (&[a, _], Some(0)) => land - at(a),
                (&[_, b], Some(1)) => at(b) - land,
                (&[a, b], _) => at(b) - at(a),
                _ => lineup.stand.map_or(Vec2::Y, |s| (land - at(s)).rot90()),
            };
            let way = if way.length() > 0.0 {
                way.normalized()
            } else {
                Vec2::Y
            };
            let reach = way * (TRIP_DOT * scale);
            // Moved in from the map's edge until both ends are on it.
            let fit = |at: f32, reach: f32| {
                let most = reach.abs().min(0.5);
                at.clamp(most, 1.0 - most)
            };
            let land = pos2(fit(land.x, reach.x), fit(land.y, reach.y));
            lineup.land = Some([land.x, land.y]);
            lineup.points = [land - reach, land + reach].map(|p| [p.x, p.y]).to_vec();
        }
        Some(Reach::Bent(length)) => {
            lineup.points.truncate(BENDS);
            for _ in 0..4 {
                let (Some(stand), Some(land)) = (lineup.stand, lineup.land) else {
                    break;
                };
                let bends: Vec<Pos2> = lineup.points.iter().map(|p| pos2(p[0], p[1])).collect();
                let path = areas::wall(
                    pos2(stand[0], stand[1]),
                    &bends,
                    pos2(land[0], land[1]),
                    length * scale,
                );
                if let Some(&(end, stretch)) = path.last()
                    && end.distance(pos2(land[0], land[1])) > 1e-6
                {
                    lineup.points.truncate(stretch);
                    lineup.land = Some(on_map(end));
                }
            }
        }
        Some(Reach::Aim(..) | Reach::Bounce(_)) => {
            lineup.points.truncate(1);
            if let (true, Some(land)) = (lineup.points.is_empty(), lineup.land) {
                let at = pos2(land[0], land[1]);
                let from = lineup.stand.map_or(at - Vec2::X, |s| pos2(s[0], s[1]));
                let start = if matches!(reach, Some(Reach::Aim(..))) {
                    aimed(at, (at - from).normalized() * (AIM_DOT * scale), scale)
                } else {
                    from.lerp(at, 0.5)
                };
                lineup.points = vec![on_map(start)];
            }
        }
        _ => lineup.points.clear(),
    }
}

/// Where the dot that turns something at `at` goes, `ahead` of it, brought in
/// along that line to stay on the map, or behind it against the map's edge.
fn aimed(at: Pos2, ahead: Vec2, scale: f32) -> Pos2 {
    let room = |at: f32, ahead: f32| match ahead {
        0.0 => 1.0,
        over if over > 0.0 => (1.0 - at) / over,
        under => -at / under,
    };
    let share = room(at.x, ahead.x).min(room(at.y, ahead.y)).clamp(0.0, 1.0);
    if ahead.length() * share < CLOSEST_DOT * scale {
        at - ahead
    } else {
        at + ahead * share
    }
}

/// Moves where a lineup lands, and the dot a turret looks at along with it, so
/// that it goes on facing the same way.
fn land_at(lineup: &mut Lineup, scale: Option<f32>, to: [f32; 2]) {
    let was = lineup.land.replace(to);
    if matches!(
        lineup.ability.as_deref().and_then(areas::reach),
        Some(Reach::Aim(..))
    ) && let (Some(was), Some(dot)) = (was, lineup.points.first_mut())
    {
        let ahead = vec2(dot[0] - was[0], dot[1] - was[1]);
        *dot = on_map(aimed(pos2(to[0], to[1]), ahead, scale.unwrap_or_default()));
    }
}

fn within(from: [f32; 2], p: [f32; 2], most: f32) -> [f32; 2] {
    let way = pos2(p[0], p[1]) - pos2(from[0], from[1]);
    if way.length() <= most {
        return p;
    }
    let at = pos2(from[0], from[1]) + way.normalized() * most;
    [at.x, at.y]
}

fn snapped(atlas: &Atlas, draft: &Draft, spot: [f32; 2], place: Place) -> [f32; 2] {
    let (lineup, own) = (&draft.lineup, draft.id());
    let Some(scale) = scale_of(atlas, &lineup.map) else {
        return spot;
    };
    atlas
        .lineups
        .iter()
        .filter(|l| l.map == lineup.map && (own.is_none() || own != l.id.as_ref()))
        .filter_map(|l| match place {
            Place::Land | Place::More | Place::Point(_) => l.land,
            Place::Stand => l
                .stand
                .filter(|_| l.agent.eq_ignore_ascii_case(&lineup.agent)),
        })
        .map(|p| ((p[0] - spot[0]).hypot(p[1] - spot[1]), p))
        .filter(|(far, _)| *far <= SAME_SPOT * scale)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(spot, |(_, p)| p)
}

/// Puts down what is being placed.
fn click(atlas: &Atlas, draft: &mut Draft, square: Square, at: Pos2) {
    let scale = scale_of(atlas, &draft.lineup.map);
    if bend(draft, scale, square, at) {
        return;
    }
    let placed = match draft.placing {
        Place::Stand => draft.lineup.stand.is_some(),
        Place::Land => draft.lineup.land.is_some(),
        Place::More | Place::Point(_) => false,
    };
    // A click on a pin or a small dot isn't a new place for this one,
    // which has no undo.
    if placed && nearest(&draft.lineup, square, at).is_some() {
        return;
    }
    let spot = shapes::spot(square, at);
    match draft.placing {
        Place::Stand => {
            draft.lineup.stand = Some(snapped(atlas, draft, spot, Place::Stand));
            if draft.lineup.land.is_none() {
                draft.placing = Place::Land;
            }
        }
        Place::Land => {
            let spot = snapped(atlas, draft, spot, Place::Land);
            land_at(&mut draft.lineup, scale, spot);
        }
        Place::More => {
            let most = areas::spots(draft.lineup.ability.as_deref()).map_or(1, |s| s.0);
            let lands = Lineup {
                stand: None,
                ..draft.lineup.clone()
            };
            let points = &mut draft.lineup.points;
            match nearest(&lands, square, at) {
                Some(Place::Point(index)) => {
                    points.remove(index);
                }
                None if points.len() + 1 < most => points.push(spot),
                _ => {}
            }
        }
        Place::Point(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{bend, click, follow, grab, settle};
    use crate::lineups::draft::Draft;
    use crate::lineups::plan::testing::{BIG, close, form, open};
    use crate::lineups::plan::{Mode, Place, Square, View};
    use egui::{Rect, pos2, vec2};
    use overseer_core::{Atlas, Lineup, Plan};

    #[test]
    fn a_drag_places_a_lineup_and_moves_its_pins() {
        let square = Square {
            rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0)),
            turn: 0,
        };
        let mut view = View {
            map: Some("Ascent".to_owned()),
            ..View::default()
        };
        view.mode = Mode::Edit(Box::new(view.draft()));
        grab(&Atlas::default(), open(&mut view), square, pos2(20.0, 30.0));
        follow(
            &Atlas::default(),
            open(&mut view),
            square,
            pos2(40.0, 40.0),
            false,
        );
        follow(
            &Atlas::default(),
            open(&mut view),
            square,
            pos2(60.0, 10.0),
            true,
        );
        let Mode::Edit(draft) = &view.mode else {
            panic!("the lineup should still be open");
        };
        assert_eq!(draft.lineup.stand, Some([0.2, 0.3]));
        assert_eq!(draft.lineup.land, Some([0.6, 0.1]));
        assert!(draft.grab.is_none(), "the pin is still held");
        assert_eq!(draft.placing, Place::Land);

        grab(&Atlas::default(), open(&mut view), square, pos2(22.0, 31.0));
        follow(
            &Atlas::default(),
            open(&mut view),
            square,
            pos2(25.0, 50.0),
            true,
        );
        let Mode::Edit(draft) = &view.mode else {
            panic!("the lineup should still be open");
        };
        let moved = draft.lineup.stand;
        assert!(close(moved, [0.23, 0.49]), "the stand pin moved: {moved:?}");
        assert_eq!(draft.lineup.land, Some([0.6, 0.1]), "and only that pin");

        grab(&Atlas::default(), open(&mut view), square, pos2(70.0, 70.0));
        follow(
            &Atlas::default(),
            open(&mut view),
            square,
            pos2(71.0, 70.0),
            true,
        );
        let Mode::Edit(draft) = &view.mode else {
            panic!("the lineup should still be open");
        };
        assert_eq!(draft.lineup.stand, moved, "a slow click isn't a throw");
        assert_eq!(draft.lineup.land, Some([0.71, 0.7]), "it lands there");
    }

    fn pins(view: &mut View) -> &mut Lineup {
        &mut open(view).lineup
    }

    #[test]
    fn a_range_limit_doesnt_add_up_over_a_drag() {
        let atlas = Atlas::default();
        let mut view = form("Sky Smoke", [0.2, 0.5], [0.5, 0.5]);
        let scale = Some(0.000_07);
        grab(&atlas, open(&mut view), BIG, pos2(200.0, 500.0));
        follow(&atlas, open(&mut view), BIG, pos2(0.0, 0.0), false);
        settle(pins(&mut view), scale, None);
        assert!(!close(pins(&mut view).land, [0.5, 0.5]), "it was in range");
        follow(&atlas, open(&mut view), BIG, pos2(210.0, 500.0), true);
        settle(pins(&mut view), scale, None);
        assert!(close(pins(&mut view).land, [0.5, 0.5]));
    }

    #[test]
    fn a_new_turret_faces_away_from_its_whole_throw() {
        let atlas = Atlas::default();
        let mut view = form("TURRET", [0.2, 0.2], [0.3, 0.2]);
        grab(&atlas, open(&mut view), BIG, pos2(500.0, 500.0));
        follow(&atlas, open(&mut view), BIG, pos2(498.0, 500.0), false);
        settle(pins(&mut view), Some(0.000_07), None);
        follow(&atlas, open(&mut view), BIG, pos2(700.0, 500.0), true);
        settle(pins(&mut view), Some(0.000_07), None);
        let aim = pins(&mut view).points.first().copied();
        assert!(close(aim, [0.77, 0.5]), "{aim:?}");
    }

    #[test]
    fn a_turret_and_a_trip_at_the_edge_stay_on_the_map() {
        for (ability, land) in [("TURRET", [0.99, 0.5]), ("Trapwire", [0.5, 0.999])] {
            let mut view = form(ability, [0.5, 0.5], land);
            let lineup = pins(&mut view);
            settle(lineup, Some(0.000_07), None);
            let inside = |p: &[f32; 2]| p.iter().all(|v| (0.0..=1.0).contains(v));
            assert!(!lineup.points.is_empty());
            assert!(lineup.points.iter().all(inside), "{:?}", lineup.points);
            let land = lineup.land.unwrap_or_default();
            assert!(!lineup.points.iter().any(|p| close(Some(*p), land)));
        }
    }

    fn scaled() -> Atlas {
        Atlas {
            maps: vec![Plan {
                scale: Some(0.000_07),
                ..Plan::default()
            }],
            ..Atlas::default()
        }
    }

    #[test]
    fn a_trip_stays_turned_once_its_end_is_let_go() {
        let mut view = form("Trapwire", [0.2, 0.5], [0.5, 0.5]);
        settle(pins(&mut view), Some(0.000_07), None);
        grab(&scaled(), open(&mut view), BIG, pos2(500.0, 521.0));
        follow(&scaled(), open(&mut view), BIG, pos2(479.0, 500.0), true);
        settle(pins(&mut view), Some(0.000_07), None);
        let ends = pins(&mut view).points.clone();
        assert!(ends.iter().all(|p| (p[1] - 0.5).abs() < 1e-4), "{ends:?}");
    }

    #[test]
    fn a_turret_goes_on_facing_the_same_way_when_it_is_moved() {
        let mut view = form("TURRET", [0.2, 0.5], [0.5, 0.5]);
        settle(pins(&mut view), Some(0.000_07), None);
        let clicked = |view: &mut View, at: f32| {
            click(&scaled(), open(view), BIG, pos2(at, 500.0));
            let lineup = pins(view);
            (lineup.land, lineup.points.first().copied())
        };
        let (land, aim) = clicked(&mut view, 700.0);
        assert!(
            close(land, [0.7, 0.5]) && close(aim, [0.77, 0.5]),
            "{aim:?}"
        );
        let (land, aim) = clicked(&mut view, 770.0);
        assert!(
            close(land, [0.7, 0.5]) && close(aim, [0.77, 0.5]),
            "its own dot"
        );
        let (land, _) = clicked(&mut view, 200.0);
        assert!(close(land, [0.7, 0.5]), "onto where you stand");
    }

    fn full_wall() -> View {
        let mut view = form("High Tide", [0.2, 0.5], [0.5, 0.5]);
        pins(&mut view).points = (1..=8_u8)
            .map(|n| [f32::from(n).mul_add(0.03, 0.2), 0.5])
            .collect();
        view
    }

    #[test]
    fn a_wall_with_every_bend_stays_as_it_is() {
        let mut view = full_wall();
        let before = pins(&mut view).clone();
        click(&scaled(), open(&mut view), BIG, pos2(470.0, 500.0));
        grab(&scaled(), open(&mut view), BIG, pos2(470.0, 500.0));
        follow(&scaled(), open(&mut view), BIG, pos2(500.0, 560.0), true);
        assert_eq!(*pins(&mut view), before);
    }

    #[test]
    fn a_wall_is_only_bent_while_its_landing_is_picked() {
        let mut view = form("High Tide", [0.2, 0.5], [0.5, 0.5]);
        if let Mode::Edit(draft) = &mut view.mode {
            draft.placing = Place::Stand;
        }
        click(&scaled(), open(&mut view), BIG, pos2(300.0, 500.0));
        assert_eq!(pins(&mut view).stand, Some([0.3, 0.5]));
        assert!(pins(&mut view).points.is_empty());
    }

    #[test]
    fn it_can_land_right_beside_where_you_stand() {
        for ability in ["TURRET", "High Tide"] {
            let mut view = form(ability, [0.2, 0.5], [0.0, 0.0]);
            pins(&mut view).land = None;
            click(&scaled(), open(&mut view), BIG, pos2(210.0, 500.0));
            assert_eq!(pins(&mut view).land, Some([0.21, 0.5]), "{ability}");
        }
    }

    #[test]
    fn the_nearest_smoke_is_the_one_taken_off() {
        let mut view = form("Sky Smoke", [0.2, 0.2], [0.8, 0.8]);
        pins(&mut view).points = vec![[0.5, 0.5], [0.52, 0.5]];
        if let Mode::Edit(draft) = &mut view.mode {
            draft.placing = Place::More;
        }
        click(&scaled(), open(&mut view), BIG, pos2(513.0, 500.0));
        assert_eq!(pins(&mut view).points, [[0.5, 0.5]]);
    }

    #[test]
    fn a_pin_held_still_stays_where_it_is() {
        let mut view = form("TURRET", [0.2, 0.5], [0.5, 0.5]);
        settle(pins(&mut view), Some(0.000_07), None);
        for at in [pos2(512.0, 500.0), pos2(578.0, 505.0)] {
            grab(&scaled(), open(&mut view), BIG, at);
            follow(&scaled(), open(&mut view), BIG, at, true);
            let aim = pins(&mut view).points.first().copied();
            assert!(close(pins(&mut view).land, [0.5, 0.5]) && close(aim, [0.57, 0.5]));
        }
    }

    #[test]
    fn a_pin_isnt_drawn_to_its_own_saved_copy() {
        let mut view = form("TURRET", [0.2, 0.5], [0.5, 0.5]);
        let Mode::Edit(draft) = &mut view.mode else {
            panic!("the lineup should still be open");
        };
        draft.lineup.map = "Ascent".to_owned();
        draft.give_id();
        let mut atlas = scaled();
        for plan in &mut atlas.maps {
            "Ascent".clone_into(&mut plan.name);
        }
        let near = [0.505, 0.5];
        atlas.lineups.push(draft.sent());
        let land = |draft: &Draft| Some(super::snapped(&atlas, draft, near, Place::Land));
        assert!(close(land(draft), near));
        draft.new_id = None;
        assert!(close(land(draft), [0.5, 0.5]), "it is near enough");
    }

    #[test]
    fn fitting_a_saved_lineup_again_is_no_change() {
        let saved = Draft::of(&Lineup {
            id: Some("a".to_owned()),
            ability: Some("Trapwire".to_owned()),
            stand: Some([0.2, 0.5]),
            land: Some([0.5, 0.5]),
            points: vec![[0.5, 0.478], [0.5, 0.522]],
            ..Lineup::default()
        });
        let mut view = View {
            mode: Mode::Edit(Box::new(saved)),
            ..View::default()
        };
        let ctx = egui::Context::default();
        super::tidy(&ctx, &scaled(), &mut view);
        assert!(!close(
            pins(&mut view).points.first().copied(),
            [0.5, 0.478]
        ));
        let started = |view: &View| matches!(&view.mode, Mode::Edit(d) if d.started());
        assert!(!started(&view));
        pins(&mut view).land = Some([0.6, 0.5]);
        super::tidy(&ctx, &scaled(), &mut view);
        assert!(started(&view));
    }

    #[test]
    fn the_stand_pin_is_held_by_its_corner_too() {
        let mut view = form("TURRET", [0.2, 0.5], [0.5, 0.5]);
        grab(&scaled(), open(&mut view), BIG, pos2(212.5, 512.5));
        follow(&scaled(), open(&mut view), BIG, pos2(312.5, 512.5), true);
        assert!(close(pins(&mut view).stand, [0.3, 0.5]));
        assert_eq!(pins(&mut view).land, Some([0.5, 0.5]));
    }

    #[test]
    fn a_click_on_a_placed_pin_leaves_it_alone() {
        let mut view = form("TURRET", [0.2, 0.5], [0.5, 0.5]);
        click(&scaled(), open(&mut view), BIG, pos2(510.0, 500.0));
        assert_eq!(pins(&mut view).land, Some([0.5, 0.5]));
        click(&scaled(), open(&mut view), BIG, pos2(560.0, 700.0));
        assert_eq!(pins(&mut view).land, Some([0.56, 0.7]));
    }

    #[test]
    fn a_turret_near_the_edge_keeps_its_angle() {
        let mut view = form("TURRET", [0.785, 0.3], [0.985, 0.5]);
        let lineup = pins(&mut view);
        settle(lineup, Some(0.000_07), None);
        let [x, y] = lineup.points.first().copied().unwrap();
        assert!(
            ((x - 0.985) - (y - 0.5)).abs() < 1e-4 && x <= 1.0,
            "{x} {y}"
        );
    }

    #[test]
    fn a_new_throw_starts_a_wall_without_the_old_bends() {
        let mut view = form("High Tide", [0.2, 0.2], [0.4, 0.2]);
        pins(&mut view).points = vec![[0.3, 0.25]];
        grab(&Atlas::default(), open(&mut view), BIG, pos2(700.0, 800.0));
        assert!(pins(&mut view).points.is_empty());
    }

    #[test]
    fn placing_more_leaves_the_first_landing_alone() {
        let mut view = form("Sky Smoke", [0.2, 0.5], [0.3, 0.5]);
        if let Mode::Edit(draft) = &mut view.mode {
            draft.placing = Place::More;
        }
        click(&Atlas::default(), open(&mut view), BIG, pos2(302.0, 500.0));
        assert!(pins(&mut view).points.is_empty());

        let ctx = egui::Context::default();
        pins(&mut view).ability = Some("Orbital Strike".to_owned());
        super::tidy(&ctx, &Atlas::default(), &mut view);
        assert!(matches!(&view.mode, Mode::Edit(d) if d.placing == Place::Land));
    }

    #[test]
    fn the_nearest_pin_is_taken() {
        let atlas = Atlas::default();
        let mut trip = form("Trapwire", [0.2, 0.5], [0.5, 0.5]);
        pins(&mut trip).points = vec![[0.5, 0.49], [0.5, 0.51]];
        for (at, place) in [(500.0, Place::Land), (508.0, Place::Point(1))] {
            grab(&atlas, open(&mut trip), BIG, pos2(500.0, at));
            let Mode::Edit(draft) = &trip.mode else {
                panic!("the lineup should still be open");
            };
            assert_eq!(draft.grab.as_ref().map(|h| h.place), Some(place));
        }

        let mut wall = form("High Tide", [0.2, 0.5], [0.5, 0.5]);
        click(&atlas, open(&mut wall), BIG, pos2(503.0, 500.0));
        assert!(pins(&mut wall).points.is_empty(), "a bend under the pin");
        assert_eq!(pins(&mut wall).land, Some([0.5, 0.5]));
        let Mode::Edit(draft) = &mut wall.mode else {
            panic!("the lineup should still be open");
        };
        assert!(bend(draft, Some(0.000_07), BIG, pos2(350.0, 500.0)));
        assert_eq!(draft.lineup.points.len(), 1);
    }

    #[test]
    fn moving_another_smoke_keeps_placing_more() {
        let atlas = Atlas::default();
        let mut view = form("Sky Smoke", [0.2, 0.5], [0.3, 0.5]);
        pins(&mut view).points = vec![[0.4, 0.5]];
        if let Mode::Edit(draft) = &mut view.mode {
            draft.placing = Place::More;
        }
        grab(&atlas, open(&mut view), BIG, pos2(400.0, 500.0));
        follow(&atlas, open(&mut view), BIG, pos2(410.0, 500.0), true);
        click(&atlas, open(&mut view), BIG, pos2(300.0, 700.0));
        let lineup = pins(&mut view);
        assert_eq!(lineup.land, Some([0.3, 0.5]), "the first smoke jumped");
        assert_eq!(lineup.points.len(), 2);
    }
}
