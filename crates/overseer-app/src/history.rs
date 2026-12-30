use std::collections::HashSet;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Pos2, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use overseer_core::{AbilityCasts, Bridge, Game, Line, Player, Recent, Usual};
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{art, colour, motion, size, space};

use crate::board::{self, Side, paint};
use crate::career::{ASK_AGAIN, FRESH};
use crate::notes::Notes;
use crate::recap::{Recap, move_bar, rank_name};
use crate::{controls, header, view};

/// How many games History asks for, which is the most Riot gives at once.
pub(crate) const GAMES: u32 = 20;

/// How long to wait after a match ends before asking Riot for its scoreboard.
const AFTER_MATCH: Duration = Duration::from_secs(15);

const STRIP: f32 = 64.0;
const EDGE: f32 = 18.0;
const ROW: f32 = 34.0;
const CROP: f32 = 72.0;
const NAME: f32 = 150.0;
const RANK: f32 = 124.0;
const MET: f32 = 40.0;
const STANDING: f32 = MET + RANK + RANK;

#[derive(Debug)]
struct Column {
    head: &'static str,
    width: f32,
    value: fn(&Line) -> Option<f64>,
    unit: Unit,
    /// Whether the lowest figure is the best one.
    low: bool,
}

const COLUMNS: [Column; 10] = [
    Column {
        head: "K",
        width: 34.0,
        value: |l| whole(l.kills),
        unit: Unit::Whole,
        low: false,
    },
    Column {
        head: "D",
        width: 34.0,
        value: |l| whole(l.deaths),
        unit: Unit::Whole,
        low: true,
    },
    Column {
        head: "A",
        width: 34.0,
        value: |l| whole(l.assists),
        unit: Unit::Whole,
        low: false,
    },
    Column {
        head: "K/D",
        width: 52.0,
        value: kd,
        unit: Unit::Ratio,
        low: false,
    },
    Column {
        head: "ACS",
        width: 50.0,
        value: |l| whole(l.acs),
        unit: Unit::Whole,
        low: false,
    },
    Column {
        head: "ADR",
        width: 50.0,
        value: |l| whole(l.adr),
        unit: Unit::Whole,
        low: false,
    },
    Column {
        head: "HS%",
        width: 50.0,
        value: |l| whole(l.hs_pct),
        unit: Unit::Share,
        low: false,
    },
    Column {
        head: "KAST",
        width: 56.0,
        value: |l| whole(l.kast),
        unit: Unit::Share,
        low: false,
    },
    Column {
        head: "FB",
        width: 34.0,
        value: |l| whole(l.first_bloods),
        unit: Unit::Whole,
        low: false,
    },
    Column {
        head: "UTIL",
        width: 44.0,
        value: util_total,
        unit: Unit::Whole,
        low: false,
    },
];

fn util_total(line: &Line) -> Option<f64> {
    line.casts
        .map(|casts| f64::from(casts.into_iter().sum::<u32>()))
}

fn whole(n: Option<u32>) -> Option<f64> {
    n.map(f64::from)
}

#[derive(Debug, Default)]
enum Past {
    #[default]
    Idle,
    Asking {
        id: u64,
        kept: Option<Kept>,
        saved_only: bool,
    },
    Have(Kept),
    Refused {
        why: String,
        kept: Option<Kept>,
        at: Instant,
    },
}

/// A list of games, and when to ask for a newer one.
type Kept = (Box<Recent>, Instant);

impl Past {
    fn shown(&self) -> Option<&Recent> {
        match self {
            Self::Have((games, _)) => Some(games),
            Self::Asking { kept, .. } | Self::Refused { kept, .. } => {
                kept.as_ref().map(|(games, _)| &**games)
            }
            Self::Idle => None,
        }
    }

    fn into_kept(self) -> Option<Kept> {
        match self {
            Self::Have(games) => Some(games),
            Self::Asking { kept, .. } | Self::Refused { kept, .. } => kept,
            Self::Idle => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct History {
    past: Past,
    /// How many more times the board may ask by itself, since it can stay up
    /// all day and nothing new comes without a match.
    asks: u8,
    /// The account signed in when the games were asked for, once known.
    whose: Option<String>,
    open: HashSet<String>,
    pub(crate) notes: Notes,
}

impl Default for History {
    fn default() -> Self {
        Self {
            past: Past::Idle,
            asks: 1,
            whose: None,
            open: HashSet::new(),
            notes: Notes::default(),
        }
    }
}

impl History {
    pub(crate) fn new(notes: Notes) -> Self {
        Self {
            notes,
            ..Self::default()
        }
    }

    /// Asks for the games of whoever is signed in, `me` when that's known.
    pub(crate) fn ask(&mut self, bridge: &Bridge, live: bool, me: Option<&str>) {
        let _others = self.not_mine(me);
        if !live {
            return;
        }
        let kept = std::mem::take(&mut self.past).into_kept();
        let saved_only = kept.is_none();
        let params = if saved_only {
            serde_json::json!({ "count": GAMES, "saved": true, "puuid": me })
        } else {
            serde_json::json!({ "count": GAMES })
        };
        let id = bridge.ask("history", params);
        self.past = Past::Asking {
            id,
            kept,
            saved_only,
        };
    }

    /// Drops the games of an account other than `me`. True when yours should be asked for.
    pub(crate) fn not_mine(&mut self, me: Option<&str>) -> bool {
        let Some(me) = me.filter(|me| self.whose.as_deref() != Some(me)) else {
            return false;
        };
        let same = self.past.shown().and_then(|games| games.puuid.as_deref()) == Some(me);
        // Asked for before anybody was known, saved games are a guess at whose to show.
        let guessed = !same
            && match &self.past {
                Past::Asking { .. } => true,
                past => past.shown().is_some_and(|games| games.saved_at.is_some()),
            };
        let others = self.whose.replace(me.to_owned()).is_some() || guessed;
        if others {
            self.past = Past::Idle;
            self.open.clear();
            self.asks = self.asks.max(1);
        }
        others
    }

    pub(crate) const fn waiting_on(&self, id: u64) -> bool {
        matches!(self.past, Past::Asking { id: waiting, .. } if waiting == id)
    }

    /// Whether the first cached disk read of recent matches has not landed yet.
    pub(crate) const fn initial_loading(&self) -> bool {
        matches!(
            self.past,
            Past::Idle
                | Past::Asking {
                    kept: None,
                    saved_only: true,
                    ..
                }
        )
    }

    pub(crate) fn answered(&mut self, result: Result<serde_json::Value, String>) {
        let read = result.and_then(|value| {
            serde_json::from_value::<Recent>(value)
                .map_err(|_| "Your games came back in a shape this version can't read. Updating Overseer usually fixes this.".to_owned())
        });
        let (kept, saved_only) = match std::mem::take(&mut self.past) {
            Past::Asking {
                kept, saved_only, ..
            } => (kept, saved_only),
            other => (other.into_kept(), false),
        };
        self.past = match read {
            Ok(games) => {
                let quick = saved_only && games.saved_at.is_some();
                if !quick {
                    self.asks = self.asks.saturating_sub(1);
                }
                let newest = |of: &Recent| of.games.first().and_then(|g| g.match_id.clone());
                if !quick && kept.as_ref().map(|(old, _)| newest(old)) != Some(newest(&games)) {
                    self.asks = 0;
                }
                let wait = if quick {
                    self.asks = self.asks.max(1);
                    Duration::ZERO
                } else {
                    let mut wait = lasts(&games, kept.as_ref().map(|(old, _)| &**old));
                    if self.asks > 0 {
                        wait = wait.min(ASK_AGAIN);
                    }
                    wait
                };
                let due = Instant::now() + wait;
                if kept.is_none()
                    && self.open.is_empty()
                    && let Some(id) = games.games.first().and_then(|g| g.match_id.clone())
                {
                    self.open.insert(id);
                }
                Past::Have((Box::new(games), due))
            }
            Err(why) => {
                self.asks = self.asks.saturating_sub(1);
                Past::Refused {
                    why,
                    kept,
                    at: Instant::now(),
                }
            }
        };
    }

    /// How long until History is worth asking for again.
    pub(crate) fn asks_again(&self) -> Option<Duration> {
        let due = match &self.past {
            Past::Have((_, due)) => *due,
            Past::Refused { at, .. } => *at + ASK_AGAIN,
            Past::Idle | Past::Asking { .. } => return None,
        };
        Some(due.saturating_duration_since(Instant::now()))
    }

    /// The same for the board, which asks only for what may be new.
    pub(crate) fn asks_for_board(&self) -> Option<Duration> {
        match self.past {
            _ if self.asks == 0 => None,
            Past::Idle => Some(Duration::ZERO),
            _ => self.asks_again(),
        }
    }

    /// A lobby came up, `played` when it's from a match that just ended.
    // Riot lists a match up to a few minutes late, and never lists a custom
    // game that was left, so it's asked for a few times and then let go.
    pub(crate) fn lobby_up(&mut self, played: bool) {
        self.asks = if played { 3 } else { 1 };
        if let Past::Have((_, due)) = &mut self.past {
            *due = Instant::now() + if played { AFTER_MATCH } else { Duration::ZERO };
        }
    }

    pub(crate) fn recap(&self, live: bool, now_ms: i64) -> Recap<'_> {
        let games = self.past.shown().map_or(&[][..], |past| &past.games);
        Recap {
            games,
            said: games
                .is_empty()
                .then(|| self.status(live, now_ms))
                .flatten(),
            now_ms,
            loading: matches!(self.past, Past::Asking { kept: None, .. }),
        }
    }

    pub(crate) fn open_only(&mut self, id: String) {
        self.open.clear();
        self.open.insert(id);
    }

    #[cfg(test)]
    pub(crate) fn showing(recent: serde_json::Value) -> Self {
        let mut history = Self::default();
        history.answered(Ok(recent));
        history
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self, id: &str) -> bool {
        self.open.contains(id)
    }

    #[cfg(test)]
    pub(crate) fn loading() -> Self {
        Self {
            past: Past::Asking {
                id: 0,
                kept: None,
                saved_only: false,
            },
            ..Self::default()
        }
    }

    pub(crate) fn reconnected(&mut self) {
        if let Past::Asking { kept, .. } = &mut self.past {
            let restored = kept.take().map_or(Past::Idle, Past::Have);
            self.past = restored;
        }
    }

    /// True when a note changed.
    pub(crate) fn show(&mut self, ui: &mut Ui, now_ms: i64, live: bool) -> bool {
        let mut noted = false;
        ScrollArea::vertical()
            .id_salt("history")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(space::LG);
                let about = "Click a game for its scoreboard, or press Esc to go back.";
                let top = ui.cursor().min;
                view::title(ui, "History", about);
                let head = Rect::from_min_max(top, pos2(ui.max_rect().right(), ui.cursor().top()));
                form(ui, self.past.shown(), head, about);
                if let Some(words) = self.status(live, now_ms) {
                    view::note(ui, &words);
                }
                let all: Vec<&Game> = self
                    .past
                    .shown()
                    .iter()
                    .flat_map(|g| g.games.iter())
                    .collect();
                for (at, game) in all.iter().enumerate() {
                    let id = egui::Id::new(("history-strip", at));
                    motion::arrive(ui, id, motion::stagger(at, all.len()), |ui| {
                        noted |= strip(ui, game, (&mut self.open, &mut self.notes), now_ms);
                    });
                }
                ui.add_space(space::XXL);
            });
        noted
    }

    fn status(&self, live: bool, now_ms: i64) -> Option<String> {
        match &self.past {
            Past::Idle if !live => Some("Waiting for the backend to connect.".to_owned()),
            Past::Asking { kept: None, .. } => Some("Loading your games.".to_owned()),
            Past::Refused {
                why, kept: None, ..
            } => Some(why.clone()),
            Past::Refused {
                why, kept: Some(_), ..
            } => Some(format!(
                "Couldn't load newer games, so these are the ones from before. {why}"
            )),
            Past::Idle => None,
            Past::Asking {
                kept: Some((games, _)),
                ..
            } if games.saved_at.is_some() => None,
            Past::Have((games, _))
            | Past::Asking {
                kept: Some((games, _)),
                ..
            } => said_of(games, now_ms),
        }
    }
}

/// How long a list stands.
// A saved one or a short one may have more to it in a minute. One that's still
// short after that may be missing games Riot no longer has.
fn lasts(games: &Recent, before: Option<&Recent>) -> Duration {
    let fuller = before.is_none_or(|old| !old.partial || games.games.len() > old.games.len());
    if games.saved_at.is_some() || (games.partial && fuller) {
        ASK_AGAIN
    } else {
        FRESH
    }
}

fn said_of(games: &Recent, now_ms: i64) -> Option<String> {
    let listed = games.asked.is_some_and(|asked| asked > 0);
    if games.saved_at.is_some() {
        Some(format!(
            "VALORANT isn't open or Riot can't be reached, so these are your saved games. The newest ended {}.",
            kept_ago(now_ms, games.saved_at)
        ))
    } else if games.partial || (games.games.is_empty() && listed) {
        Some(format!(
            "Riot didn't send every game, so {} of {} came back. Overseer tries again between matches while History is open.",
            games.games.len(),
            games.asked.unwrap_or(GAMES)
        ))
    } else if games.games.is_empty() {
        Some("There are no games on this account yet.".to_owned())
    } else {
        None
    }
}

fn strip(
    ui: &mut Ui,
    game: &Game,
    (open, notes): (&mut HashSet<String>, &mut Notes),
    now_ms: i64,
) -> bool {
    ui.add_space(space::MD);
    let (outer, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), STRIP), Sense::click());
    let rect = outer.shrink2(vec2(space::XL, 0.0));
    let id = game.match_id.as_deref().unwrap_or_default();
    if response.clicked() && !open.remove(id) {
        open.insert(id.to_owned());
    }
    let is_open = open.contains(id);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, spoken(game)));
    let ctx = ui.ctx().clone();
    let hover = ctx.animate_bool_with_time(
        egui::Id::new(("history-hover", id)),
        ui.rect_contains_pointer(rect),
        motion::lasting(&ctx, motion::INSTANT),
    );
    let turned = ctx.animate_bool_with_time(
        egui::Id::new(("history-turn", id)),
        is_open,
        motion::lasting(&ctx, motion::QUICK),
    );
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        // Dark behind the words on both sides, with the art clear between.
        let words = (240.0 / rect.width()).min(0.56);
        let clear = f32::midpoint(words, 0.62);
        let shade = [
            (0.0, 225),
            (words, 165),
            (clear, 25),
            (0.64, 215),
            (1.0, 225),
        ];
        header::band(&painter, rect, game.map.as_deref(), 215, &shade);
        if hover > 0.0 {
            painter.rect_filled(rect, 0, colour::TEXT_STRONG.gamma_multiply(0.05 * hover));
        }
        let edge = Rect::from_min_size(rect.min, vec2(space::SM.mul_add(hover, EDGE), STRIP));
        painter.add(paint::slant(edge, false, true, outcome(game)));
        let rect = rect.shrink2(vec2(0.0, 2.0));
        let limit = left(&painter, rect, game, (now_ms, notes.has(id)));
        right(&painter, rect, game, (limit, turned));
    }
    folding(ui, egui::Id::new(("history-fold", id)), is_open, |ui| {
        motion::arrive(ui, egui::Id::new(("history-open", id)), 0.0, |ui| {
            against(ui, game);
            abilities(ui, game);
            let done = note(ui, game, notes);
            scoreboard(ui, game);
            done
        })
    })
    .unwrap_or(false)
}

/// Draws `add` while `open`, unfolding to its height as it opens and folding
/// back up as it closes, instead of jumping.
fn folding<R>(ui: &mut Ui, id: egui::Id, open: bool, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let ctx = ui.ctx().clone();
    let t = ctx.animate_bool_with_time_and_easing(
        id,
        open,
        motion::lasting(&ctx, motion::ENTER),
        egui::emath::easing::cubic_out,
    );
    if t <= 0.0 {
        return None;
    }
    let height = id.with("height");
    let full = ctx.data(|d| d.get_temp::<f32>(height)).unwrap_or(0.0);
    let top = ui.cursor().min;
    let width = ui.available_width();
    let shown = if t < 1.0 { full * t } else { f32::INFINITY };
    // A child the list doesn't grow for, so only the unfolded part of it
    // takes room and the games under it slide.
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(top, vec2(width, FOLD_MOST)))
            .layout(*ui.layout()),
    );
    let mut clip = child.clip_rect();
    clip.max.y = clip.max.y.min(top.y + shown);
    child.set_clip_rect(clip);
    let out = add(&mut child);
    let drawn = child.min_rect().height();
    ctx.data_mut(|d| d.insert_temp(height, drawn));
    let _room = ui.allocate_space(vec2(width, drawn.min(shown)));
    Some(out)
}

/// Taller than any game's scoreboard and note, so none is cut short.
const FOLD_MOST: f32 = 100_000.0;

/// The game's note. The box only shows while you write, and the rest of the
/// time it is the note as written, or an invite when there is none. A click
/// on either opens the box, and Done, Esc or a click away closes it.
fn note(ui: &mut Ui, game: &Game, notes: &mut Notes) -> bool {
    let Some(id) = game.match_id.as_deref() else {
        return false;
    };
    let open_id = egui::Id::new(("game-note-open", id));
    let text_id = egui::Id::new(("game-note", id));
    let mut writing = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let had_focus = ui.data(|d| d.get_temp::<bool>(text_id)).unwrap_or(false);
    // A folded game isn't drawn, so its box can lose the keyboard unseen.
    let left = writing && had_focus && !ui.memory(|m| m.has_focus(text_id));
    if left {
        writing = false;
        close(ui, open_id, text_id);
    }
    let mut kept = notes.get(id);
    ui.add_space(space::SM);
    let mut done = left;
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(space::XL as i8, 0))
        .show(ui, |ui| {
            if !writing {
                if written(ui, &kept.text).clicked() {
                    ui.data_mut(|d| d.insert_temp(open_id, true));
                }
                return;
            }
            let mut text = kept.text.clone();
            let response = controls::notes_named(
                ui,
                &mut text,
                "Who you queued with, what went wrong, what to try next time",
                text_id,
            );
            // Focus goes in once the box exists, on the frame it first shows.
            if !had_focus {
                response.request_focus();
                ui.data_mut(|d| d.insert_temp(text_id, true));
            }
            if response.changed() {
                kept.text = text;
                kept.name = [game.map.as_deref(), game.mode.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", ");
                notes.set(id, kept);
            }
            ui.add_space(space::SM);
            let finished = ui
                .allocate_ui_with_layout(
                    vec2(ui.available_width(), space::XXL),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| controls::button(ui, "Done", controls::Tone::Primary, true).clicked(),
                )
                .inner;
            if finished || response.lost_focus() {
                close(ui, open_id, text_id);
                done = true;
            }
        });
    done
}

fn close(ui: &Ui, open_id: egui::Id, text_id: egui::Id) {
    ui.data_mut(|d| {
        d.insert_temp(open_id, false);
        d.insert_temp(text_id, false);
    });
}

fn written(ui: &mut Ui, text: &str) -> egui::Response {
    let text = text.trim();
    let width = ui.available_width();
    if text.is_empty() {
        let (rect, response) = ui.allocate_exact_size(vec2(width, space::XL), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Add a note")
        });
        if ui.is_rect_visible(rect) {
            ui.painter().text(
                pos2(rect.left(), rect.center().y),
                Align2::LEFT_CENTER,
                "+ Add a Note",
                Face::Body.at(size::MICRO),
                if response.hovered() {
                    colour::TEXT_STRONG
                } else {
                    colour::TEXT_DIM
                },
            );
        }
        return response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let pad = vec2(space::LG, space::MD);
    let galley = overseer_ui::text::prose(
        ui.painter(),
        text,
        Face::Body.at(size::BODY),
        colour::TEXT,
        2.0f32.mul_add(-pad.x, width),
    );
    let label = size::MICRO + space::SM;
    let tall = 2.0f32.mul_add(pad.y, galley.size().y + label);
    let (rect, response) = ui.allocate_exact_size(vec2(width, tall), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let ground = if response.hovered() {
            colour::BG_HOVER
        } else {
            colour::BG_RAISED
        };
        painter.add(paint::slant(rect, false, true, ground));
        let _label = caps_text(
            painter,
            rect.min + pad,
            Align2::LEFT_TOP,
            "Your Note",
            Face::Display.at(size::MICRO),
            colour::TEXT_FAINT,
        );
        if response.hovered() {
            let _edit = caps_text(
                painter,
                pos2(rect.right() - pad.x - space::MD, rect.top() + pad.y),
                Align2::RIGHT_TOP,
                "Edit",
                Face::Display.at(size::MICRO),
                colour::TEXT_STRONG,
            );
        }
        painter.galley(rect.min + pad + vec2(0.0, label), galley, colour::TEXT);
    }
    response.on_hover_cursor(egui::CursorIcon::Text)
}

/// Which games the average comes from.
pub(crate) fn averaged(game: &Game, usual: &Usual) -> String {
    let games = usual.games.unwrap_or_default();
    let mode = game.mode.as_deref().unwrap_or("earlier").to_lowercase();
    let s = if games == 1 { "" } else { "s" };
    format!("Based on the {games} {mode} game{s} before it")
}

/// The width that fits the verdict beside the figures it's about.
const AGAINST_WIDE: f32 = 960.0;
const VERDICT: f32 = 320.0;

fn against(ui: &mut Ui, game: &Game) {
    let (Some(usual), Some(you)) = (game.usual.as_ref(), you(game)) else {
        return;
    };
    let measures = measures(you, Some(usual));
    let spoken = verdict(&measures).unwrap_or_else(|| "Against your average".to_owned());
    let over = averaged(game, usual);

    let wide = 2.0f32.mul_add(-space::XL, ui.available_width());
    let beside = wide >= AGAINST_WIDE;
    let room = if beside { VERDICT } else { wide } - space::LG;
    let headline = headline(ui.painter(), &spoken, 22.0, room);
    let said = headline.size().y + space::XL + space::SM;
    let tall = if beside {
        said.max(COMPARED) + space::XXL
    } else {
        said + space::MD + COMPARED + space::XL
    };
    let (outer, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    response.widget_info(|| {
        let figures: Vec<String> = measures.iter().map(Measure::spoken).collect();
        let said = format!("{spoken}. {over}. {}", figures.join(", "));
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, said)
    });
    let rect = outer.shrink2(vec2(space::XL, 0.0));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let left = rect.left() + space::LG;
    let top = rect.top() + space::LG;
    painter.text(
        pos2(left, top + said),
        Align2::LEFT_BOTTOM,
        &over,
        Face::Body.at(size::LABEL + 1.0),
        colour::TEXT_DIM,
    );
    painter.galley(pos2(left, top), headline, colour::TEXT_STRONG);
    let (from, y) = if beside {
        (
            rect.left() + VERDICT + space::LG,
            rect.center().y - COMPARED / 2.0,
        )
    } else {
        (left, top + said + space::MD)
    };
    let gap = if beside { space::XXL } else { space::LG };
    let column = (rect.right() - space::LG - from + gap) / measures.len().max(1) as f32;
    let match_id = game.match_id.as_deref().unwrap_or("");
    for (at, measure) in measures.iter().enumerate() {
        let area = Rect::from_min_size(
            pos2(column.mul_add(at as f32, from), y),
            vec2(column - gap, COMPARED),
        );
        let grow = motion::enter(
            ui.ctx(),
            egui::Id::new(("history-bar", match_id, at)),
            0.03f32.mul_add(at as f32, 0.04),
        );
        compared(painter, area, measure, grow);
    }
}

const ABILITY_ROW: f32 = 52.0;

fn abilities(ui: &mut Ui, game: &Game) {
    let Some(list) = game.abilities.as_deref().filter(|a| !a.is_empty()) else {
        return;
    };
    let total: u32 = list.iter().filter_map(|a| a.casts).sum();
    let has_peers = list.iter().any(|a| a.peers.is_some());
    let has_rate = list.iter().any(|a| a.per_round.is_some());
    let subtitle = ability_summary(total, game.rounds.filter(|_| has_rate), has_peers);

    let wide = 2.0f32.mul_add(-space::XL, ui.available_width());
    let beside = wide >= AGAINST_WIDE;
    let rows = list.len().div_ceil(2);
    let tall = if beside {
        ABILITY_ROW + space::XXL
    } else {
        let grid = (ABILITY_ROW + space::MD).mul_add(rows as f32, -space::MD);
        space::LG + 26.0 + grid + space::LG
    };
    let (outer, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    let rect = outer.shrink2(vec2(space::XL, 0.0));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    let (left, right) = (rect.left() + space::LG, rect.right() - space::LG);
    if game.usual.is_some() {
        painter.hline(left..=right, rect.top(), (1.0, colour::LINE));
    }
    abilities_head(&painter, rect, &subtitle, beside);
    let match_id = game.match_id.as_deref().unwrap_or("");
    for (at, ability) in list.iter().enumerate() {
        let area = ability_slot(rect, beside, at, list.len());
        let grow = motion::enter(
            ui.ctx(),
            egui::Id::new(("history-ability-bar", match_id, at)),
            0.035f32.mul_add(at as f32, 0.05),
        );
        ability_cell(
            ui,
            &painter,
            area,
            ability,
            (ui.id().with(("ability", match_id, at)), grow),
        );
    }
}

fn abilities_head(painter: &egui::Painter, rect: Rect, subtitle: &str, beside: bool) {
    let (left, right) = (rect.left() + space::LG, rect.right() - space::LG);
    let (head_y, sub_at, sub_align) = if beside {
        (
            rect.center().y - 10.0,
            pos2(left, rect.center().y + 10.0),
            Align2::LEFT_CENTER,
        )
    } else {
        let y = rect.top() + space::LG + 8.0;
        (y, pos2(right, y), Align2::RIGHT_CENTER)
    };
    let _head = caps_text(
        painter,
        pos2(left, head_y),
        Align2::LEFT_CENTER,
        "Abilities",
        Face::Heavy.at(16.0),
        colour::TEXT_STRONG,
    );
    painter.text(
        sub_at,
        sub_align,
        subtitle,
        Face::Body.at(size::LABEL + 1.0),
        colour::TEXT_DIM,
    );
}

fn ability_slot(rect: Rect, beside: bool, at: usize, count: usize) -> Rect {
    let right = rect.right() - space::LG;
    if beside {
        let from = rect.left() + VERDICT + space::LG;
        let gap = space::XXL;
        let column = (right - from + gap) / count.max(1) as f32;
        return Rect::from_min_size(
            pos2(
                column.mul_add(at as f32, from),
                rect.center().y - ABILITY_ROW / 2.0,
            ),
            vec2(column - gap, ABILITY_ROW),
        );
    }
    let left = rect.left() + space::LG;
    let gap = space::LG;
    let column = f32::midpoint(right - left, gap);
    let grid_top = rect.top() + space::LG + 26.0;
    let row = at.div_euclid(2) as f32;
    let col = at.rem_euclid(2) as f32;
    Rect::from_min_size(
        pos2(
            column.mul_add(col, left),
            (ABILITY_ROW + space::MD).mul_add(row, grid_top),
        ),
        vec2(column - gap, ABILITY_ROW),
    )
}

fn ability_summary(total: u32, rounds: Option<u32>, has_peers: bool) -> String {
    let casts = if total == 1 {
        "1 cast".to_owned()
    } else {
        format!("{total} casts")
    };
    let Some(rounds) = rounds.filter(|&r| r > 1) else {
        return casts;
    };
    let rate = f64::from(total) / f64::from(rounds);
    if has_peers {
        format!("{casts}  \u{b7}  {rate:.1}/rd vs peers")
    } else {
        format!("{casts}  \u{b7}  {rate:.1}/rd")
    }
}

fn ability_cell(
    ui: &Ui,
    painter: &egui::Painter,
    area: Rect,
    ability: &AbilityCasts,
    (id, grow): (egui::Id, f32),
) {
    ability_head(ui, painter, area, ability);
    let num_y = area.top() + 29.0;
    let count = ability
        .casts
        .map_or_else(|| "-".to_owned(), |n| n.to_string());
    let _count = caps_text(
        painter,
        pos2(area.left(), num_y),
        Align2::LEFT_CENTER,
        &count,
        Face::Heavy.at(size::DISPLAY),
        colour::TEXT_STRONG,
    );
    if let Some(rate) = ability.per_round {
        let tint = ability
            .peers
            .map_or(colour::TEXT_DIM, |avg| ability_tint(rate, avg));
        let _rate = caps_text(
            painter,
            pos2(area.right(), num_y + 1.0),
            Align2::RIGHT_CENTER,
            &format!("{rate:.2}/rd"),
            Face::Display.at(size::BODY),
            tint,
        );
    }
    if let (Some(rate), Some(avg)) = (ability.per_round, ability.peers) {
        ability_bar(painter, area, (rate, avg), grow);
    }
    let hit = ui.interact(area, id, Sense::hover());
    hit.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, ability_tip(ability))
    });
    if hit.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Help);
        board::tip::say_under(
            ui.ctx(),
            ui.id().with("ability-card"),
            area,
            &ability_tip(ability),
        );
    }
}

fn ability_head(ui: &Ui, painter: &egui::Painter, area: Rect, ability: &AbilityCasts) {
    let head_y = area.top() + 8.0;
    let icon = ability
        .icon
        .as_deref()
        .and_then(|path| art::file_near(ui.ctx(), path, 16.0));
    if let Some(tex) = icon {
        let icon_rect = Rect::from_min_size(pos2(area.left(), head_y - 7.5), vec2(15.0, 15.0));
        painter.image(
            tex.id(),
            icon_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            colour::TEXT,
        );
    } else {
        let badge = Rect::from_min_size(pos2(area.left(), head_y - 7.0), vec2(15.0, 14.0));
        painter.rect_filled(badge, 0, colour::BG_INSET);
        let _key = caps_text(
            painter,
            badge.center(),
            Align2::CENTER_CENTER,
            &ability.key,
            Face::Display.at(size::MICRO),
            colour::TEXT_DIM,
        );
    }
    let name_x = area.left() + 15.0 + space::SM;
    let label = ability
        .name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&ability.key);
    let label_font = paint::label();
    let shown = board::fit(
        painter,
        label,
        &label_font,
        (area.right() - name_x).max(0.0),
    );
    let _name = caps_text(
        painter,
        pos2(name_x, head_y),
        Align2::LEFT_CENTER,
        &shown,
        label_font,
        colour::TEXT_FAINT,
    );
}

fn ability_bar(painter: &egui::Painter, area: Rect, (rate, avg): (f64, f64), grow: f32) {
    let track = Rect::from_min_max(pos2(area.left(), area.bottom() - 6.0), area.max);
    painter.rect_filled(track, 0, colour::BG_INSET);
    let middle = track.center().x;
    let end = (track.width() / 2.0).mul_add(ability_reach(rate, avg) * grow, middle);
    let run = Rect::from_x_y_ranges(middle.min(end)..=middle.max(end), track.y_range());
    painter.rect_filled(run, 0, ability_tint(rate, avg));
    painter.rect_filled(
        Rect::from_center_size(track.center(), vec2(2.0, 10.0)),
        0,
        colour::TEXT_STRONG,
    );
}

/// How far a peer-comparison bar runs from its middle; half off peer average fills it.
fn ability_reach(rate: f64, peers: f64) -> f32 {
    ((rate - peers) / peers.max(0.05) * 2.0).clamp(-1.0, 1.0) as f32
}

fn ability_tint(rate: f64, peers: f64) -> Color32 {
    if ((rate - peers) / peers.max(0.05)).abs() < 0.12 {
        colour::TEXT_DIM
    } else {
        colour::INFO
    }
}

fn ability_tip(ability: &AbilityCasts) -> String {
    let head = ability
        .name
        .as_deref()
        .filter(|s| !s.is_empty())
        .map_or_else(
            || ability.key.clone(),
            |name| format!("{name} ({})", ability.key),
        );
    let mut parts = Vec::new();
    if let Some(casts) = ability.casts {
        let unit = if casts == 1 { "cast" } else { "casts" };
        parts.push(format!("{casts} {unit}"));
    }
    if let Some(rate) = ability.per_round {
        parts.push(format!("{rate:.2}/rd"));
    }
    if let Some(avg) = ability.peers {
        parts.push(format!("peers avg {avg:.2}/rd"));
    }
    if parts.is_empty() {
        head
    } else {
        format!("{head}\n{}", parts.join("  \u{b7}  "))
    }
}

fn casts_tip(casts: [u32; 4], names: Option<&[String; 4]>, rounds: Option<u32>) -> String {
    const KEYS: [&str; 4] = ["C", "Q", "E", "X"];
    let rows: Vec<String> = KEYS
        .into_iter()
        .zip(casts)
        .enumerate()
        .map(|(i, (key, count))| {
            let label = names
                .and_then(|n| n.get(i))
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .map_or_else(|| key.to_owned(), |name| format!("{key} {name}"));
            rounds.map_or_else(
                || format!("{label}: {count}"),
                |r| {
                    format!(
                        "{label}: {count} ({:.2}/rd)",
                        f64::from(count) / f64::from(r)
                    )
                },
            )
        })
        .collect();
    rows.join("\n")
}

/// One of your figures in a game, and what you usually get.
#[derive(Debug)]
pub(crate) struct Measure {
    pub(crate) head: &'static str,
    now: f64,
    usual: Option<f64>,
    unit: Unit,
}

pub(crate) fn measures(you: &Line, usual: Option<&Usual>) -> Vec<Measure> {
    [
        ("K/D", kd(you), usual.and_then(|u| u.kd), Unit::Ratio),
        (
            "ACS",
            whole(you.acs),
            usual.and_then(|u| u.acs),
            Unit::Whole,
        ),
        (
            "ADR",
            whole(you.adr),
            usual.and_then(|u| u.adr),
            Unit::Whole,
        ),
        (
            "HS",
            whole(you.hs_pct),
            usual.and_then(|u| u.hs_pct),
            Unit::Share,
        ),
        (
            "KAST",
            whole(you.kast),
            usual.and_then(|u| u.kast),
            Unit::Share,
        ),
    ]
    .into_iter()
    .filter_map(|(head, now, usual, unit)| {
        Some(Measure {
            head,
            now: now?,
            usual,
            unit,
        })
    })
    .collect()
}

impl Measure {
    pub(crate) fn value(&self) -> String {
        self.unit.write(self.now)
    }

    fn direction(gap: &str) -> std::cmp::Ordering {
        if gap.starts_with('+') {
            std::cmp::Ordering::Greater
        } else if gap.starts_with('-') {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    }

    /// Which side of your usual the shown difference sits on.
    fn way(&self) -> Option<std::cmp::Ordering> {
        Some(Self::direction(
            &self.unit.write_gap(self.now - self.usual?),
        ))
    }

    pub(crate) fn gap(&self) -> Option<(String, Color32)> {
        let gap = self.unit.write_gap(self.now - self.usual?);
        let tint = match Self::direction(&gap) {
            std::cmp::Ordering::Greater => colour::ALLY,
            std::cmp::Ordering::Equal => colour::TEXT_DIM,
            std::cmp::Ordering::Less => colour::BAD,
        };
        Some((gap, tint))
    }

    pub(crate) fn spoken(&self) -> String {
        let gap = self
            .gap()
            .map_or_else(String::new, |(gap, _)| format!(" {gap}"));
        format!("{} {}{gap}", self.head, self.value())
    }

    /// How far a bar runs from its middle, where a third off your usual fills it.
    fn reach(&self) -> f32 {
        let usual = self.usual.unwrap_or(self.now);
        ((self.now - usual) / usual.abs().max(0.01) * 3.0).clamp(-1.0, 1.0) as f32
    }
}

/// A verdict in one line, or with its count on a second one where it's tight.
pub(crate) fn headline(
    painter: &egui::Painter,
    said: &str,
    points: f32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let font = Face::Heavy.at(points);
    let set = |said: &str| {
        let mut job = overseer_ui::text::caps(said, font.clone(), colour::TEXT_STRONG);
        job.wrap.max_width = width;
        painter.layout_job(job)
    };
    if caps_width(painter, said, font.clone()) > width {
        set(&said.replacen(" stats ", " stats\n", 1))
    } else {
        set(said)
    }
}

/// How a game went against your usual, or `None` with too little to go by.
pub(crate) fn verdict(measures: &[Measure]) -> Option<String> {
    let ways: Vec<_> = measures.iter().filter_map(Measure::way).collect();
    let all = ways.len() as u32;
    if all < 3 {
        return None;
    }
    let count = |way| ways.iter().filter(|w| **w == way).count() as u32;
    let (better, worse) = (
        count(std::cmp::Ordering::Greater),
        count(std::cmp::Ordering::Less),
    );
    let of = |n: u32| {
        if n == all {
            format!("All {all}")
        } else {
            format!("{n} of {all}")
        }
    };
    Some(if better * 2 > all {
        format!("{} stats above your average", of(better))
    } else if worse * 2 > all {
        format!("{} stats below your average", of(worse))
    } else {
        "About your average".to_owned()
    })
}

/// A count in words up to ten.
pub(crate) fn word(n: u32) -> String {
    const WORDS: [&str; 11] = [
        "no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    WORDS
        .get(n as usize)
        .map_or_else(|| n.to_string(), |word| (*word).to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Ratio,
    Whole,
    Share,
}

impl Unit {
    fn write(self, n: f64) -> String {
        match self {
            Self::Ratio => format!("{n:.2}"),
            Self::Whole => format!("{n:.0}"),
            Self::Share => format!("{n:.0}%"),
        }
    }

    /// A difference with its sign, or none when it rounds away to nothing.
    fn write_gap(self, gap: f64) -> String {
        let size = self.write(gap.abs());
        if !size.contains(|c| ('1'..='9').contains(&c)) {
            size
        } else if gap < 0.0 {
            format!("-{size}")
        } else {
            format!("+{size}")
        }
    }
}

const COMPARED: f32 = 46.0;

fn compared(painter: &egui::Painter, area: Rect, measure: &Measure, grow: f32) {
    let inline = area.width() >= 140.0;
    let numbers = area.top() + 26.0;
    let label = if inline { numbers } else { area.top() + 6.0 };
    let _head = caps_text(
        painter,
        pos2(area.left(), label),
        Align2::LEFT_CENTER,
        measure.head,
        paint::label(),
        colour::TEXT_FAINT,
    );
    if let Some((gap, tint)) = measure.gap() {
        let _gap = caps_text(
            painter,
            pos2(area.right(), numbers + 1.0),
            Align2::RIGHT_CENTER,
            &gap,
            Face::Display.at(size::BODY + 1.0),
            tint,
        );
    }
    let (x, anchor) = if inline {
        (area.right() - 46.0, Align2::RIGHT_CENTER)
    } else {
        (area.left(), Align2::LEFT_CENTER)
    };
    let _now = caps_text(
        painter,
        pos2(x, numbers),
        anchor,
        &measure.value(),
        Face::Heavy.at(size::DISPLAY),
        colour::TEXT_STRONG,
    );
    let track = Rect::from_min_max(pos2(area.left(), area.bottom() - 6.0), area.max);
    painter.rect_filled(track, 0, colour::BG_INSET);
    let middle = track.center().x;
    let reach = (track.width() / 2.0).mul_add(measure.reach() * grow, middle);
    let run = Rect::from_x_y_ranges(middle.min(reach)..=middle.max(reach), track.y_range());
    let tint = measure.gap().map_or(colour::TEXT_DIM, |(_, tint)| tint);
    painter.rect_filled(run, 0, tint);
    painter.rect_filled(
        Rect::from_center_size(track.center(), vec2(2.0, 12.0)),
        0,
        colour::TEXT_STRONG,
    );
}

const FORM_BAR: f32 = 13.0;
const FORM_STEP: f32 = 19.0;

/// Your last games as bars, oldest first, with what they came to. The bars go
/// first when they'd reach the title, and then the words.
fn form(ui: &Ui, recent: Option<&Recent>, head: Rect, about: &str) {
    let games: Vec<&Game> = recent
        .iter()
        .flat_map(|r| &r.games)
        .filter(|g| g.result.is_some())
        .collect();
    if games.is_empty() {
        return;
    }
    let painter = ui.painter();
    let won = games
        .iter()
        .filter(|g| g.result.as_deref() == Some("Victory"))
        .count();
    let won = format!("{won} of your last {} won", games.len());
    let moves: Vec<i64> = games.iter().filter_map(|g| rated(g)).collect();
    let net = (!moves.is_empty()).then(|| moves.iter().sum::<i64>());
    let about = painter.layout_no_wrap(
        about.to_owned(),
        Face::Body.at(size::BODY),
        colour::TEXT_DIM,
    );
    let limit = head.left() + space::XL + about.size().x + space::XXL;
    let right = head.right() - space::XL;
    let wide = caps_width(painter, &won, paint::label());
    if right - wide < limit {
        return;
    }
    let _won = caps_text(
        painter,
        pos2(right, head.bottom() - space::MD),
        Align2::RIGHT_CENTER,
        &won,
        paint::label(),
        colour::TEXT_DIM,
    );
    if let Some(net) = net {
        let _net = caps_text(
            painter,
            pos2(right, head.top() + space::LG),
            Align2::RIGHT_CENTER,
            &format!("{} RR", crate::panel::signed(net)),
            Face::Heavy.at(22.0),
            if net < 0 { colour::BAD } else { colour::ALLY },
        );
    }
    let said = ui.interact(head.with_min_x(limit), ui.id().with("form"), Sense::hover());
    said.widget_info(|| {
        let net = net.map_or_else(String::new, |n| format!(", {} RR", crate::panel::signed(n)));
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{won}{net}"))
    });
    let end = right - wide - space::XXL;
    let fit = ((end - limit) / FORM_STEP).max(0.0) as usize;
    if fit < games.len().min(5) {
        return;
    }
    for (at, game) in games.iter().take(fit).enumerate() {
        let lost = game.result.as_deref() == Some("Defeat");
        let (tall, tint) = rated(game)
            .map_or((if lost { -5.0 } else { 5.0 }, colour::TEXT_FAINT), |rr| {
                (rr.clamp(-30, 30) as f32 * 0.65, outcome(game))
            });
        let left = FORM_STEP.mul_add(-(at as f32), end - FORM_BAR);
        let tint = if at == 0 {
            tint
        } else {
            tint.gamma_multiply(0.72)
        };
        let _bar = move_bar(painter, (left, FORM_BAR), head.center().y, (tall, tint));
    }
}

fn left(painter: &egui::Painter, rect: Rect, game: &Game, (now_ms, noted): (i64, bool)) -> f32 {
    let map = caps_text(
        painter,
        pos2(rect.left() + EDGE + space::LG, rect.top() + 23.0),
        Align2::LEFT_CENTER,
        game.map.as_deref().unwrap_or("Unknown Map"),
        Face::Heavy.at(22.0),
        colour::TEXT_STRONG,
    );
    let mut about: Vec<String> = game.mode.iter().cloned().collect();
    if let Some(at) = game.started_at {
        about.push(ago(now_ms, at));
    }
    if let Some(ms) = game.length_ms.filter(|ms| *ms > 0) {
        about.push(format!("{} min", (ms as f64 / 60_000.0).round()));
    }
    if noted {
        about.push("Noted".to_owned());
    }
    let meta = caps_text(
        painter,
        pos2(rect.left() + EDGE + space::LG, rect.top() + 44.0),
        Align2::LEFT_CENTER,
        &about.join("  \u{b7}  "),
        Face::Display.at(size::MICRO),
        colour::TEXT,
    );
    map.right().max(meta.right())
}

const RR_WIDE: f32 = 52.0;
const RANK_WIDE: f32 = 136.0;
const ACS_WIDE: f32 = 52.0;
const KDA_WIDE: f32 = 108.0;
const SCORE_WIDE: f32 = 88.0;

/// How many figures fit in `room`: the score, your agent, the RR, K/D/A, ACS and the rank.
fn shown(room: f32) -> usize {
    let mut left = room + space::XL;
    [SCORE_WIDE, CROP, RR_WIDE, KDA_WIDE, ACS_WIDE, RANK_WIDE]
        .iter()
        .take_while(|wide| {
            left -= *wide + space::XL;
            left > 0.0
        })
        .count()
}

fn right(painter: &egui::Painter, rect: Rect, game: &Game, (limit, turned): (f32, f32)) {
    let end = rect.right() - space::LG;
    chevron_turned(
        painter,
        pos2(end - 5.0, rect.center().y),
        turned,
        colour::TEXT_DIM,
    );
    let rr = end - 10.0 - space::XXL;
    let shown = shown(rr - limit - space::LG);
    let ranked = game.tier_after.is_some_and(|t| t >= 3) && shown > 5;
    // Each place starts where the one to its right ends, when that's drawn.
    let after = |x: f32, wide: f32, drawn: bool| if drawn { x - wide - space::XL } else { x };
    let rank_at = after(rr, RR_WIDE, shown > 2);
    let acs = after(rank_at, RANK_WIDE, ranked);
    let line_at = after(acs, ACS_WIDE, shown > 4);
    let agent = after(line_at, KDA_WIDE, shown > 3);
    let score_at = after(agent, CROP, shown > 1);
    if shown > 0 {
        score(painter, (score_at, rect), game);
    }
    if ranked {
        rank_after(painter, (rank_at, rect), game);
    }
    if let Some(change) = rated(game)
        && shown > 2
    {
        let tint = match change.signum() {
            1 => colour::ALLY,
            -1 => colour::ENEMY,
            _ => colour::TEXT_DIM,
        };
        let value = crate::panel::signed(change);
        figure(painter, (rr, rect), (&value, "RR"), tint);
    }
    let Some(you) = you(game) else {
        return;
    };
    if shown > 4 {
        let value = you.acs.map_or_else(|| "-".to_owned(), |n| n.to_string());
        figure(painter, (acs, rect), (&value, "ACS"), colour::TEXT_STRONG);
    }
    if shown > 3 {
        figure(
            painter,
            (line_at, rect),
            (&kda(you), "K / D / A"),
            colour::TEXT_STRONG,
        );
    }
    if shown > 1 {
        let face =
            Rect::from_min_size(pos2(agent - CROP, rect.center().y - 18.0), vec2(CROP, 36.0));
        paint::crop(painter, &stand_in(you), face);
    }
}

/// The rank a game left you at, with its emblem, its name and the RR in it,
/// and a chip when the game moved you up or down a rank. A rank up comes in
/// lit, and its emblem keeps its glow.
fn rank_after(painter: &egui::Painter, (x, rect): (f32, Rect), game: &Game) {
    let Some(tier) = game.tier_after else {
        return;
    };
    let left = x - RANK_WIDE;
    let moved = game.tier_before.filter(|b| *b >= 3).map(|b| tier.cmp(&b));
    let up = moved == Some(std::cmp::Ordering::Greater);
    let id = egui::Id::new(("history-rank", game.match_id.as_deref().unwrap_or_default()));
    let lit = if up {
        1.0 - motion::enter(painter.ctx(), id, 0.25)
    } else {
        0.0
    };
    let emblem = 34.0;
    paint::emblem(
        painter,
        tier,
        pos2(left + emblem / 2.0, rect.center().y),
        emblem,
        if up { 1.0 } else { 0.0 },
    );
    let text_x = left + emblem + space::MD;
    let _name = caps_text(
        painter,
        pos2(text_x, rect.top() + 24.0),
        Align2::LEFT_CENTER,
        game.rank_after.as_deref().unwrap_or_default(),
        Face::Heavy.at(size::TITLE + 2.0),
        colour::TEXT_STRONG,
    );
    let rr = game
        .rr_after
        .map_or_else(String::new, |rr| format!("{rr} RR"));
    let said = caps_text(
        painter,
        pos2(text_x, rect.top() + 44.0),
        Align2::LEFT_CENTER,
        &rr,
        Face::Display.at(size::MICRO),
        colour::TEXT_DIM,
    );
    let (word, tint) = match moved {
        Some(std::cmp::Ordering::Greater) => ("Rank Up", colour::ALLY),
        Some(std::cmp::Ordering::Less) => ("Derank", colour::ENEMY),
        _ => return,
    };
    let at = if rr.is_empty() {
        text_x
    } else {
        said.right() + space::MD
    };
    let fill = overseer_ui::shape::blend(tint, colour::TEXT_STRONG, lit);
    let at = pos2(at, rect.top() + 44.0);
    let _chip = chip(painter, at, Align2::LEFT_CENTER, word, fill);
}

/// A result or a change of rank in black on its colour.
pub(crate) fn chip(
    painter: &egui::Painter,
    at: Pos2,
    anchor: Align2,
    word: &str,
    fill: Color32,
) -> Rect {
    let font = Face::Cut.at(size::MICRO);
    let wide = space::MD.mul_add(2.0, caps_width(painter, word, font.clone()));
    let chip = anchor.anchor_size(at, vec2(wide, 15.0));
    painter.add(paint::slant(chip, true, true, fill));
    let _word = caps_text(
        painter,
        chip.center(),
        Align2::CENTER_CENTER,
        word,
        font,
        colour::BG,
    );
    chip
}

fn figure(
    painter: &egui::Painter,
    (x, rect): (f32, Rect),
    (value, label): (&str, &str),
    tint: Color32,
) {
    let _value = caps_text(
        painter,
        pos2(x, rect.top() + 24.0),
        Align2::RIGHT_CENTER,
        value,
        Face::Heavy.at(size::DISPLAY),
        tint,
    );
    let _label = caps_text(
        painter,
        pos2(x, rect.top() + 44.0),
        Align2::RIGHT_CENTER,
        label,
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
}

fn score(painter: &egui::Painter, (x, rect): (f32, Rect), game: &Game) {
    let Some([ours, theirs]) = game.score else {
        return;
    };
    let big = Face::Heavy.at(24.0);
    let result = game.result.as_deref().unwrap_or("");
    let tint = outcome(game);
    let after = caps_text(
        painter,
        pos2(x, rect.top() + 24.0),
        Align2::RIGHT_CENTER,
        &theirs.to_string(),
        big.clone(),
        colour::TEXT_DIM,
    );
    let ours = caps_text(
        painter,
        pos2(after.left() - space::MD, rect.top() + 24.0),
        Align2::RIGHT_CENTER,
        &ours.to_string(),
        big,
        tint,
    );
    if result.is_empty() {
        return;
    }
    let at = pos2(f32::midpoint(ours.left(), x), rect.top() + 44.0);
    let _chip = chip(painter, at, Align2::CENTER_CENTER, result, tint);
}

pub(crate) fn chevron(painter: &egui::Painter, c: Pos2, open: bool, tint: Color32) {
    chevron_turned(painter, c, if open { 1.0 } else { 0.0 }, tint);
}

fn chevron_turned(painter: &egui::Painter, c: Pos2, turned: f32, tint: Color32) {
    let (sin, cos) = (turned * std::f32::consts::FRAC_PI_2).sin_cos();
    let points = [vec2(-2.5, -5.0), vec2(2.5, 0.0), vec2(-2.5, 5.0)]
        .map(|p| c + vec2(p.x.mul_add(cos, -p.y * sin), p.x.mul_add(sin, p.y * cos)))
        .to_vec();
    painter.add(egui::Shape::line(points, Stroke::new(1.4, tint)));
}

fn scoreboard(ui: &mut Ui, game: &Game) {
    let width = 2.0f32.mul_add(-space::XL, ui.available_width());
    let fitted = fitting(width);
    ui.add_space(space::SM);
    if let Some((ours, theirs)) = sides(game) {
        let playing = game.your_team.as_deref().is_some_and(board::is_side);
        let (first, second) = if playing {
            ("Your Team", "Enemy Team")
        } else {
            ("Blue Team", "Red Team")
        };
        block(
            ui,
            (first, colour::ALLY, Side::Ally),
            &ours,
            (fitted, game.rounds),
        );
        block(
            ui,
            (second, colour::ENEMY, Side::Enemy),
            &theirs,
            (fitted, game.rounds),
        );
    } else {
        let everybody: Vec<&Line> = game.players.iter().collect();
        block(
            ui,
            ("The Lobby", colour::ENEMY, Side::Enemy),
            &everybody,
            (fitted, game.rounds),
        );
    }
}

/// Your team and the other one, which is Red when you watched. An observer is on neither.
fn sides(game: &Game) -> Option<(Vec<&Line>, Vec<&Line>)> {
    let mine = game.your_team.as_deref()?;
    let ours = if board::is_side(mine) { mine } else { "Blue" };
    let (ours, theirs): (Vec<&Line>, Vec<&Line>) = game
        .players
        .iter()
        .filter(|p| p.team.as_deref().is_some_and(board::is_side))
        .partition(|p| p.team.as_deref() == Some(ours));
    (!ours.is_empty() && !theirs.is_empty()).then_some((ours, theirs))
}

/// The columns that fit, the room for times met, rank and peak before them,
/// and how far a wide window spreads them.
#[derive(Debug, Clone, Copy)]
struct Fitted {
    columns: &'static [Column],
    standing: f32,
    spread: f32,
}

impl Fitted {
    fn rank(self) -> f32 {
        RANK * self.spread
    }

    fn stands(self) -> f32 {
        self.standing * self.spread
    }

    fn of(self, column: &Column) -> f32 {
        column.width * self.spread
    }
}

/// Past this a column is too far from the next one to read across.
const SPREAD: f32 = 1.6;

/// Times met, rank and peak go when they would cost K, D, A, K/D or ACS.
fn fitting(width: f32) -> Fitted {
    let room = width - CROP - space::LG;
    let most = |standing: f32| {
        let mut left = room - NAME - standing;
        COLUMNS
            .iter()
            .take_while(|c| {
                left -= c.width;
                left >= 0.0
            })
            .count()
    };
    let (keep, standing) = match most(STANDING) {
        keep if keep >= FIRST => (keep, STANDING),
        _ => (most(0.0), 0.0),
    };
    let columns = COLUMNS.get(..keep).unwrap_or(&[]);
    let taken = NAME + standing + columns.iter().map(|c| c.width).sum::<f32>();
    Fitted {
        columns,
        standing,
        spread: (room / taken).clamp(1.0, SPREAD),
    }
}

/// How many columns come before anybody's standing: K, D, A, K/D and ACS.
const FIRST: usize = 5;

fn block(
    ui: &mut Ui,
    (title, tint, side): (&str, Color32, Side),
    players: &[&Line],
    (fitted, rounds): (Fitted, Option<u32>),
) {
    ui.add_space(space::SM);
    let (outer, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), board::PLATE), Sense::hover());
    let rect = outer.shrink2(vec2(space::XL, 0.0));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        board::plate(painter, rect, tint);
        let titled = caps_text(
            painter,
            pos2(rect.left() + space::LG, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            Face::Cut.at(17.0),
            colour::BG,
        );
        let ends = (titled.right() + space::LG, rect.right() - space::XL);
        board::plate_figures(painter, averages(players), ends, rect.center().y);
    }
    heads(ui, fitted);
    let best = |column: &Column| best(column, players);
    let best: Vec<Option<f64>> = fitted.columns.iter().map(best).collect();
    for (n, player) in players.iter().enumerate() {
        let id = ui.id().with(("history-line", n, title));
        motion::arrive(ui, id, motion::stagger(n, players.len()), |ui| {
            line(ui, player, (side, &best), (fitted, rounds));
        });
    }
    ui.add_space(space::MD);
}

fn heads(ui: &mut Ui, fitted: Fitted) {
    let (outer, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::ROW), Sense::hover());
    let rect = outer.shrink2(vec2(space::XL, 0.0));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let head = |head: &str, x: f32, align: Align2| {
        let at = pos2(x, rect.center().y + space::SM);
        let _head = caps_text(
            ui.painter(),
            at,
            align,
            head,
            paint::label(),
            colour::TEXT_FAINT,
        );
    };
    let mut x = rect.right() - space::LG;
    for column in fitted.columns.iter().rev() {
        head(column.head, x, Align2::RIGHT_CENTER);
        x -= fitted.of(column);
    }
    if fitted.standing > 0.0 {
        head("Met", met_right(x, fitted), Align2::RIGHT_CENTER);
        head("Rank", fitted.rank().mul_add(-2.0, x), Align2::LEFT_CENTER);
        head("Peak", x - fitted.rank(), Align2::LEFT_CENTER);
    }
}

/// A side's ACS, K/D and average rank, the way its plate draws them.
fn averages(players: &[&Line]) -> [(&'static str, Option<String>); 3] {
    let mean =
        |of: &[u32]| (!of.is_empty()).then(|| f64::from(of.iter().sum::<u32>()) / of.len() as f64);
    let every =
        |of: fn(&Line) -> Option<u32>| players.iter().filter_map(|p| of(p)).collect::<Vec<_>>();
    let ranked = every(|p| p.tier.filter(|t| *t >= 3));
    let (kills, deaths) = (every(|p| p.kills), every(|p| p.deaths));
    let deaths = f64::from(deaths.iter().sum::<u32>()).max(1.0);
    [
        ("ACS", mean(&every(|p| p.acs)).map(|n| format!("{n:.0}"))),
        (
            "K/D",
            (!kills.is_empty())
                .then(|| format!("{:.2}", f64::from(kills.iter().sum::<u32>()) / deaths)),
        ),
        ("Avg", mean(&ranked).map(|n| rank_name(n.round() as u32))),
    ]
}

/// The best figure a side had in a column, or `None` when nobody stood out.
fn best(column: &Column, players: &[&Line]) -> Option<f64> {
    let figures = || players.iter().filter_map(|p| (column.value)(p));
    let (low, high) = (figures().reduce(f64::min)?, figures().reduce(f64::max)?);
    (low < high).then_some(if column.low { low } else { high })
}

fn line(
    ui: &mut Ui,
    player: &Line,
    (side, best): (Side, &[Option<f64>]),
    (fitted, rounds): (Fitted, Option<u32>),
) {
    let (outer, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    response.widget_info(|| {
        let said = [
            player.name.clone(),
            player.agent.clone(),
            player.rank.clone(),
            Some(kda(player)),
            player.acs.map(|acs| format!("ACS {acs}")),
        ];
        let said: Vec<String> = said.into_iter().flatten().collect();
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, said.join(", "))
    });
    let rect = outer.shrink2(vec2(space::XL, 0.0));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    let ground = if player.is_subject {
        colour::BG_SELECTED
    } else {
        colour::BG_RAISED
    };
    painter.rect_filled(rect, 0, ground);
    let face = stand_in(player);
    paint::crop(
        &painter,
        &face,
        Rect::from_min_size(rect.min, vec2(CROP, ROW)),
    );
    let middle = rect.center().y;
    let mut x = rect.right() - space::LG;
    let numbers = Face::Number.at(size::BODY + 1.0);
    for (column, best) in fitted.columns.iter().zip(best).rev() {
        let value = (column.value)(player);
        let text = value.map_or_else(|| "-".to_owned(), |n| column.unit.write(n));
        // The same numbers at both ends of the comparison, so equal is exact.
        let drawn = if value.is_some() && value == *best {
            caps_text(
                &painter,
                pos2(x, middle),
                Align2::RIGHT_CENTER,
                &text,
                Face::Heavy.at(18.0),
                paint::win(side),
            )
        } else {
            let tint = if player.is_subject {
                colour::TEXT_STRONG
            } else {
                colour::TEXT
            };
            paint::numeral(&painter, &text, pos2(x, middle), &numbers, tint)
        };
        if column.head == "UTIL" {
            let cell = Rect::from_min_max(
                pos2(x - fitted.of(column), rect.top()),
                pos2(x, rect.bottom()),
            );
            util_hover(ui, player, (cell, drawn), rounds);
        }
        x -= fitted.of(column);
    }
    if fitted.standing > 0.0 {
        standing(&painter, player, pos2(x, middle), fitted);
    }
    name(
        &painter,
        &face,
        (
            rect.left() + CROP + space::LG,
            x - fitted.stands() - space::LG,
        ),
        middle,
        player.is_subject,
    );
}

fn util_hover(ui: &Ui, player: &Line, (cell, drawn): (Rect, Rect), rounds: Option<u32>) {
    let Some(casts) = player.casts else {
        return;
    };
    let hit = ui.interact(cell, ui.id().with("util-cell"), Sense::hover());
    if hit.hovered() {
        board::tip::mark_hovered(ui.ctx(), ui.layer_id(), drawn);
        let per_round = rounds.filter(|&r| r > 1 && player.acs.is_some());
        let said = casts_tip(casts, player.ability_names.as_ref(), per_round);
        board::tip::say_under(ui.ctx(), ui.id().with("util-card"), cell, &said);
    }
}

/// Their rank, their peak and times met, up to where the figures begin.
fn standing(painter: &egui::Painter, player: &Line, at: Pos2, fitted: Fitted) {
    rank(
        painter,
        (player.tier, player.rank.as_deref()),
        pos2(fitted.rank().mul_add(-2.0, at.x), at.y),
        player.is_subject,
    );
    rank(
        painter,
        (player.peak, player.peak_rank.as_deref()),
        pos2(at.x - fitted.rank(), at.y),
        player.is_subject,
    );
    if let Some(met) = player.met.filter(|&n| n > 0) {
        let _met = paint::numeral(
            painter,
            &format!("{met}x"),
            pos2(met_right(at.x, fitted), at.y),
            &Face::Number.at(size::BODY),
            colour::INFO,
        );
    }
}

/// Where times met ends, right aligned like the figures, given where the
/// figures begin.
fn met_right(figures: f32, fitted: Fitted) -> f32 {
    fitted.rank().mul_add(-2.0, figures) - space::LG
}

/// A rank with its emblem, their rank in that game or their peak, or a dash
/// when there is none to show.
fn rank(painter: &egui::Painter, (tier, name): (Option<u32>, Option<&str>), at: Pos2, you: bool) {
    let tier = tier.unwrap_or(0);
    let Some(name) = name.filter(|_| tier >= 3) else {
        let _none = caps_text(
            painter,
            at,
            Align2::LEFT_CENTER,
            "-",
            paint::label(),
            colour::TEXT_FAINT,
        );
        return;
    };
    let emblem = 20.0;
    paint::emblem(painter, tier, pos2(at.x + emblem / 2.0, at.y), emblem, 0.0);
    let _name = caps_text(
        painter,
        pos2(at.x + emblem + space::SM, at.y),
        Align2::LEFT_CENTER,
        name,
        Face::Display.at(size::LABEL + 1.0),
        if you {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        },
    );
}

fn name(painter: &egui::Painter, face: &Player, (left, right): (f32, f32), middle: f32, you: bool) {
    let (name, tag, _standing_in) = board::shown_name(face);
    let font = Face::Display.at(size::BODY + 1.0);
    let shown = board::fit(painter, name, &font, right - left);
    let drawn = caps_text(
        painter,
        pos2(left, middle),
        Align2::LEFT_CENTER,
        &shown,
        font,
        if you {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        },
    );
    let tag_font = Face::Number.at(size::MICRO);
    let tag = format!("#{tag}");
    if tag.len() > 1
        && drawn.right() + space::SM + caps_width(painter, &tag, tag_font.clone()) < right
    {
        let _tag = caps_text(
            painter,
            pos2(drawn.right() + space::SM, middle + 1.0),
            Align2::LEFT_CENTER,
            &tag,
            tag_font,
            colour::TEXT_FAINT,
        );
    }
}

pub(crate) fn stand_in(line: &Line) -> Player {
    Player {
        name: line.name.clone(),
        agent: line.agent.clone(),
        ..Player::default()
    }
}

fn kd(line: &Line) -> Option<f64> {
    let kills = f64::from(line.kills?);
    Some(
        line.deaths
            .filter(|d| *d > 0)
            .map_or(kills, |d| kills / f64::from(d)),
    )
}

pub(crate) fn kda(line: &Line) -> String {
    let each = |n: Option<u32>| n.map_or_else(|| "-".to_owned(), |n| n.to_string());
    format!(
        "{} / {} / {}",
        each(line.kills),
        each(line.deaths),
        each(line.assists)
    )
}

/// Your line on its scoreboard.
pub(crate) fn you(game: &Game) -> Option<&Line> {
    game.players.iter().find(|p| p.is_subject)
}

/// What it did to your rating, but for a placement, which has none to move.
pub(crate) fn rated(game: &Game) -> Option<i64> {
    game.rr_delta
        .filter(|_| game.tier_after.is_none_or(|tier| tier >= 3))
}

/// A game in a sentence, for a screen reader.
pub(crate) fn spoken(game: &Game) -> String {
    let mut said = vec![game.map.clone().unwrap_or_else(|| "Unknown Map".to_owned())];
    said.extend(game.mode.clone());
    said.extend(game.result.clone());
    said.extend(
        game.score
            .map(|[ours, theirs]| format!("{ours} to {theirs}")),
    );
    said.extend(rated(game).map(|rr| format!("{} RR", crate::panel::signed(rr))));
    said.join(", ")
}

pub(crate) fn outcome(game: &Game) -> Color32 {
    match game.result.as_deref() {
        Some("Victory") => colour::ALLY,
        Some("Defeat") => colour::ENEMY,
        _ => colour::TEXT_FAINT,
    }
}

/// When something kept at `at`, in seconds since 1970, was, for the middle
/// of a sentence: "3 hours ago", "yesterday" or "on Nov 24, 2026".
pub(crate) fn kept_ago(now_ms: i64, at: Option<f64>) -> String {
    at.map_or_else(
        || "earlier".to_owned(),
        |at| {
            let then_ms = (at * 1000.0) as i64;
            dated(now_ms, then_ms).map_or_else(
                || ago(now_ms, then_ms).to_lowercase(),
                |day| format!("on {day}"),
            )
        },
    )
}

/// How long ago, or past a week the day itself, like "Nov 24, 2026".
pub(crate) fn ago(now_ms: i64, then_ms: i64) -> String {
    if let Some(day) = dated(now_ms, then_ms) {
        return day;
    }
    let minutes = (now_ms - then_ms).max(0) as f64 / 60_000.0;
    let hours = minutes / 60.0;
    if minutes < 1.0 {
        "Just now".to_owned()
    } else if hours < 1.0 {
        some_ago(minutes, "minute")
    } else if hours < 24.0 {
        some_ago(hours, "hour")
    } else {
        let day = |ms: i64| overseer_native::local_day(ms.div_euclid(1000)).map(day_number);
        // By the calendar, as 30 hours ago can be two days back.
        let days = day(now_ms)
            .zip(day(then_ms))
            .map_or(hours / 24.0, |(now, then)| (now - then) as f64);
        days_ago(hours, days)
    }
}

// The day the clocks go back has 25 hours in it, so 24 of them can still be today.
fn days_ago(hours: f64, days: f64) -> String {
    if days < 1.0 {
        some_ago(hours, "hour")
    } else if days < 2.0 {
        "Yesterday".to_owned()
    } else {
        some_ago(days, "day")
    }
}

fn some_ago(n: f64, unit: &str) -> String {
    let n = n.floor();
    if n <= 1.0 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

/// Days since a fixed one long ago, so two dates can be counted between.
// The year starts in March here, which puts a leap day at its end.
fn day_number((year, month, day): (u16, u16, u16)) -> i64 {
    let (year, month) = (i64::from(year), i64::from(month));
    let (year, month) = if month < 3 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let leaps = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    365 * year + leaps + (153 * month + 2).div_euclid(5) + i64::from(day)
}

/// A week, in milliseconds. Past it a count of days reads worse than a date.
const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn dated(now_ms: i64, then_ms: i64) -> Option<String> {
    if now_ms - then_ms < WEEK_MS {
        return None;
    }
    let (year, month, day) = overseer_native::local_day(then_ms.div_euclid(1000))?;
    let month = MONTHS.get(usize::from(month).checked_sub(1)?)?;
    Some(format!("{month} {day}, {year}"))
}

#[cfg(test)]
mod tests {
    use super::{
        ASK_AGAIN, FRESH, History, Past, Unit, ago, day_number, days_ago, fitting, measures, shown,
        verdict,
    };
    use overseer_ui::space;

    #[test]
    fn another_accounts_games_are_not_shown_as_yours() {
        let mut history = History::showing(serde_json::json!({ "games": [] }));
        assert!(!history.not_mine(None), "nobody known to be signed in yet");
        assert!(!history.not_mine(Some("a")), "a is the first one known");
        assert!(!history.not_mine(Some("a")));
        assert!(history.past.shown().is_some());
        history.open.insert("a's game".to_owned());
        assert!(history.not_mine(Some("b")), "worth asking for b's");
        assert!(history.open.is_empty(), "b's newest opens in its place");
        assert!(history.past.shown().is_none());
        assert!(!history.not_mine(Some("b")), "only once");

        let mut history = History::showing(serde_json::json!({ "games": [], "savedAt": 5.0 }));
        assert!(history.not_mine(Some("a")), "whose they were was a guess");
        assert!(history.past.shown().is_none());
    }

    #[test]
    fn games_riot_listed_are_not_no_games() {
        let says = |asked: u32, partial: bool| {
            History::showing(serde_json::json!({
                "games": [], "asked": asked, "partial": partial,
            }))
            .status(true, 0)
            .unwrap_or_default()
        };
        assert!(says(1, true).contains("0 of 1 came back"));
        assert!(says(1, false).contains("0 of 1 came back"));
        assert!(says(0, false).contains("no games on this account"));
    }

    #[test]
    fn a_lost_connection_stops_the_loading_words() {
        let mut history = History {
            past: Past::Asking {
                id: 1,
                kept: None,
                saved_only: false,
            },
            ..History::default()
        };
        history.reconnected();
        let said = history.status(false, 0);
        assert_eq!(said.as_deref(), Some("Waiting for the backend to connect."));
    }

    #[test]
    fn an_observer_does_not_mix_the_teams() {
        let split = |yours: &str, teams: &[&str]| {
            let line = |team: &&str| super::Line {
                team: Some((*team).to_owned()),
                ..super::Line::default()
            };
            let game = super::Game {
                your_team: Some(yours.to_owned()),
                players: teams.iter().map(line).collect(),
                ..super::Game::default()
            };
            super::sides(&game).map(|(ours, theirs)| (ours.len(), theirs.len()))
        };
        assert_eq!(
            split("Red", &["Red", "Blue", "Blue", "Neutral"]),
            Some((1, 2))
        );
        assert_eq!(
            split("Neutral", &["Red", "Blue", "Blue", "Neutral"]),
            Some((2, 1))
        );
        assert_eq!(
            split("a", &["a", "b", "c"]),
            None,
            "a deathmatch is one lobby"
        );
    }

    #[test]
    fn the_first_load_says_so() {
        let history = History {
            past: Past::Asking {
                id: 1,
                kept: None,
                saved_only: false,
            },
            ..History::default()
        };
        assert_eq!(
            history.status(true, 0).as_deref(),
            Some("Loading your games.")
        );
    }

    #[test]
    fn yesterday_goes_by_the_calendar() {
        const HOUR: i64 = 3_600_000;
        let now = 1_796_000_000_000;
        for back in 24..160 {
            let then = now - back * HOUR;
            let mut dates: Vec<_> = (0..=back)
                .filter_map(|h| overseer_native::local_day((now - h * HOUR).div_euclid(1000)))
                .collect();
            dates.dedup();
            let expected = match dates.len() - 1 {
                0 => format!("{back} hours ago"),
                1 => "Yesterday".to_owned(),
                days => format!("{days} days ago"),
            };
            assert_eq!(ago(now, then), expected, "{back} hours back");
        }
        assert_eq!(ago(now, now - 23 * HOUR), "23 hours ago");
        assert_eq!(days_ago(24.3, 0.0), "24 hours ago");
        assert_eq!(days_ago(24.3, 1.0), "Yesterday");
    }

    #[test]
    fn a_narrow_row_keeps_the_score() {
        assert_eq!(shown(1000.0), 6);
        assert_eq!(
            shown(space::XL.mul_add(5.0, 495.0)),
            5,
            "the rank goes first"
        );
        assert_eq!(
            shown(space::XL.mul_add(1.0, 162.0)),
            2,
            "the score and the agent"
        );
        assert_eq!(shown(90.0), 1);
        assert_eq!(shown(80.0), 0);
    }

    #[test]
    fn the_verdict_counts_what_beat_your_usual() {
        let you = overseer_core::Line {
            kills: Some(20),
            deaths: Some(10),
            acs: Some(200),
            adr: Some(140),
            hs_pct: Some(20),
            kast: Some(75),
            ..overseer_core::Line::default()
        };
        let said = |kd: f64, acs: f64, adr: f64, hs: f64, kast: f64| {
            let usual = overseer_core::Usual {
                kd: Some(kd),
                acs: Some(acs),
                adr: Some(adr),
                hs_pct: Some(hs),
                kast: Some(kast),
                ..overseer_core::Usual::default()
            };
            verdict(&measures(&you, Some(&usual)))
        };
        let is = |said: Option<String>, what: &str| assert_eq!(said.as_deref(), Some(what));
        is(
            said(1.0, 150.0, 120.0, 30.0, 60.0),
            "4 of 5 stats above your average",
        );
        is(
            said(1.0, 150.0, 120.0, 10.0, 60.0),
            "All 5 stats above your average",
        );
        is(
            said(1.0, 150.0, 120.0, 10.0, 73.4),
            "All 5 stats above your average",
        );
        is(
            said(3.0, 250.0, 160.0, 20.0, 75.0),
            "3 of 5 stats below your average",
        );
        is(said(2.0, 201.0, 139.0, 20.0, 75.0), "About your average");
        is(said(2.0, 200.3, 139.7, 20.0, 75.0), "About your average");
        assert_eq!(verdict(&measures(&you, None)), None, "nothing to compare");
    }

    #[test]
    fn the_best_of_a_side_needs_somebody_to_beat() {
        let line = |kills, deaths| overseer_core::Line {
            kills: Some(kills),
            deaths: Some(deaths),
            ..overseer_core::Line::default()
        };
        let (a, b) = (line(20, 15), line(12, 9));
        let [kills, deaths, ..] = &super::COLUMNS;
        assert_eq!(super::best(kills, &[&a, &b]), Some(20.0));
        assert_eq!(super::best(deaths, &[&a, &b]), Some(9.0));
        assert_eq!(super::best(kills, &[&a]), None);
    }

    #[test]
    fn the_board_asks_a_few_times_after_a_match_and_then_stops() {
        let games = |id: &str| serde_json::json!({ "games": [{ "matchId": id }] });
        let mut history = History::showing(games("a"));
        assert_eq!(history.asks_for_board(), None);
        let again = |history: &mut History, id: &str| {
            let kept = std::mem::take(&mut history.past).into_kept();
            history.past = Past::Asking {
                id: 1,
                kept,
                saved_only: false,
            };
            history.answered(Ok(games(id)));
            history.asks_for_board().is_some()
        };
        history.lobby_up(true);
        assert!(again(&mut history, "a"), "Riot hasn't listed it yet");
        assert!(again(&mut history, "a"));
        assert!(!again(&mut history, "a"), "it was never listed");
        history.lobby_up(true);
        assert!(!again(&mut history, "b"), "it came");
        assert!(History::default().asks_for_board().is_some());
    }

    #[test]
    fn a_list_left_open_catches_up() {
        let left = |recent: serde_json::Value| History::showing(recent).asks_again();
        let saved = left(serde_json::json!({ "games": [], "savedAt": 1.0 }));
        assert!(saved.is_some_and(|left| left <= ASK_AGAIN));
        let live = left(serde_json::json!({ "games": [] }));
        assert!(live.is_some_and(|left| left > ASK_AGAIN && left <= FRESH));
    }

    #[test]
    fn a_game_riot_never_sends_is_not_asked_for_every_minute() {
        let mut history = History::default();
        let mut wait = |games: usize| {
            let games = vec![serde_json::json!({}); games];
            let kept = std::mem::take(&mut history.past).into_kept();
            history.past = Past::Asking {
                id: 1,
                kept,
                saved_only: false,
            };
            history.answered(Ok(serde_json::json!({ "games": games, "partial": true })));
            history.asks_again().is_some_and(|left| left <= ASK_AGAIN)
        };
        assert!(wait(18), "a minute at first");
        assert!(!wait(18), "nothing new came");
        assert!(!wait(18));
        assert!(wait(19), "more are coming in");
    }

    #[test]
    fn a_newer_list_leaves_the_closed_games_closed() {
        let games = || serde_json::json!({ "games": [{ "matchId": "a" }] });
        let mut history = History::showing(games());
        assert!(history.open.contains("a"), "the newest opens at first");
        history.open.clear();
        let kept = std::mem::take(&mut history.past).into_kept();
        history.past = Past::Asking {
            id: 1,
            kept,
            saved_only: false,
        };
        history.answered(Ok(games()));
        assert!(history.open.is_empty());
    }

    #[test]
    fn dates_are_counted_over_months_and_leap_days() {
        let apart = |a, b| day_number(b) - day_number(a);
        assert_eq!(apart((2026, 12, 31), (2027, 1, 1)), 1);
        assert_eq!(apart((2026, 2, 28), (2026, 3, 1)), 1);
        assert_eq!(apart((2028, 2, 28), (2028, 3, 1)), 2);
        assert_eq!(apart((2026, 1, 1), (2027, 1, 1)), 365);
    }

    #[test]
    fn a_difference_that_rounds_away_has_no_sign() {
        assert_eq!(Unit::Whole.write_gap(-0.4), "0");
        assert_eq!(Unit::Share.write_gap(0.3), "0%");
        assert_eq!(Unit::Ratio.write_gap(-0.004), "0.00");
        assert_eq!(Unit::Ratio.write_gap(-0.05), "-0.05");
        assert_eq!(Unit::Whole.write_gap(12.0), "+12");
    }

    #[test]
    fn a_narrow_scoreboard_keeps_the_game_over_the_ranks() {
        for width in (440..1400).step_by(20) {
            let fitted = fitting(width as f32);
            assert!(fitted.columns.len() >= 5, "{width} wide loses ACS");
            assert!(fitted.standing == 0.0 || width > 700, "{width} wide");
        }
        assert!(fitting(1200.0).standing > 0.0);
        assert_eq!(fitting(1200.0).columns.len(), 10);
    }

    #[test]
    fn ability_totals_and_tooltips_format_every_slot() {
        let line = overseer_core::Line {
            casts: Some([10, 12, 34, 4]),
            ..overseer_core::Line::default()
        };
        assert_eq!(super::util_total(&line), Some(60.0));
        let names = [
            "Stim Beacon".to_owned(),
            "Incendiary".to_owned(),
            "Sky Smoke".to_owned(),
            "Orbital Strike".to_owned(),
        ];
        let with_rate = super::casts_tip([10, 12, 34, 4], Some(&names), Some(24));
        assert!(with_rate.contains("E Sky Smoke: 34 (1.42/rd)"));
        assert!(with_rate.contains("X Orbital Strike: 4 (0.17/rd)"));
        let raw = super::casts_tip([1, 2, 3, 0], None, None);
        assert_eq!(raw, "C: 1\nQ: 2\nE: 3\nX: 0");
        assert!((super::ability_reach(1.5, 1.0) - 1.0).abs() < 1e-6);
        assert!((super::ability_reach(0.5, 1.0) + 1.0).abs() < 1e-6);
        assert!(super::ability_reach(1.0, 1.0).abs() < 1e-6);
        let empty = overseer_core::AbilityCasts {
            key: "Q".to_owned(),
            ..overseer_core::AbilityCasts::default()
        };
        assert_eq!(super::ability_tip(&empty), "Q");
    }

    #[test]
    fn abilities_and_legacy_games_render_cleanly_at_wide_and_narrow_sizes() {
        let recent = serde_json::json!({
            "games": [
                {
                    "matchId": "g-with",
                    "map": "Ascent",
                    "mode": "Swiftplay",
                    "rounds": 8,
                    "yourTeam": "Blue",
                    "abilities": [
                        {"key": "C", "name": "Stim Beacon", "casts": 1, "perRound": 0.12},
                        {"key": "Q", "name": "Incendiary", "casts": 4, "perRound": 0.50},
                        {"key": "E", "name": "Sky Smoke", "casts": 16, "perRound": 2.00},
                        {"key": "X", "name": "Orbital Strike", "casts": 1, "perRound": 0.12}
                    ],
                    "players": [
                        {
                            "name": "Me#1", "team": "Blue", "agent": "Brimstone",
                            "kills": 8, "deaths": 4, "assists": 5, "acs": 250,
                            "casts": [1, 4, 16, 1],
                            "abilityNames": ["Stim Beacon", "Incendiary", "Sky Smoke", "Orbital Strike"],
                            "isSubject": true
                        },
                        {
                            "name": "Them#1", "team": "Red", "agent": "Jett",
                            "kills": 5, "deaths": 8, "assists": 1, "acs": 150,
                            "casts": null
                        }
                    ]
                },
                {
                    "matchId": "g-legacy",
                    "map": "Bind",
                    "mode": "Deathmatch",
                    "abilities": null,
                    "players": [{"name": "Me#1", "kills": 20, "deaths": 15, "isSubject": true}]
                }
            ]
        });
        for width in [520.0, 1200.0] {
            let mut history = History::showing(recent.clone());
            history.open.insert("g-legacy".to_owned());
            let mut harness = egui_kittest::Harness::builder()
                .with_size(egui::vec2(width, 860.0))
                .build_ui_state(
                    |ui, state: &mut (bool, History)| {
                        if state.0 {
                            let _noted = state.1.show(ui, 1_790_000_000_000, true);
                        }
                    },
                    (false, history),
                );
            overseer_ui::fonts::install_fonts(&harness.ctx);
            harness.state_mut().0 = true;
            harness.run();
            // Hover across both the abilities band and the UTIL scoreboard column.
            harness.hover_at(egui::pos2(width - 40.0, 150.0));
            harness.run();
            harness.hover_at(egui::pos2(width - 40.0, 310.0));
            harness.run();
        }
    }

    #[test]
    fn a_failed_refresh_keeps_the_games_from_before() {
        let mut history = History::showing(serde_json::json!({ "games": [] }));
        let Past::Have(games) = std::mem::take(&mut history.past) else {
            panic!("the games didn't land");
        };
        history.past = Past::Asking {
            id: 1,
            kept: Some(games),
            saved_only: false,
        };
        history.answered(Err("Riot is down.".to_owned()));
        assert!(matches!(history.past, Past::Refused { kept: Some(_), .. }));
        assert!(
            history
                .status(true, 0)
                .is_some_and(|said| said.contains("from before"))
        );
    }

    /// The box is open and has the keyboard after `act`, and whether it closed itself.
    fn box_after(act: impl Fn(&mut egui_kittest::Harness<'_, (bool, bool, super::Notes)>)) -> bool {
        use egui_kittest::kittest::Queryable as _;
        let game = super::Game {
            match_id: Some("m1".to_owned()),
            ..super::Game::default()
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(500.0, 300.0))
            .build_ui_state(
                move |ui, state: &mut (bool, bool, super::Notes)| {
                    if state.0 {
                        state.1 |= super::note(ui, &game, &mut state.2);
                    }
                },
                (false, false, super::Notes::default()),
            );
        overseer_ui::fonts::install_fonts(&harness.ctx);
        harness.state_mut().0 = true;
        harness.run();
        harness.get_by_label("Add a note").click();
        harness.run();
        assert!(
            harness.ctx.text_edit_focused(),
            "it opens with the keyboard"
        );
        assert!(!harness.state().1);
        act(&mut harness);
        harness.run();
        assert!(!harness.ctx.text_edit_focused());
        harness.query_by_label("Add a note").is_some() && harness.state().1
    }

    #[test]
    fn a_note_box_closes_once_it_loses_the_keyboard() {
        assert!(box_after(|h| h.key_press(egui::Key::Escape)));
        assert!(
            box_after(|h| {
                h.drag_at(egui::pos2(250.0, 290.0));
                h.drop_at(egui::pos2(250.0, 290.0));
            }),
            "a click away"
        );
        let folded = box_after(|h| {
            h.state_mut().0 = false;
            h.key_press(egui::Key::Escape);
            h.run();
            h.state_mut().0 = true;
        });
        assert!(folded, "folded while writing");
    }

    #[test]
    fn saved_warmup_shows_at_once_and_follows_with_live_without_flicker() {
        let mut history = History {
            past: Past::Asking {
                id: 1,
                kept: None,
                saved_only: true,
            },
            ..History::default()
        };
        let saved = serde_json::json!({
            "puuid": "me",
            "games": [{ "matchId": "m1" }],
            "savedAt": 5.0,
        });
        history.answered(Ok(saved));
        assert!(history.is_open("m1"), "saved game shows at once");
        assert_eq!(
            history.asks_for_board(),
            Some(std::time::Duration::ZERO),
            "immediately follows with a live refresh"
        );
        assert!(
            !history.not_mine(Some("me")),
            "matching puuid keeps saved games on screen"
        );
        // While the live refresh is in flight, no offline warning flashes.
        let kept = std::mem::take(&mut history.past).into_kept();
        history.past = Past::Asking {
            id: 2,
            kept,
            saved_only: false,
        };
        assert_eq!(history.status(true, 0), None);
        // Live answer settles the board; post-match asks sooner than ASK_AGAIN.
        history.answered(Ok(serde_json::json!({
            "puuid": "me",
            "games": [{ "matchId": "m1" }],
        })));
        assert_eq!(history.asks_for_board(), None);
        history.lobby_up(true);
        assert!(
            history
                .asks_for_board()
                .is_some_and(|wait| wait <= super::AFTER_MATCH && wait < ASK_AGAIN)
        );
    }
}
