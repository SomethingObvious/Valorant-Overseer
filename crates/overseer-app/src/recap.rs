//! Your last match and how your rating is going, for the screens with nobody
//! else on them yet.

use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_core::{Board, Game};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{colour, motion, size, space};

use crate::board::paint;
use crate::history::{self, Measure};
use crate::panel;

#[derive(Debug)]
pub(crate) struct Recap<'a> {
    pub(crate) games: &'a [Game],
    /// Why there are no games, when there are none.
    pub(crate) said: Option<String>,
    pub(crate) now_ms: i64,
    /// The first read of your games hasn't come back.
    pub(crate) loading: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Drew {
    pub(crate) session: bool,
    /// The game that was clicked.
    pub(crate) game: Option<String>,
}

/// The width that fits the match and the session side by side.
const ABREAST: f32 = 700.0;
const BETWEEN: f32 = 32.0;
const HEAD: f32 = 24.0;
const MEASURES: f32 = 56.0;
/// The line under the verdict that says what it is held against.
const OVER: f32 = 20.0;
const STRIP: f32 = 52.0;
const STRIPS: usize = 2;
const NET: f32 = 48.0;
const BARS: f32 = 96.0;
const CLIMB: f32 = 56.0;
const SESSION: f32 = HEAD + space::MD + NET + BARS + space::LG + CLIMB;

/// How much height the recap may take.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Room {
    /// It draws nothing when the match itself doesn't fit.
    Most(f32),
    /// It's always drawn, and leaves out a game under the match only when
    /// that makes it fit in this much.
    Spare(f32),
}

/// What gets drawn, and how tall it is.
#[derive(Debug, Clone, Copy)]
struct Plan {
    left: f32,
    abreast: bool,
    session: bool,
    /// The height of the match without the games under it.
    last: f32,
    strips: usize,
    match_tall: f32,
    tall: f32,
}

/// The words are `words` tall, and `games` is none when there is no match.
fn plan(width: f32, room: Room, (words, games): (f32, usize)) -> Option<Plan> {
    let abreast = width >= ABREAST;
    let left = left(width);
    let any = games > 0;
    let last = HEAD + space::LG + words + if any { space::MD + MEASURES } else { 0.0 };
    let under = last + space::XXL + SESSION;
    let (room, always) = match room {
        Room::Most(room) => (room, false),
        Room::Spare(room) if abreast => (room, true),
        Room::Spare(_) => (f32::INFINITY, true),
    };
    let alone = if abreast { last.max(SESSION) } else { last };
    if room < alone && !always {
        return None;
    }
    let session = any && (abreast || room >= under);
    let taken = if abreast || !session { last } else { under };
    let strips = ((room - taken - space::MD) / (STRIP + space::MD)).max(0.0) as usize;
    let strips = if room < alone {
        // The page has to scroll either way, so nothing is left out.
        STRIPS
    } else {
        strips.min(STRIPS)
    };
    let strips = strips.min(games);
    let match_tall = if strips == 0 {
        last
    } else {
        (STRIP + space::MD).mul_add(strips as f32, last + space::MD)
    };
    let tall = match (session, abreast) {
        (true, true) => match_tall.max(SESSION),
        (true, false) => match_tall + space::XXL + SESSION,
        (false, _) => match_tall,
    };
    Some(Plan {
        left,
        abreast,
        session,
        last,
        strips,
        match_tall,
        tall,
    })
}

/// How wide the match is, beside the session or over it.
fn left(width: f32) -> f32 {
    if width >= ABREAST {
        (width - BETWEEN) * 5.0 / 9.0
    } else {
        width
    }
}

pub(crate) fn draw(ui: &mut Ui, recap: &Recap<'_>, board: &Board, room: Room) -> Drew {
    let width = ui.available_width();
    if recap.loading {
        return loading(ui, room);
    }
    let words = headline(ui, recap, left(width));
    let over = averaged(recap).map_or(0.0, |_| OVER);
    let sizes = (words.size().y + over, recap.games.len());
    let Some(plan) = plan(width, room, sizes) else {
        return Drew::default();
    };
    let mut drew = Drew {
        session: plan.session,
        game: None,
    };
    let (rect, _response) = ui.allocate_exact_size(vec2(width, plan.tall), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return drew;
    }
    let area = Rect::from_min_size(rect.min, vec2(plan.left, plan.match_tall));
    drew.game = last_match(ui, recap, (area, plan.last), words, plan.strips);
    if plan.session {
        session(ui, recap, board, beside(rect, &plan));
    }
    drew
}

/// Where the session goes: right of the match, or under it.
fn beside(rect: Rect, plan: &Plan) -> Rect {
    let top = if plan.abreast {
        pos2(rect.left() + plan.left + BETWEEN, rect.top())
    } else {
        pos2(rect.left(), rect.bottom() - SESSION)
    };
    Rect::from_min_max(top, pos2(rect.right(), top.y + SESSION))
}

/// The place your games take once they're read, so the store under them
/// doesn't move when they are.
fn loading(ui: &mut Ui, room: Room) -> Drew {
    let width = ui.available_width();
    let words = history::headline(ui.painter(), "Loading", 26.0, left(width));
    let Some(plan) = plan(width, room, (words.size().y + OVER, STRIPS)) else {
        return Drew::default();
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, plan.tall), Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "Loading your games")
    });
    let area = Rect::from_min_size(rect.min, vec2(plan.left, plan.match_tall));
    let mut blocks = vec![(area, "Last Match", "Loading")];
    if plan.session {
        blocks.push((beside(rect, &plan), "Last Session", ""));
    }
    for (area, title, right) in blocks {
        let head = Rect::from_min_size(area.min, vec2(area.width(), HEAD));
        paint::heading(ui.painter(), head, title, right, 17.0);
        let body = area.with_min_y(head.bottom() + space::LG);
        paint::slab(ui.painter(), body, colour::BG_RAISED, 0.0, true);
    }
    Drew {
        session: plan.session,
        game: None,
    }
}

const fn newest<'a>(recap: &Recap<'a>) -> Option<&'a Game> {
    recap.games.first()
}

fn measured(recap: &Recap<'_>) -> Vec<Measure> {
    newest(recap)
        .and_then(|game| Some(history::measures(history::you(game)?, game.usual.as_ref())))
        .unwrap_or_default()
}

fn averaged(recap: &Recap<'_>) -> Option<String> {
    let _verdict = history::verdict(&measured(recap))?;
    let game = newest(recap)?;
    Some(history::averaged(game, game.usual.as_ref()?))
}

fn headline(ui: &Ui, recap: &Recap<'_>, width: f32) -> std::sync::Arc<egui::Galley> {
    let painter = ui.painter();
    if let Some(game) = newest(recap) {
        let said = history::verdict(&measured(recap)).unwrap_or_else(|| {
            [game.result.as_deref(), game.map.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" on ")
        });
        return history::headline(painter, &said, 26.0, width);
    }
    painter.layout(
        recap.said.clone().unwrap_or_default(),
        Face::Body.at(size::BODY),
        colour::TEXT_DIM,
        width,
    )
}

fn last_match(
    ui: &Ui,
    recap: &Recap<'_>,
    (area, last): (Rect, f32),
    words: std::sync::Arc<egui::Galley>,
    strips: usize,
) -> Option<String> {
    let painter = ui.painter().clone();
    let game = newest(recap);
    let ctx = ui.ctx();
    let key = game.and_then(|g| g.match_id.as_deref()).unwrap_or("");
    let head_t = motion::enter(ctx, egui::Id::new(("recap-head", key)), 0.0);
    let mut head_paint = painter.clone();
    head_paint.multiply_opacity(head_t);
    let head_lift = (motion::RISE * 0.6) * (1.0 - head_t);
    let when = game
        .and_then(|g| g.started_at)
        .map_or_else(String::new, |at| history::ago(recap.now_ms, at));
    let head = Rect::from_min_size(area.min + vec2(0.0, head_lift), vec2(area.width(), HEAD));
    paint::heading(&head_paint, head, "Last Match", &when, 17.0);
    let verdict = words.text().to_owned();
    let below = head.bottom() + space::LG;
    let under = below + words.size().y;
    let over = averaged(recap);
    if let Some(over) = &over {
        head_paint.text(
            pos2(area.left(), under + OVER),
            Align2::LEFT_BOTTOM,
            over,
            Face::Body.at(size::LABEL + 1.0),
            colour::TEXT_DIM,
        );
    }
    let figures = under + over.as_ref().map_or(0.0, |_| OVER) + space::MD;
    head_paint.galley(pos2(area.left(), below), words, colour::TEXT_DIM);
    let measures = measured(recap);
    draw_measures(ctx, &painter, (area, figures), &measures, key);
    let spoken = ui.interact(
        area.with_max_y(area.top() + last),
        ui.id().with("recap-match"),
        Sense::hover(),
    );
    spoken.widget_info(|| {
        let figures: Vec<String> = measures.iter().map(Measure::spoken).collect();
        let said = format!(
            "Last match, {when}. {verdict}. {}{}",
            over.as_ref()
                .map_or_else(String::new, |over| format!("{over}. ")),
            figures.join(", ")
        );
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, said)
    });
    draw_strips(ui, &painter, (area, last), (recap.games, strips), key)
}

fn draw_measures(
    ctx: &egui::Context,
    painter: &egui::Painter,
    (area, figures): (Rect, f32),
    measures: &[Measure],
    key: &str,
) {
    let column = area.width() / measures.len().max(1) as f32;
    for (at, measure) in measures.iter().enumerate() {
        let t = motion::enter(
            ctx,
            egui::Id::new(("recap-stat", key, at)),
            0.025f32.mul_add(at as f32, 0.03),
        );
        let mut tile = painter.clone();
        tile.multiply_opacity(t);
        let left = column.mul_add(at as f32, area.left());
        let y = (motion::RISE * 0.6).mul_add(1.0 - t, figures);
        stacked(&tile, pos2(left, y), measure);
    }
}

fn draw_strips(
    ui: &Ui,
    painter: &egui::Painter,
    (area, last): (Rect, f32),
    (games, strips): (&[Game], usize),
    key: &str,
) -> Option<String> {
    let mut clicked = None;
    for (at, game) in games.iter().take(strips).enumerate() {
        let t = motion::enter(
            ui.ctx(),
            egui::Id::new(("recap-strip", key, at)),
            0.05f32.mul_add(at as f32, 0.07),
        );
        let mut row_paint = painter.clone();
        row_paint.multiply_opacity(t);
        let base = (STRIP + space::MD).mul_add(at as f32, area.top() + last + space::XL);
        let top = (motion::RISE * 0.8).mul_add(1.0 - t, base);
        let rect = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), STRIP));
        if strip(ui, &row_paint, rect, game, at) {
            clicked.clone_from(&game.match_id);
        }
    }
    clicked
}

fn stacked(painter: &egui::Painter, at: egui::Pos2, measure: &Measure) {
    let text = |down: f32, text: &str, font: egui::FontId, tint: Color32| {
        let _drawn = caps_text(
            painter,
            at + vec2(0.0, down),
            Align2::LEFT_CENTER,
            text,
            font,
            tint,
        );
    };
    text(6.0, measure.head, paint::label(), colour::TEXT_FAINT);
    text(
        27.0,
        &measure.value(),
        Face::Heavy.at(23.0),
        colour::TEXT_STRONG,
    );
    if let Some((gap, tint)) = measure.gap() {
        text(48.0, &gap, Face::Display.at(size::BODY + 1.0), tint);
    }
}

fn strip(ui: &Ui, painter: &egui::Painter, rect: Rect, game: &Game, at: usize) -> bool {
    let id = ui.id().with(("recap-game", game.match_id.as_deref(), at));
    let hit = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    hit.widget_info(|| {
        let said = format!("{}, open it in History", history::spoken(game));
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, said)
    });
    let lift = ui.ctx().animate_bool_with_time(
        id,
        hit.hovered(),
        motion::lasting(ui.ctx(), motion::INSTANT),
    );
    let shade = [(0.0, 215), (0.45, 35), (0.75, 205), (1.0, 225)];
    crate::header::band(painter, rect, game.map.as_deref(), 200, &shade);
    painter.rect_filled(rect, 0, colour::TEXT_STRONG.gamma_multiply(0.06 * lift));
    result(painter, rect, game);
    hit.clicked()
}

/// The map, the score, your K/D/A and what the game moved, across `rect`.
fn result(painter: &egui::Painter, rect: Rect, game: &Game) {
    let middle = rect.center().y;
    let text = |x: f32, align: Align2, text: &str, points: f32, tint: Color32| {
        caps_text(
            painter,
            pos2(x, middle),
            align,
            text,
            Face::Heavy.at(points),
            tint,
        )
    };
    let map = game.map.as_deref().unwrap_or("Unknown Map");
    let named = text(
        rect.left() + space::XL,
        Align2::LEFT_CENTER,
        map,
        20.0,
        colour::TEXT_STRONG,
    );
    let tint = history::outcome(game);
    let mut end = named.right().max(rect.left() + 110.0) + space::XL;
    if let Some([ours, theirs]) = game.score {
        let ours = text(end, Align2::LEFT_CENTER, &ours.to_string(), 20.0, tint);
        let theirs = text(
            ours.right() + space::SM + 2.0,
            Align2::LEFT_CENTER,
            &theirs.to_string(),
            20.0,
            colour::TEXT_DIM,
        );
        end = theirs.right() + space::LG;
    }
    if let Some(result) = game.result.as_deref() {
        let chip = history::chip(
            painter,
            pos2(end, middle),
            Align2::LEFT_CENTER,
            result,
            tint,
        );
        end = chip.right() + space::LG;
    }
    let right = rect.right() - space::XL;
    let (moved, font, tint) = history::rated(game).map_or_else(
        || {
            let mode = game.mode.clone().unwrap_or_default();
            (mode, paint::label(), colour::TEXT_DIM)
        },
        |rr| {
            let tint = tinted(rr, colour::ENEMY);
            (panel::signed(rr), Face::Heavy.at(19.0), tint)
        },
    );
    let at = pos2(right, middle);
    let moved = caps_text(painter, at, Align2::RIGHT_CENTER, &moved, font, tint);
    if let Some(you) = history::you(game) {
        let kda = history::kda(you);
        let at = moved.left().min(right - 44.0) - space::XL;
        let wide = overseer_ui::text::caps_width(painter, &kda, Face::Heavy.at(17.0));
        if at - wide > end {
            let _kda = text(at, Align2::RIGHT_CENTER, &kda, 17.0, colour::TEXT_STRONG);
        }
    }
}

const fn tinted(rr: i64, down: Color32) -> Color32 {
    match rr.signum() {
        1 => colour::ALLY,
        -1 => down,
        _ => colour::TEXT_DIM,
    }
}

/// The ranked games of one sitting, oldest first.
#[derive(Debug, Default, PartialEq, Eq)]
struct Sitting {
    moves: Vec<i64>,
    won: usize,
    net: i64,
    actual: Option<i64>,
    /// Whether it ended long enough ago that the next game starts another.
    over: bool,
}

/// The backend's own rule for a session: two hours after a game of about 45 minutes.
const APART_MS: i64 = (120 + 45) * 60_000;

fn sitting(board: &Board, games: &[Game], now_ms: i64) -> Sitting {
    if let Some(session) = board.session.as_ref().filter(|s| !s.points.is_empty()) {
        let moves: Vec<i64> = session.points.iter().filter_map(|p| p.delta).collect();
        let won = |p: &&overseer_core::SessionPoint| {
            p.result
                .as_deref()
                .is_some_and(|r| r.eq_ignore_ascii_case("victory"))
        };
        return Sitting {
            won: session.points.iter().filter(won).count(),
            net: session.net.unwrap_or_else(|| moves.iter().sum()),
            actual: session.actual,
            moves,
            over: false,
        };
    }
    let mut out = Sitting::default();
    let mut later = None;
    for (rr, game) in games.iter().filter_map(|g| Some((history::rated(g)?, g))) {
        let Some(at) = game.started_at else { continue };
        if later.is_some_and(|later: i64| later - at >= APART_MS) {
            break;
        }
        if later.is_none() {
            out.over = now_ms - at >= APART_MS;
        }
        later = Some(at);
        out.moves.push(rr);
        out.net += rr;
        out.won += usize::from(game.result.as_deref() == Some("Victory"));
    }
    out.moves.reverse();
    out
}

fn session(ui: &Ui, recap: &Recap<'_>, board: &Board, raw_area: Rect) {
    let key = newest(recap)
        .and_then(|g| g.match_id.as_deref())
        .unwrap_or("");
    let t = motion::enter(ui.ctx(), egui::Id::new(("recap-session", key)), 0.04);
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(t);
    let lift = (motion::RISE * 0.6) * (1.0 - t);
    let area = raw_area.translate(vec2(0.0, lift));
    let sat = sitting(board, recap.games, recap.now_ms);
    let title = if sat.over { "Last Session" } else { "Session" };
    let won = format!("{} of {} won", sat.won, sat.moves.len());
    let none = sat.moves.is_empty();
    let head = Rect::from_min_size(area.min, vec2(area.width(), HEAD));
    paint::heading(&painter, head, title, if none { "" } else { &won }, 17.0);
    let climb = climbing(board, recap.games);
    let slab = Rect::from_min_max(
        pos2(raw_area.left(), raw_area.bottom() - CLIMB),
        raw_area.max,
    );
    let big = Rect::from_min_size(
        pos2(area.left(), head.bottom() + space::MD),
        vec2(area.width(), NET),
    );
    if none {
        painter.text(
            pos2(area.left(), head.bottom() + space::LG),
            Align2::LEFT_TOP,
            "Your RR for each game shows up here once you play ranked.",
            Face::Body.at(size::BODY),
            colour::TEXT_DIM,
        );
    } else {
        net(&painter, big, &sat);
        bars(
            &painter,
            Rect::from_min_max(big.left_bottom(), pos2(area.right(), big.bottom() + BARS)),
            &sat.moves,
            key,
        );
    }
    let (first, second) = climb.as_ref().map(Climb::words).unwrap_or_default();
    if climb.is_some() {
        let rung_t = motion::enter(ui.ctx(), egui::Id::new(("recap-rung", key)), 0.10);
        let mut rung_paint = ui.painter().clone();
        rung_paint.multiply_opacity(rung_t);
        let rung_slab = slab.translate(vec2(0.0, (motion::RISE * 0.6) * (1.0 - rung_t)));
        rung(&rung_paint, rung_slab, recap, (&first, &second));
    }
    let spoken = ui.interact(area, ui.id().with("recap-session"), Sense::hover());
    spoken.widget_info(|| {
        let rr = if none {
            "No ranked games".to_owned()
        } else {
            format!("{} RR, {won}", panel::signed(sat.net))
        };
        let said = format!("{title}. {rr}. {first}. {second}");
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, said)
    });
}

fn net(painter: &egui::Painter, area: Rect, sat: &Sitting) {
    let middle = area.center().y;
    let big = caps_text(
        painter,
        pos2(area.left(), middle),
        Align2::LEFT_CENTER,
        &panel::signed(sat.net),
        Face::Heavy.at(42.0),
        tinted(sat.net, colour::BAD),
    );
    let word = |x: f32, text: &str, tint: Color32| {
        caps_text(
            painter,
            pos2(x, middle + 2.0),
            Align2::LEFT_CENTER,
            text,
            Face::Display.at(size::TITLE),
            tint,
        )
    };
    let after = word(big.right() + space::MD, "RR", colour::TEXT);
    if let Some(moved) = sat.actual.filter(|moved| *moved != sat.net) {
        let label = word(after.right() + space::XL, "Actual", colour::TEXT_FAINT);
        let _moved = word(
            label.right() + space::SM,
            &panel::signed(moved),
            tinted(moved, colour::BAD),
        );
    }
}

/// The narrowest a game's bar and its RR get.
const CELL: f32 = 36.0;

fn bars(painter: &egui::Painter, area: Rect, moves: &[i64], key: &str) {
    let fit = (area.width() / CELL).max(1.0) as usize;
    let shown = moves
        .get(moves.len().saturating_sub(fit)..)
        .unwrap_or(moves);
    let cell = (area.width() / shown.len().max(1) as f32).min(88.0);
    let ctx = painter.ctx();
    for (at, &rr) in shown.iter().enumerate() {
        let grow = motion::enter(
            ctx,
            egui::Id::new(("recap-bar", key, at)),
            0.025f32.mul_add(at as f32, 0.06),
        );
        let left = cell.mul_add(at as f32, area.left());
        let mut ink = painter.clone();
        ink.multiply_opacity(grow);
        let scaled = rr.clamp(-30, 30) as f32 * grow;
        let tall = if rr < 0 {
            scaled.min(-f32::MIN_POSITIVE)
        } else {
            scaled
        };
        let bar = move_bar(
            &ink,
            (left + space::SM, cell - space::MD),
            area.center().y,
            (tall, tinted(rr, colour::ENEMY)),
        );
        let (y, align) = if rr < 0 {
            (bar.bottom() + space::SM, Align2::CENTER_TOP)
        } else {
            (bar.top() - space::SM, Align2::CENTER_BOTTOM)
        };
        let _rr = caps_text(
            &ink,
            pos2(bar.center().x, y),
            align,
            &panel::signed(rr),
            Face::Display.at(size::BODY),
            tinted(rr, colour::BAD),
        );
    }
}

/// A slanted bar standing on `middle`, or hanging from it when `tall` is
/// under nothing.
pub(crate) fn move_bar(
    painter: &egui::Painter,
    (left, wide): (f32, f32),
    middle: f32,
    (tall, tint): (f32, Color32),
) -> Rect {
    let top = if tall < 0.0 {
        middle
    } else {
        middle - tall.max(3.0)
    };
    let bar = Rect::from_min_size(pos2(left, top), vec2(wide, tall.abs().max(3.0)));
    painter.add(paint::slant(bar, true, true, tint));
    bar
}

/// What stands between you and the next rank.
#[derive(Debug, PartialEq, Eq)]
enum Climb {
    To {
        rr: i64,
        next: String,
        wins: Option<u32>,
        now: String,
    },
    Top {
        now: String,
        radiant: bool,
    },
    Unranked,
}

const IMMORTAL: u32 = 24;
const RADIANT: u32 = 27;

fn climb(tier: u32, rr: i64, gain: Option<f64>) -> Climb {
    let now = format!("{}, {rr} RR", rank_name(tier));
    if tier < 3 {
        return Climb::Unranked;
    }
    if tier >= IMMORTAL {
        return Climb::Top {
            now,
            radiant: tier >= RADIANT,
        };
    }
    let left = (100 - rr).max(1);
    Climb::To {
        rr: left,
        next: rank_name(tier + 1),
        wins: gain.map(|gain| (left as f64 / gain).ceil() as u32),
        now,
    }
}

impl Climb {
    fn words(&self) -> (String, String) {
        match self {
            Self::To {
                rr,
                next,
                wins,
                now,
            } => (
                format!("{rr} RR to {next}"),
                wins.map_or_else(
                    || format!("You're at {now}"),
                    |wins| {
                        let s = if wins == 1 { "" } else { "s" };
                        format!("About {} win{s} at your average gain", history::word(wins))
                    },
                ),
            ),
            Self::Top { now, radiant } => (
                now.clone(),
                if *radiant {
                    "That's the top rank".to_owned()
                } else {
                    "Ranks this high have no set RR for the next one".to_owned()
                },
            ),
            Self::Unranked => (
                "No Rank Yet".to_owned(),
                "Play your placement games to get one".to_owned(),
            ),
        }
    }
}

/// A tier's name, in Riot's words.
pub(crate) fn rank_name(tier: u32) -> String {
    let group = overseer_ui::rank_group(tier);
    let mut name = group.get(..1).unwrap_or_default().to_uppercase();
    name.push_str(group.get(1..).unwrap_or_default());
    if (3..RADIANT).contains(&tier) {
        return format!("{name} {}", tier.rem_euclid(3) + 1);
    }
    name
}

fn climbing(board: &Board, games: &[Game]) -> Option<Climb> {
    let (tier, rr) = standing(board, games)?;
    let gains: Vec<f64> = games
        .iter()
        .filter_map(history::rated)
        .filter(|rr| *rr > 0)
        .map(|rr| rr as f64)
        .collect();
    let gain = (!gains.is_empty()).then(|| gains.iter().sum::<f64>() / gains.len() as f64);
    Some(climb(tier, rr, gain))
}

/// Your rank and RR, from your row while it's live, or else from whichever is
/// newer of your saved row and your last ranked game.
pub(crate) fn standing(board: &Board, games: &[Game]) -> Option<(u32, i64)> {
    let row = |p: &overseer_core::Player| Some((p.rank_tier?, p.rr.unwrap_or_default()));
    if let Some(me) = board.players.iter().find(|p| p.is_self) {
        return row(me);
    }
    let game = games.iter().find(|g| g.tier_after.is_some_and(|t| t >= 3));
    let played = game.and_then(|g| g.started_at).unwrap_or(0) as f64 / 1000.0;
    let you = board.you.as_ref();
    you.filter(|you| you.at.unwrap_or(0.0) >= played)
        .and_then(|you| row(&you.player))
        .or_else(|| Some((game?.tier_after?, game?.rr_after.unwrap_or_default())))
        .or_else(|| row(&you?.player))
}

fn rung(painter: &egui::Painter, slab: Rect, recap: &Recap<'_>, (first, second): (&str, &str)) {
    painter.rect_filled(slab, 0, colour::BG_RAISED);
    painter.hline(slab.x_range(), slab.top() + 0.5, (1.0, colour::LINE));
    let you = newest(recap).and_then(history::you);
    let left = space::LG
        + you.map_or_else(
            || slab.left(),
            |you| {
                let face = Rect::from_min_size(slab.min + vec2(0.0, 1.0), vec2(96.0, CLIMB - 1.0));
                paint::crop(painter, &history::stand_in(you), face);
                face.right()
            },
        );
    let _first = caps_text(
        painter,
        pos2(left, slab.top() + 19.0),
        Align2::LEFT_CENTER,
        first,
        Face::Heavy.at(18.0),
        colour::TEXT_STRONG,
    );
    painter.text(
        pos2(left, slab.top() + 38.0),
        Align2::LEFT_CENTER,
        second,
        Face::Body.at(size::LABEL + 1.0),
        colour::TEXT,
    );
}

#[cfg(test)]
mod tests {
    use super::{Climb, Recap, Room, climb, draw, rank_name, sitting, standing};
    use egui::{Rect, pos2, vec2};
    use overseer_core::{Board, Game, Player, Saved};
    use overseer_ui::motion;

    fn game(hours_ago: i64, rr: Option<i64>) -> Game {
        Game {
            started_at: Some(-hours_ago * 3_600_000),
            rr_delta: rr,
            tier_after: rr.map(|_| 14),
            rr_after: Some(40),
            result: Some(
                if rr.unwrap_or(1) > 0 {
                    "Victory"
                } else {
                    "Defeat"
                }
                .to_owned(),
            ),
            ..Game::default()
        }
    }

    #[test]
    fn the_next_rank_is_a_hundred_rr_up_until_immortal() {
        assert_eq!(climb(15, 14, Some(19.0)).words().0, "86 RR to Platinum 2");
        assert_eq!(
            climb(15, 14, Some(19.0)).words().1,
            "About five wins at your average gain"
        );
        assert_eq!(
            climb(14, 90, Some(20.0)).words().1,
            "About one win at your average gain"
        );
        assert_eq!(climb(14, 90, None).words().1, "You're at Gold 3, 90 RR");
        assert_eq!(climb(23, 50, None).words().0, "50 RR to Immortal 1");
        assert_eq!(climb(24, 150, Some(20.0)).words().0, "Immortal 1, 150 RR");
        assert_eq!(climb(27, 500, None).words().0, "Radiant, 500 RR");
        assert_eq!(climb(0, 0, Some(20.0)), Climb::Unranked);
        assert_eq!(rank_name(3), "Iron 1");
        assert_eq!(rank_name(0), "Unranked");
    }

    #[test]
    fn a_long_break_ends_a_session_and_unranked_games_are_left_out() {
        let games = [
            game(1, Some(20)),
            game(2, None),
            game(3, Some(-15)),
            game(9, Some(18)),
        ];
        let sat = sitting(&Board::default(), &games, 0);
        assert_eq!(
            (sat.moves, sat.won, sat.net, sat.over),
            (vec![-15, 20], 1, 5, false)
        );
        assert!(sitting(&Board::default(), &games, 24 * 3_600_000).over);
        assert!(
            sitting(&Board::default(), &[game(1, None)], 0)
                .moves
                .is_empty()
        );
    }

    #[test]
    fn the_newer_of_your_row_and_your_last_game_says_your_rank() {
        let games = [game(1, Some(20))];
        let saved = |hours_ago: f64| Board {
            you: Some(Saved {
                player: Player {
                    rank_tier: Some(20),
                    rr: Some(5),
                    ..Player::default()
                },
                at: Some(-hours_ago * 3600.0),
            }),
            ..Board::default()
        };
        assert_eq!(standing(&saved(0.5), &games), Some((20, 5)));
        assert_eq!(standing(&saved(2.0), &games), Some((14, 40)));
        assert_eq!(standing(&saved(2.0), &[]), Some((20, 5)));
        assert_eq!(standing(&Board::default(), &[]), None);
    }

    #[test]
    fn recap_animates_smoothly_across_frames_when_motion_is_live() {
        let ctx = egui::Context::default();
        overseer_ui::fonts::install_fonts(&ctx);
        ctx.set_style_of(egui::Theme::Dark, overseer_ui::style());
        let games = [game(1, Some(20)), game(2, Some(-15))];
        let recap = Recap {
            games: &games,
            said: None,
            now_ms: 0,
            loading: false,
        };
        let board = Board::default();
        let mut progress = Vec::new();
        for time in [0.0, 0.12, 0.60] {
            let input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 600.0))),
                ..egui::RawInput::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                motion::set_still(ui.ctx(), false);
                let _drew = draw(ui, &recap, &board, Room::Most(600.0));
                progress.push(motion::enter(
                    ui.ctx(),
                    egui::Id::new(("recap-head", "")),
                    0.0,
                ));
            });
            out.textures_delta.clear();
        }
        assert!(progress.first().is_some_and(|&t| t <= 0.01));
        assert!(progress.get(1).is_some_and(|&t| t > 0.1 && t < 0.99));
        assert!(progress.get(2).is_some_and(|&t| (t - 1.0).abs() < 1e-4));

        let loading = Recap {
            games: &[],
            said: None,
            now_ms: 0,
            loading: true,
        };
        let heights = [&loading, &recap].map(|recap| {
            let mut used = 0.0;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    time: Some(1.0),
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 600.0))),
                    ..egui::RawInput::default()
                },
                |ui| {
                    let before = ui.cursor().top();
                    assert!(draw(ui, recap, &board, Room::Spare(600.0)).session);
                    used = ui.cursor().top() - before;
                },
            );
            out.textures_delta.clear();
            used
        });
        let [held, landed] = heights;
        // This game has no averages, and the place held is for one that does.
        assert!(
            (held - landed - super::OVER).abs() < 1.0,
            "the place held is {held} tall and the games are {landed}"
        );
    }
}
