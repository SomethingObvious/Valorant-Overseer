//! What the window says while there is no board to draw: how far the
//! backend, the Riot client, VALORANT and the match have got, with the step
//! being waited on moving, so waiting reads apart from stuck.

use std::path::Path;
use std::time::Duration;

use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_core::{Board, Saved, Status};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{self, colour, motion, size, space};

use crate::board::paint;
use crate::board::{self, Asked, GUTTER};
use crate::controls::{self, Tone};
use crate::recap::{self, Recap, Room, rank_name};

const STEPS: [&str; 4] = ["Overseer", "Riot Client", "VALORANT", "Match"];

const TICK: f64 = 1.0 / 30.0;

/// How long the step being waited on moves for, in seconds. Each frame
/// redraws the whole window, and with VALORANT closed this screen can sit
/// there all day beside another game.
const LIVELY: f64 = 10.0;

const AWAY: f64 = 300.0;

/// How long the mark of the step being waited on takes to pulse once, in
/// seconds.
const BEAT: f64 = 1.2;

struct Stage<'a> {
    title: &'a str,
    detail: &'a str,
    step: usize,
    failed: bool,
}

fn stage<'a>(
    status: &'a Status,
    board: &'a Board,
    trouble: Option<(&'a str, &'a str)>,
) -> Stage<'a> {
    let said = board.notice.as_ref().and_then(|n| n.message.as_deref());
    let (title, detail, step, failed) = match (trouble, status, board.waiting.as_deref()) {
        (Some((title, why)), ..) => (title, why, 0, true),
        (None, Status::Connecting(_), _) => (
            "Starting Up",
            "Overseer is starting up, which takes a few seconds.",
            0,
            false,
        ),
        (None, Status::Lost(_), _) => (
            "Not Connected",
            "Overseer lost its connection and keeps trying by itself. Reconnect Now tries again straight away.",
            0,
            true,
        ),
        (None, Status::Live, Some("riot")) => (
            "Waiting for the Riot Client",
            "Open VALORANT, or sign in to the Riot Client if it's open already.",
            1,
            false,
        ),
        (None, Status::Live, Some("game")) => (
            "Waiting for VALORANT",
            "You're signed in. Your lobby shows up here once VALORANT reaches the menus.",
            2,
            false,
        ),
        (None, Status::Live, Some("match")) => (
            "Loading the Match",
            "Looking up everyone in it, which takes a few seconds.",
            3,
            false,
        ),
        (None, Status::Live, _) if board.state.as_deref() == Some("OFFLINE") => (
            "Couldn't Read VALORANT",
            said.unwrap_or(
                "Overseer keeps trying by itself. If you're past the login screen and this lasts, close VALORANT and open it again.",
            ),
            2,
            true,
        ),
        (None, Status::Live, _) => (
            "Looking for VALORANT",
            "Checking whether the Riot Client is open.",
            1,
            false,
        ),
    };
    Stage {
        title,
        detail,
        step,
        failed,
    }
}

/// Anything pressed on the waiting screen: a button, a past game, or an
/// unopened Night Market offer.
#[derive(Debug, Default)]
pub(super) struct Pressed {
    pub(super) asked: Option<Asked>,
    pub(super) game: Option<String>,
    pub(super) flipped: Option<String>,
}

pub(super) fn empty(
    ui: &mut Ui,
    (status, board): (&Status, &Board),
    trouble: Option<(&str, &str)>,
    (fade, recap, store): (f32, &Recap<'_>, &crate::store::StoreView<'_>),
    stopped: Option<bool>,
) -> Pressed {
    let stage = stage(status, board, trouble);
    let mut offers = Vec::new();
    if stopped.is_some_and(|s| s || matches!(status, Status::Lost(_))) {
        offers.push((Asked::Reconnect, "Reconnect Now"));
    }
    if stopped.is_some() && board.you.is_some() {
        offers.push((Asked::LastStats, "Show My Last Stats"));
    }
    let room = ui.available_rect_before_wrap();
    let said = ui.interact(room, ui.id().with("waiting-said"), Sense::hover());
    said.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("{}. {}", stage.title, stage.detail),
        )
    });
    if room.height() < LEAST {
        plain(ui, stage.title, stage.detail);
        let top = ui.cursor().top() + space::SM;
        let count = offers.len() as f32;
        let all = (200.0 + space::MD).mul_add(count, -space::MD);
        return Pressed {
            asked: offer(ui, room.center().x - all / 2.0, top, &offers),
            ..Pressed::default()
        };
    }
    let has_recap = !recap.games.is_empty() || recap.said.is_some() || recap.loading;
    let has_store = store.visible();
    let tall = room.height();
    egui::ScrollArea::vertical()
        .id_salt("waiting")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let top = ui.cursor().top();
            let asked = hero(ui, &stage, board, (fade, recap), &offers);
            let mut game = None;
            let mut flipped = None;
            if has_recap || has_store {
                let margin = egui::Margin::symmetric(GUTTER as i8, space::XL as i8);
                egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
                    if has_recap {
                        let used = ui.cursor().top() - top + space::XL;
                        let under = crate::store::tall(ui.available_width());
                        let spare = Room::Spare(tall - used - under);
                        game = recap::draw(ui, recap, board, spare).game;
                    }
                    if has_store {
                        if has_recap {
                            ui.add_space(crate::store::APART);
                        }
                        flipped = crate::store::draw(ui, store);
                    }
                });
            }
            Pressed {
                asked,
                game,
                flipped,
            }
        })
        .inner
}

/// The least height with room for the last map behind the words.
const LEAST: f32 = 210.0;

/// What is being waited on over the last map you played, with you beside it.
fn hero(
    ui: &mut Ui,
    stage: &Stage<'_>,
    board: &Board,
    (fade, recap): (f32, &Recap<'_>),
    offers: &[(Asked, &str)],
) -> Option<Asked> {
    let width = ui.available_width();
    let game = recap.games.first();
    let who = game
        .and_then(crate::history::you)
        .map(crate::history::stand_in);
    let who = who.or_else(|| board.you.as_ref().map(|you| you.player.clone()));
    let card = who
        .as_ref()
        .and_then(|p| overseer_ui::art::card(ui.ctx(), p.agent.as_deref()?))
        .filter(|_| width >= CARD_FROM);
    let painter = ui.painter().clone();
    let beside = if card.is_some() {
        width * CARD_MOST
    } else {
        0.0
    };
    let words = GUTTER.mul_add(-2.0, width - beside).min(560.0);
    let title = titled(&painter, stage.title, words)?;
    let sentence = painter.layout(
        stage.detail.to_owned(),
        Face::Body.at(size::BODY + 1.0),
        colour::TEXT,
        words,
    );
    let steps = space::XL + title.size().y + space::SM + sentence.size().y + space::XL;
    let under = steps + STEP + space::XL;
    let ends = if offers.is_empty() {
        under
    } else {
        under + space::XXL + space::XL
    };
    let (rect, _response) =
        ui.allocate_exact_size(vec2(width, (ends + space::SM).max(LEAST)), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let map = game.and_then(|g| g.map.as_deref());
    hero_art(
        ui.ctx(),
        &painter,
        rect,
        (map, card.as_ref(), who.as_ref()),
        (board, recap, beside > 0.0),
    );
    painter.hline(rect.x_range(), rect.bottom() - 0.5, (1.0, colour::LINE));

    let since = since(ui, stage.title);
    // The words fade in again whenever they change, and the steps light up
    // in turn, so the backend and Riot coming up read as progress.
    let mut ink = painter;
    let lift = if fade > 0.0 {
        let t = motion::eased((since as f32 / fade).clamp(0.0, 1.0));
        ink.multiply_opacity(t);
        (motion::RISE * 0.6) * (1.0 - t)
    } else {
        0.0
    };
    let at = rect.min + vec2(GUTTER, space::XL + lift);
    let below = at.y + title.size().y + space::SM;
    ink.galley(at, title, colour::TEXT_STRONG);
    ink.galley(pos2(at.x, below), sentence, colour::TEXT);
    progress(
        ui,
        stage,
        pos2(at.x, rect.top() + steps + STEP / 2.0),
        (words, fade, since),
    );
    offer(ui, at.x, rect.top() + under, offers)
}

fn hero_art(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: Rect,
    (map, card, who): (
        Option<&str>,
        Option<&egui::TextureHandle>,
        Option<&overseer_core::Player>,
    ),
    (board, recap, room): (&Board, &Recap<'_>, bool),
) {
    let shade = [(0.0, 235), (0.45, 190), (0.75, 90), (1.0, 140)];
    let map_t = motion::enter(ctx, egui::Id::new(("waiting-map", map)), 0.0);
    crate::header::band(painter, rect, map, (170.0 * map_t).round() as u8, &shade);
    if let Some(card) = card {
        let agent = who.and_then(|p| p.agent.as_deref());
        let card_t = motion::enter(ctx, egui::Id::new(("waiting-card", agent)), 0.04);
        let mut card_paint = painter.with_clip_rect(rect);
        card_paint.multiply_opacity(card_t);
        let shifted = rect.translate(vec2(motion::RISE * (1.0 - card_t), 0.0));
        portrait(&card_paint, shifted, card, who);
        you(&card_paint, shifted, board, recap, room);
    } else {
        you(painter, rect, board, recap, room);
    }
}

/// The title at the largest size that fits `words`, or the smallest.
fn titled(
    painter: &egui::Painter,
    title: &str,
    words: f32,
) -> Option<std::sync::Arc<egui::Galley>> {
    [40.0, 30.0, 24.0]
        .map(|points| {
            let font = Face::Heavy.at(points);
            painter.layout_job(overseer_ui::text::caps(title, font, colour::TEXT_STRONG))
        })
        .into_iter()
        .reduce(|big, small| if big.size().x <= words { big } else { small })
}

/// The steps from `at` and how long this one has been waited on, in up to
/// `words` of width.
fn progress(ui: &Ui, stage: &Stage<'_>, at: egui::Pos2, (words, fade, since): (f32, f32, f64)) {
    let painter = ui.painter();
    let lit = ui.ctx().animate_value_with_time(
        egui::Id::new("empty-steps"),
        stage.step as f32,
        fade * 2.0,
    );
    let moving = fade > 0.0 && !stage.failed && since < LIVELY;
    let end = chain(
        painter,
        at,
        (lit, stage.step, stage.failed),
        moving.then_some(since),
    );
    let clock = since_text(since, fade == 0.0);
    let small = Face::Display.at(size::LABEL);
    if end + overseer_ui::text::caps_width(painter, &clock, small.clone()) < at.x + words {
        overseer_ui::text::caps_at(
            painter,
            pos2(end, at.y),
            Align2::LEFT_CENTER,
            &clock,
            small,
            colour::TEXT_DIM,
        );
    }
    // The clock only needs its next second, or its next minute after the
    // first, unless something is moving.
    let fading = fade > 0.0 && since < f64::from(fade);
    let step = tick(since, fade == 0.0);
    let next = if fading {
        Duration::ZERO
    } else if moving {
        Duration::from_secs_f64(TICK)
    } else {
        motion::turn_over(step - since.rem_euclid(step))
    };
    ui.ctx().request_repaint_after(next);
}

/// The width with room for your agent beside the words, and the most of it
/// the card takes.
const CARD_FROM: f32 = 700.0;
const CARD_MOST: f32 = 0.42;
/// The bound cards are this much wider than tall.
const CARD_WIDE: f32 = 2.4;

fn portrait(
    painter: &egui::Painter,
    hero: Rect,
    card: &egui::TextureHandle,
    who: Option<&overseer_core::Player>,
) {
    let wide = (hero.height() * CARD_WIDE).min(hero.width() * CARD_MOST);
    let rect = Rect::from_min_max(pos2(hero.right() - wide, hero.top()), hero.max);
    // The face is in the middle, so a card with less room loses both sides.
    let whole = Rect::from_center_size(
        rect.center(),
        vec2(hero.height() * CARD_WIDE, hero.height()),
    );
    let shape = [
        rect.left_top() + vec2(hero.height() * paint::LEAN, 0.0),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let tint = who.and_then(|p| overseer_ui::hex(p.agent_color.as_deref()));
    let ground = overseer_ui::shape::blend(tint.unwrap_or(colour::BG_INSET), colour::BG, 0.55);
    painter.add(egui::Shape::convex_polygon(
        shape.to_vec(),
        ground,
        egui::Stroke::NONE,
    ));
    paint::paint_face(painter, card, whole, &shape, Color32::WHITE);
    let foot = Rect::from_min_max(pos2(rect.left(), rect.center().y), rect.max);
    painter.with_clip_rect(foot).add(egui::Shape::gradient_rect(
        foot,
        egui::Direction::TopDown,
        [
            colour::BG.gamma_multiply(0.0),
            colour::BG.gamma_multiply(0.85),
        ],
    ));
}

/// Your name, rank and RR in the corner of your agent's card.
fn you(painter: &egui::Painter, hero: Rect, board: &Board, recap: &Recap<'_>, room: bool) {
    let Some(you) = board.you.as_ref().filter(|_| room) else {
        return;
    };
    let right = hero.right() - GUTTER;
    let line = hero.bottom() - space::XXL;
    let heavy = |x: f32, y: f32, text: &str, points: f32| {
        caps_text(
            painter,
            pos2(x, y),
            Align2::RIGHT_CENTER,
            text,
            Face::Heavy.at(points),
            colour::TEXT_STRONG,
        )
    };
    let standing = recap::standing(board, recap.games).filter(|(tier, _)| *tier >= 3);
    let name = board::shown_name(&you.player).0;
    if let Some((tier, rr)) = standing {
        let rr = caps_text(
            painter,
            pos2(right, line),
            Align2::RIGHT_CENTER,
            &format!("{rr} RR"),
            Face::Display.at(size::BODY + 1.0),
            colour::TEXT_STRONG,
        );
        let rank = heavy(rr.left() - space::MD, line, &rank_name(tier), 18.0);
        let mark = pos2(rank.left() - space::MD - 13.0, line);
        paint::emblem(painter, tier, mark, 26.0, 0.0);
    }
    let up = if standing.is_some() {
        space::XXL + space::SM
    } else {
        0.0
    };
    let _name = heavy(right, line - up, name, 28.0);
}

/// The offers from `left`, one after another.
fn offer(ui: &mut Ui, left: f32, top: f32, offers: &[(Asked, &str)]) -> Option<Asked> {
    let wide: f32 = 200.0;
    let mut asked = None;
    for (i, (what, label)) in offers.iter().enumerate() {
        let left = (wide + space::MD).mul_add(i as f32, left);
        let spot = Rect::from_min_size(pos2(left, top), vec2(wide, space::XXL));
        // A child, so the page under this doesn't start from the button.
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(spot));
        let pressed = controls::button_wide(&mut child, label, (Tone::Plain, true), wide).clicked();
        if pressed {
            asked = Some(*what);
        }
    }
    asked
}

fn since(ui: &Ui, title: &str) -> f64 {
    let now = ui.input(|i| i.time);
    let pass = ui.ctx().cumulative_pass_nr();
    let key = egui::Id::new(title);
    ui.ctx().data_mut(|d| {
        let kept =
            d.get_temp_mut_or_insert_with(egui::Id::new("empty-since"), || (key, now, pass, now));
        let away = pass > kept.2.saturating_add(1) && now - kept.3 > AWAY;
        if kept.0 != key || away {
            *kept = (key, now, pass, now);
        }
        (kept.2, kept.3) = (pass, now);
        now - kept.1
    })
}

pub(super) fn since_text(since: f64, still: bool) -> String {
    let seconds = since.max(0.0) as u64;
    match (still, seconds) {
        (true, ..60) => "under a minute".to_owned(),
        (true, _) => format!("{} min", seconds.div_euclid(60)),
        (false, _) => clock(seconds),
    }
}

pub(super) fn tick(since: f64, still: bool) -> f64 {
    if still || since >= 600.0 { 60.0 } else { 1.0 }
}

/// The clock for a wait `seconds` long: to the second for its first ten
/// minutes, so it never looks stuck, and in whole minutes after that.
pub(super) fn clock(seconds: u64) -> String {
    if seconds < 600 {
        format!("{}:{:02}", seconds.div_euclid(60), seconds.rem_euclid(60))
    } else {
        format!("{} min", seconds.div_euclid(60))
    }
}

pub(crate) fn kept(root: &Path) -> Option<Saved> {
    let file = root.join("backend").join("data").join("you.json");
    let raw = std::fs::read_to_string(file).ok()?;
    serde_json::from_str::<Saved>(&raw)
        .ok()
        .filter(|you| you.player.puuid.is_some())
}

/// Whether the Riot Client's lockfile is on disk, signalling a live client
/// session whose first board will land on the lobby layout.
pub(crate) fn riot_client_running() -> bool {
    std::env::var_os("LOCALAPPDATA").is_some_and(|local| {
        std::path::PathBuf::from(local)
            .join("Riot Games")
            .join("Riot Client")
            .join("Config")
            .join("lockfile")
            .is_file()
    })
}

pub(crate) fn kept_board(you: &Saved, tags: &crate::settings::TagSettings) -> Board {
    let mut player = you.player.clone();
    player.auto_tags = tags.applied(&player.auto_tags);
    (player.party, player.stack_guess, player.encounter) = (None, None, None);
    Board {
        state: Some("MENUS".to_owned()),
        state_label: Some("Last Stats".to_owned()),
        self_team: player.team.clone(),
        players: vec![player],
        ..Board::default()
    }
}

/// Seeds the opening lobby board from `you.json` so your row and the right-side
/// detail panel start in their final positions before the first live Riot poll
/// finishes.
pub(crate) fn startup_board(you: Saved, tags: &crate::settings::TagSettings) -> Board {
    let mut board = kept_board(&you, tags);
    board.state_label = Some("Signed In".to_owned());
    board.self_puuid.clone_from(&you.player.puuid);
    board.waiting = Some("game".to_owned());
    board.you = Some(you);
    board
}

const STEP: f32 = 16.0;

/// The steps in a row from `at`, each a mark and its name. Returns where the
/// row ends, with room for what comes after it.
fn chain(
    painter: &egui::Painter,
    at: egui::Pos2,
    (lit, step, failed): (f32, usize, bool),
    since: Option<f64>,
) -> f32 {
    let beat = since.map(|s| (s / BEAT).fract() as f32);
    let mut x = at.x;
    for (n, name) in STEPS.into_iter().enumerate() {
        let done = (lit - n as f32).clamp(0.0, 1.0);
        let waited_on = n == step;
        let look = match (waited_on, failed) {
            (true, true) => Pip::Failed,
            (true, false) => Pip::Waiting(beat),
            (false, _) => Pip::Done(done),
        };
        let mark = Rect::from_center_size(pos2(x + 7.0, at.y), vec2(14.0, 12.0));
        pip(painter, mark, look);
        let ink = if waited_on {
            colour::TEXT_STRONG
        } else {
            colour::TEXT_FAINT.lerp_to_gamma(colour::TEXT, done)
        };
        let named = caps_text(
            painter,
            pos2(mark.right() + space::MD, at.y),
            Align2::LEFT_CENTER,
            name,
            Face::Display.at(size::LABEL + 1.0),
            ink,
        );
        x = named.right() + space::XL + space::SM;
    }
    x
}

#[derive(Debug, Clone, Copy)]
enum Pip {
    Done(f32),
    Waiting(Option<f32>),
    Failed,
}

/// A step's mark. A done one is filled and the rest are outlines, so they
/// read apart with nothing moving. The one being waited on fills and empties
/// once a beat while it moves.
fn pip(painter: &egui::Painter, mark: Rect, look: Pip) {
    let (fill, edge) = match look {
        Pip::Done(done) => (
            colour::ALLY.gamma_multiply(done),
            colour::EDGE.lerp_to_gamma(colour::ALLY, done),
        ),
        Pip::Failed => (colour::ENEMY, colour::ENEMY),
        Pip::Waiting(beat) => {
            let full = beat.map_or(0.0, |t| {
                0.5_f32.mul_add(-(t * std::f32::consts::TAU).cos(), 0.5)
            });
            (colour::ALLY.gamma_multiply(full * 0.7), colour::ALLY)
        }
    };
    painter.add(paint::slant(mark, true, true, fill));
    paint::outline(
        painter,
        paint::slanted(mark.shrink(0.75), true, true),
        (1.5, edge),
    );
}

fn plain(ui: &mut Ui, title: &str, detail: &str) {
    ui.add_space(space::XXL);
    let wide = ui.available_width();
    let mut job = egui::text::LayoutJob::simple(
        detail.to_owned(),
        Face::Body.at(size::BODY),
        colour::TEXT_DIM,
        space::XL.mul_add(-2.0, wide),
    );
    job.halign = egui::Align::Center;
    let sentence = ui.painter().layout_job(job);
    let below = space::XXL + space::SM;
    let (rect, _response) = ui.allocate_exact_size(
        vec2(wide, below + sentence.size().y + space::SM),
        Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let _title = caps_text(
        painter,
        pos2(rect.center().x, rect.top() + space::LG),
        Align2::CENTER_CENTER,
        title,
        Face::Heavy.at(22.0),
        colour::TEXT_STRONG,
    );
    painter.galley(
        pos2(rect.center().x, rect.top() + below),
        sentence,
        colour::TEXT_DIM,
    );
}

#[cfg(test)]
mod tests {
    use super::kept;

    #[test]
    fn your_kept_row_is_read_from_the_backends_folder() {
        let root = std::env::temp_dir().join(format!("overseer-kept-{}", std::process::id()));
        let data = root.join("backend").join("data");
        let _stale = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&data).expect("a temp folder");
        assert!(kept(&root).is_none(), "nothing kept yet");
        std::fs::write(data.join("you.json"), "not json").expect("a write");
        assert!(kept(&root).is_none(), "a broken file reads as nothing");
        std::fs::write(
            data.join("you.json"),
            r#"{"player": {"puuid": "me", "kd": 1.2}, "at": 5.0}"#,
        )
        .expect("a write");
        let you = kept(&root).expect("the row reads");
        assert_eq!(you.player.puuid.as_deref(), Some("me"));
        assert_eq!(you.at, Some(5.0));
        let seeded = super::startup_board(you, &crate::settings::TagSettings::default());
        assert_eq!(seeded.state.as_deref(), Some("MENUS"));
        assert_eq!(seeded.state_label.as_deref(), Some("Signed In"));
        assert_eq!(seeded.waiting.as_deref(), Some("game"));
        assert_eq!(seeded.self_puuid.as_deref(), Some("me"));
        assert_eq!(seeded.players.len(), 1);
        assert!(seeded.you.is_some());
        let _gone = std::fs::remove_dir_all(&root);
    }
}
