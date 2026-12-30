mod card;
mod foot;
pub(crate) mod grid;
mod heads;
mod ladder;
pub(crate) mod paint;
mod rows;
pub(crate) mod tip;

pub(crate) use grid::COLUMNS;
pub(crate) use heads::{PLATE, plate, plate_figures};
pub(crate) use rows::{agent_beside, few_games, fit, rr, shown_name};

use egui::{Margin, Rect, ScrollArea, Ui, pos2};
use overseer_core::Board;
use overseer_ui::{colour, motion, space};

use crate::notes::Notes;
use crate::recap::{self, Recap, Room};
use crate::sort::{self, Sort};
use rows::{ALLY, ENEMY, Look, Metrics, SMALL};

/// The margin down both sides of the board, wide enough on the left for a
/// party's tab to sit outside the rows.
pub(crate) const GUTTER: f32 = 22.0;

pub(crate) use card::HEIGHT as OVERLAY_HEIGHT;
pub(crate) use card::STRIP_MIDDLE;

const ITEM: f32 = space::SM;

pub(crate) const NARROW: f32 = 640.0;

/// How long the red slab takes to wipe off the enemy block when a lobby
/// lands.
const STINGER: f32 = 1.95;

const COUNT: f32 = 0.40;

const COUNT_DELAY: f32 = 0.10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Enemy,
    Ally,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Window,
    Overlay,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Scene<'a> {
    pub(crate) board: &'a Board,
    pub(crate) sort: &'a Sort,
    pub(crate) selected: Option<&'a str>,
    pub(crate) notes: &'a Notes,
    pub(crate) hidden: &'a [String],
    pub(crate) enemies_first: bool,
    pub(crate) team_kd: crate::settings::TeamKd,
    pub(crate) place: Place,
    pub(crate) still: bool,
    pub(crate) since: f32,
    pub(crate) lost: bool,
    /// Your last match, for the room under a lobby with nobody to size up.
    pub(crate) recap: Option<&'a Recap<'a>>,
    /// Your cached store sections, under Last Match while not in a match.
    pub(crate) store: Option<&'a crate::store::StoreView<'a>>,
}

#[derive(Debug, Default)]
pub(crate) struct Touched {
    pub(crate) drew: f32,
    pub(crate) clicked: Option<String>,
    pub(crate) hovered: Option<String>,
    pub(crate) heading: Option<&'static str>,
    pub(crate) worth: Option<String>,
    pub(crate) waiting: Option<Asked>,
    /// The past game that was clicked.
    pub(crate) game: Option<String>,
    /// An unopened Night Market offer clicked to reveal locally.
    pub(crate) flipped: Option<String>,
    /// The order the rows are in, from [`grid::Grid::sorted`].
    pub(crate) sorted: Sort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    LastStats,
    Reconnect,
}

pub(crate) fn teams(board: &Board, enemies_first: bool) -> [(Side, &str); 2] {
    let ours = our_team(board).unwrap_or("Blue");
    let theirs = if free_for_all(board) {
        EVERYONE
    } else if ours == "Blue" {
        "Red"
    } else {
        "Blue"
    };
    if enemies_first {
        [(Side::Enemy, theirs), (Side::Ally, ours)]
    } else {
        [(Side::Ally, ours), (Side::Enemy, theirs)]
    }
}

pub(crate) const EVERYONE: &str = "*";

/// Whether this is a deathmatch, where nobody is on Blue or Red.
// The number of teams can't say, as a custom game's observers are a third one
// and a 1v1 deathmatch has two.
fn free_for_all(board: &Board) -> bool {
    let mut teams = board
        .players
        .iter()
        .map(|p| p.team.as_deref())
        .chain([board.self_team.as_deref()])
        .flatten()
        .peekable();
    teams.peek().is_some() && !teams.any(is_side)
}

pub(crate) fn is_side(team: &str) -> bool {
    matches!(team, "Blue" | "Red")
}

/// Whether you're watching a custom game instead of playing in it.
pub(crate) fn observing(board: &Board) -> bool {
    board.self_team.as_deref().is_some_and(|t| !is_side(t)) && !free_for_all(board)
}

/// Whether a side is one to watch out for, which for an observer is both.
pub(crate) fn rival(board: &Board, side: Side) -> bool {
    side == Side::Enemy || observing(board)
}

/// The team drawn as yours, which for an observer is Blue.
fn our_team(board: &Board) -> Option<&str> {
    if observing(board) {
        Some("Blue")
    } else {
        board.self_team.as_deref()
    }
}

pub(crate) fn on(player: &overseer_core::Player, team: &str) -> bool {
    if team == EVERYONE {
        !player.is_self
    } else {
        player.team.as_deref() == Some(team)
    }
}

pub(crate) fn side_of(board: &Board, player: &overseer_core::Player) -> Side {
    let ours = our_team(board);
    if ours.is_some() && player.team.as_deref() == ours {
        Side::Ally
    } else {
        Side::Enemy
    }
}

pub(crate) fn roster<'a>(
    board: &'a Board,
    team: &str,
    sort: &Sort,
) -> Vec<&'a overseer_core::Player> {
    let mut players: Vec<&overseer_core::Player> =
        board.players.iter().filter(|p| on(p, team)).collect();
    sort::apply(&mut players, sort);
    players
}

pub(crate) fn order(board: &Board, sort: &Sort, enemies_first: bool) -> Vec<String> {
    teams(board, enemies_first)
        .iter()
        .flat_map(|(_side, team)| roster(board, team, sort))
        .filter_map(|p| p.puuid.clone())
        .collect()
}

pub(crate) fn step(order: &[String], from: Option<&str>, down: bool) -> Option<String> {
    let at = from.and_then(|id| order.iter().position(|o| o == id));
    let next = match (at, down) {
        (None, _) => 0,
        (Some(i), true) => (i + 1).min(order.len().saturating_sub(1)),
        (Some(i), false) => i.saturating_sub(1),
    };
    order.get(next).cloned()
}

pub(crate) fn next_after(among: &[String], from: Option<&str>) -> Option<String> {
    let first = among.first()?;
    let at = from.and_then(|id| among.iter().position(|f| f == id));
    Some(
        at.map_or(first, |i| among.get(i + 1).unwrap_or(first))
            .clone(),
    )
}

pub(crate) fn settling(since: f32, still: bool) -> bool {
    !still && since < (COUNT_DELAY + COUNT).max(STINGER) + 0.05
}

fn expo(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else {
        1.0 - (-10.0 * t.max(0.0)).exp2()
    }
}

pub(crate) fn draw(ui: &mut Ui, scene: &Scene<'_>) -> Touched {
    let mut touched = Touched::default();
    let order = teams(scene.board, scene.enemies_first);
    let frame = egui::Frame::NONE.inner_margin(Margin::symmetric(GUTTER as i8, 0));
    match scene.place {
        Place::Window => {
            let scrolled = ScrollArea::vertical()
                .id_salt("board")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let room = ui.available_rect_before_wrap();
                    let spare = ((room.width() - full_width()) / 2.0).max(0.0);
                    let inside = Rect::from_min_max(
                        pos2(room.left() + spare, room.top()),
                        pos2(room.right() - spare, room.bottom()),
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(inside), |ui| {
                        frame.show(ui, |ui| content(ui, scene, &order, &mut touched));
                    });
                });
            touched.drew = scrolled.content_size.y;
        }
        Place::Overlay => {
            touched = frame.show(ui, |ui| card::overlay(ui, scene, &order)).inner;
        }
    }
    touched
}

fn content(ui: &mut Ui, scene: &Scene<'_>, order: &[(Side, &str); 2], touched: &mut Touched) {
    let top = ui.cursor().top();
    ui.add_space(space::LG);
    let narrow = ui.available_width() < NARROW;
    let identity = identity(narrow);
    let mut hidden = scene.hidden.to_vec();
    if scene.board.players.iter().all(|p| p.met() == 0) {
        hidden.push("met".to_owned());
    }
    if scene.board.map.is_none() {
        hidden.push("map".to_owned());
    }
    let grid = grid::Grid::new(ui.available_width(), identity, &hidden);
    let moved = selection_moved(ui.ctx(), scene);
    touched.sorted = grid.sorted(scene.sort);
    let sorted = touched.sorted.clone();
    let mut shown = 0;
    let phase = (
        scene.board.state.as_deref(),
        scene.board.match_id.as_deref(),
    );
    // The column heads go over the first block drawn. In agent select the
    // enemy block is empty, so that is your own five.
    let mut headed = false;
    let mut blocks = 0usize;
    for (side, team) in order {
        let players = roster(scene.board, team, &sorted);
        if players.is_empty() {
            continue;
        }
        let delay = (blocks as f32) * 0.06;
        blocks += 1;
        shown += players.len();
        ui.push_id(team, |ui| {
            let plate_id = ui.id().with(("board-plate", phase, team));
            if motion::glide(ui, plate_id, delay, motion::RISE * 0.6, |ui| {
                heads::team(ui, scene.board, *side, team, (scene.place, scene.team_kd))
            }) {
                touched.worth = Some((*team).to_owned());
            }
            if !headed {
                headed = true;
                let head_id = ui.id().with(("board-heads", phase));
                if let Some(head) = motion::glide(ui, head_id, delay, motion::RISE * 0.5, |ui| {
                    heads::columns(ui, &grid, scene.sort)
                }) {
                    touched.heading = Some(head);
                }
            }
            block(
                ui,
                scene,
                (*side, team, narrow, moved, delay),
                &players,
                &grid,
                touched,
            );
        });
        ui.add_space(space::XL);
    }
    if shown == 0 {
        return;
    }
    let ladder_id = ui.id().with(("board-ladder", phase));
    motion::glide(ui, ladder_id, 0.14, motion::RISE * 0.6, |ui| {
        ladder::draw(ui, scene.board, order);
    });
    foot::notice(ui, scene.board);
    out_of_game(ui, scene, top, touched);
}

/// Your last game and the store, under a lobby that starts at `top`.
fn out_of_game(ui: &mut Ui, scene: &Scene<'_>, top: f32, touched: &mut Touched) {
    // Measured from the top of the list and not of the window, or scrolling
    // would change how much of the recap is drawn.
    let room = ui.clip_rect().height() - (ui.cursor().top() - top) - space::MD;
    let room = if scene.store.is_some() {
        Room::Spare(room - crate::store::tall(ui.available_width()) - space::XL)
    } else {
        Room::Most(room)
    };
    let drew = scene
        .recap
        .map(|recap| recap::draw(ui, recap, scene.board, room))
        .unwrap_or_default();
    touched.game = drew.game;
    if !drew.session {
        foot::session(ui, scene.board);
    }
    if let Some(store) = scene.store.filter(|s| s.visible()) {
        ui.add_space(crate::store::APART);
        touched.flipped = crate::store::draw(ui, store);
        ui.add_space(space::MD);
    }
}

pub(crate) const LAST_SELECTED: &str = "board-selected";

/// Keeps the list from scrolling to a pick nobody made.
pub(crate) fn picked_for_you(ctx: &egui::Context, id: &str) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(LAST_SELECTED), id.to_owned()));
}

/// Whether the selection went from one row to another since the last frame.
fn selection_moved(ctx: &egui::Context, scene: &Scene<'_>) -> bool {
    let key = egui::Id::new(LAST_SELECTED);
    let now = scene.selected.unwrap_or_default();
    let before = ctx.data(|d| d.get_temp::<String>(key));
    if before.as_deref() == Some(now) {
        return false;
    }
    ctx.data_mut(|d| d.insert_temp(key, now.to_owned()));
    let mut here = scene.board.players.iter();
    before.is_some_and(|before| here.any(|p| p.puuid.as_ref() == Some(&before)))
}

pub(crate) fn full_width() -> f32 {
    2.0f32.mul_add(GUTTER, identity(false) + grid::full())
}

pub(crate) fn identity(narrow: bool) -> f32 {
    if narrow {
        SMALL.crop() + space::LG + 116.0
    } else {
        ENEMY.crop() + space::LG + 196.0
    }
}

fn block(
    ui: &mut Ui,
    scene: &Scene<'_>,
    (side, team, narrow, moved, base_delay): (Side, &str, bool, bool, f32),
    players: &[&overseer_core::Player],
    grid: &grid::Grid,
    touched: &mut Touched,
) {
    let metrics: Metrics = match (side, narrow) {
        (Side::Enemy, true) => SMALL,
        (Side::Enemy, false) => ENEMY,
        (Side::Ally, _) => ALLY,
    };
    let counted = if scene.still {
        1.0
    } else {
        motion::eased(((scene.since - COUNT_DELAY) / COUNT).clamp(0.0, 1.0))
    };
    let phase = (
        scene.board.state.as_deref(),
        scene.board.match_id.as_deref(),
    );
    let top = ui.cursor().top();
    let mut placed = Vec::with_capacity(players.len());
    for (idx, player) in players.iter().enumerate() {
        let id = player.puuid.as_deref();
        let look = Look {
            side,
            metrics,
            selected: id.is_some() && id == scene.selected,
            noted: id.is_some_and(|id| scene.notes.has(id)),
            tag: id.and_then(|id| scene.notes.tag(id)),
            note: id.and_then(|id| scene.notes.text(id)),
            counted,
            still: scene.still,
            board: scene.board,
        };
        let fallback = if id.is_none() { idx } else { 0 };
        let row_id = ui.id().with(("board-row", phase, id, fallback));
        let delay = motion::stagger(idx, players.len()).mul_add(0.75, base_delay);
        let response = motion::glide(ui, row_id, delay, motion::RISE * 0.4, |ui| {
            rows::row(ui, player, grid, &look)
        });
        placed.push(response.rect);
        if look.selected && moved {
            response.scroll_to_me(None);
        }
        if response.clicked() {
            touched.clicked.clone_from(&player.puuid);
        }
        if response.hovered() {
            touched.hovered.clone_from(&player.puuid);
        }
    }
    let members: Vec<&overseer_core::Player> =
        scene.board.players.iter().filter(|p| on(p, team)).collect();
    let tints = paint::party_tints(&members, side);
    for party in paint::spines(players, &tints) {
        if let (Some(first), Some(last)) = (placed.get(party.rows.0), placed.get(party.rows.1)) {
            paint::spine(ui.painter(), &party, first.union(*last));
        }
    }
    if side == Side::Enemy && !scene.still && scene.since < STINGER {
        let area = Rect::from_min_max(
            pos2(ui.min_rect().left(), top),
            pos2(ui.max_rect().right(), ui.cursor().top()),
        );
        let from = area
            .width()
            .mul_add(expo(scene.since / STINGER), area.left());
        let cover = Rect::from_min_max(pos2(from, area.top()), area.max);
        if cover.width() > 1.0 {
            ui.painter()
                .add(paint::slant(cover, true, false, colour::ENEMY));
        }
    }
}

#[cfg(test)]
mod tests {
    use overseer_core::{Board, Player};

    use super::{EVERYONE, Side, teams};

    fn board(ours: Option<&str>, sides: &[&str]) -> Board {
        Board {
            self_team: ours.map(ToOwned::to_owned),
            players: sides
                .iter()
                .map(|team| Player {
                    team: Some((*team).to_owned()),
                    ..Player::default()
                })
                .collect(),
            ..Board::default()
        }
    }

    #[test]
    fn a_name_without_a_tag_stands_in() {
        let stands_in = |name: &str| {
            let player = Player {
                name: Some(name.to_owned()),
                ..Player::default()
            };
            super::shown_name(&player).2
        };
        assert!(stands_in("Jett"), "Riot's name service failed");
        assert!(!stands_in("Jett#EUW"));
    }

    #[test]
    fn only_a_deathmatch_puts_everybody_on_one_side() {
        let enemies = |board: &Board| teams(board, true)[0].1.to_owned();
        let custom = board(Some("Red"), &["Red", "Blue", "Neutral"]);
        assert_eq!(enemies(&custom), "Blue", "an observer isn't a deathmatch");
        let duel = board(Some("id-a"), &["id-a", "id-b"]);
        assert_eq!(enemies(&duel), EVERYONE, "a deathmatch of two");
        assert_eq!(enemies(&board(None, &["Blue", "Red"])), "Red");
        assert_eq!(teams(&custom, false)[0], (Side::Ally, "Red"));
        let watching = board(Some("Neutral"), &["Red", "Blue", "Neutral", "Neutral"]);
        assert_eq!(
            teams(&watching, true),
            [(Side::Enemy, "Red"), (Side::Ally, "Blue")],
            "an observer watches the two teams"
        );
        assert_eq!(
            watching
                .players
                .iter()
                .map(|p| super::side_of(&watching, p))
                .nth(1),
            Some(Side::Ally)
        );
    }

    #[test]
    fn the_pick_a_lobby_opens_with_does_not_scroll() {
        let ctx = egui::Context::default();
        let mut here = board(Some("Blue"), &["Blue", "Red", "Red"]);
        for (player, id) in here.players.iter_mut().zip(["me", "flagged", "other"]) {
            player.puuid = Some(id.to_owned());
        }
        let notes = crate::notes::Notes::default();
        let sort = crate::sort::Sort::default();
        let moved = |selected: &str| {
            let scene = super::Scene {
                board: &here,
                sort: &sort,
                selected: Some(selected),
                notes: &notes,
                hidden: &[],
                enemies_first: false,
                team_kd: crate::settings::TeamKd::Weighted,
                place: super::Place::Window,
                still: true,
                since: 0.0,
                lost: false,
                recap: None,
                store: None,
            };
            super::selection_moved(&ctx, &scene)
        };
        assert!(!moved("me"));
        super::picked_for_you(&ctx, "flagged");
        assert!(!moved("flagged"));
        assert!(moved("other"), "a pick of yours is scrolled to");
    }
}
