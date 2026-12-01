use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_core::{Board, Player};
use overseer_ui::{Face, caps_text, colour, motion, shape, size, space};

use super::rows::{self, Look, Metrics};
use super::{GUTTER, ITEM, Scene, Side, Touched, heads, paint};

const CARD: Metrics = Metrics {
    height: 48.0,
    name: 17.0,
    emblem: 28.0,
    tier: 14.0,
    kd: 25.0,
    stat: 13.0,
    pip: 8.0,
    tags_first: true,
};

const RANK: f32 = 128.0;
const KD: f32 = 60.0;
const MORE: f32 = 172.0;
const SPACE: f32 = 14.0;
const TAIL: f32 = 12.0;
const STRIP: f32 = 26.0;
pub(crate) const STRIP_MIDDLE: f32 = STRIP / 2.0;
const HIDE_ROOM: f32 = 32.0;
/// How far a block sits under the one above it.
const BETWEEN: f32 = 14.0;

/// How tall the overlay is with one team of five: the strip, a plate and
/// five cards, and the gutter round them. egui's spacing under every
/// widget counts too. A deathmatch draws more cards than this.
pub(crate) const HEIGHT: f32 = GUTTER
    + STRIP
    + ITEM
    + BETWEEN
    + heads::PLATE
    + ITEM
    + space::SM
    + (CARD.height + ITEM + rows::GAP) * 5.0
    + GUTTER;

#[derive(Debug, Clone, Copy)]
struct Zones {
    name: f32,
    rank: f32,
    kd: f32,
    more: (f32, f32),
}

impl Zones {
    /// The zones of a row spanning `rect`, measured from its right edge so
    /// the name gets whatever is left.
    fn of(rect: Rect) -> Self {
        let right = rect.right() - TAIL;
        let more = (right - MORE, right);
        let kd = more.0 - SPACE;
        let rank = kd - KD - SPACE - RANK;
        Self {
            name: rank - SPACE,
            rank,
            kd,
            more,
        }
    }
}

pub(crate) fn overlay(ui: &mut Ui, scene: &Scene<'_>, order: &[(Side, &str); 2]) -> Touched {
    let top = ui.cursor().top();
    ui.add_space(GUTTER);
    strip(ui, scene.board, scene.lost);
    let enemies = scene
        .board
        .players
        .iter()
        .any(|p| super::side_of(scene.board, p) == Side::Enemy);
    for (side, team) in order {
        let players = super::roster(scene.board, team, scene.sort);
        if players.is_empty() || (enemies && *side != Side::Enemy) {
            continue;
        }
        ui.add_space(BETWEEN);
        let _worth = heads::team(ui, scene.board, *side, team);
        let mut placed = Vec::with_capacity(players.len());
        for player in &players {
            let look = look(scene, player, *side);
            placed.push(row(ui, player, &look));
        }
        let members: Vec<&Player> = scene
            .board
            .players
            .iter()
            .filter(|p| super::on(p, team))
            .collect();
        let tints = paint::party_tints(&members, *side);
        for party in paint::spines(&players, &tints) {
            if let (Some(first), Some(last)) = (placed.get(party.rows.0), placed.get(party.rows.1))
            {
                paint::spine(ui.painter(), &party, first.union(*last));
            }
        }
    }
    ui.add_space(GUTTER);
    Touched {
        drew: ui.cursor().top() - top,
        ..Touched::default()
    }
}

fn look<'a>(scene: &Scene<'a>, player: &'a Player, side: Side) -> Look<'a> {
    let id = player.puuid.as_deref();
    Look {
        side,
        metrics: CARD,
        selected: false,
        noted: id.is_some_and(|id| scene.notes.has(id)),
        tag: id.and_then(|id| scene.notes.tag(id)),
        note: id.and_then(|id| scene.notes.text(id)),
        counted: if scene.still {
            1.0
        } else {
            motion::eased(scene.since / super::COUNT)
        },
        still: scene.still,
        nothing: rows::nothing_yet(scene.board),
    }
}

fn strip(ui: &mut Ui, board: &Board, lost: bool) {
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), STRIP), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let bottom = rect.bottom() - 2.0;
    let mut x = rect.left();
    if let Some(map) = board.map.as_deref() {
        let drawn = caps_text(
            painter,
            pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            map,
            Face::Heavy.at(19.0),
            colour::TEXT_STRONG,
        );
        x = drawn.right() + space::LG;
    }
    if let Some(side) = board.side.as_deref() {
        let tint = paint::side_tint(Some(side), colour::TEXT_STRONG);
        x = crate::header::plate(painter, x, bottom, side, tint, true).right() + space::SM;
    }
    if let Some(mode) = board.mode.as_deref() {
        x = crate::header::plate(painter, x, bottom, mode, colour::TEXT_DIM, false).right();
    }
    let y = rect.center().y;
    let mut right = rect.right() - HIDE_ROOM;
    if let Some(score) = board.score.as_ref() {
        let font = Face::Heavy.at(size::DISPLAY);
        for (text, tint) in [
            (score.enemy.map(|n| n.to_string()), colour::ENEMY),
            (Some("-".to_owned()), colour::TEXT_FAINT),
            (score.ally.map(|n| n.to_string()), colour::ALLY),
        ] {
            let Some(text) = text else { continue };
            right = paint::numeral(painter, &text, pos2(right, y), &font, tint).left() - space::SM;
        }
        if let Some(round) = score.round {
            right = caps_text(
                painter,
                pos2(right - space::SM, y + 1.0),
                Align2::RIGHT_CENTER,
                &format!("Round {round}"),
                paint::label(),
                colour::TEXT_DIM,
            )
            .left()
                - space::XL;
        }
    }
    if let Some(chance) = board.win_prob {
        let tint = if chance >= 50.0 {
            colour::ALLY
        } else {
            colour::ENEMY
        };
        right = pair(
            painter,
            (right, y),
            "To Win",
            &format!("{chance:.0}%"),
            tint,
        );
    }
    hint(painter, (board, lost), (x, right), y);
}

fn hint(painter: &egui::Painter, (board, lost): (&Board, bool), (x, right): (f32, f32), y: f32) {
    let (hint, tint) = if lost {
        ("Reconnecting to Overseer".to_owned(), colour::WARN)
    } else if board.held_since.is_some() {
        ("Can't Reach VALORANT Right Now".to_owned(), colour::WARN)
    } else {
        (
            format!("{} Hides This", crate::hotkey::label()),
            colour::TEXT_FAINT,
        )
    };
    let wide = overseer_ui::caps_width(painter, &hint, paint::label());
    if x + space::XL + wide + space::XL <= right {
        let _hint = caps_text(
            painter,
            pos2(x + space::XL, y + 1.0),
            Align2::LEFT_CENTER,
            &hint,
            paint::label(),
            tint,
        );
    }
}

fn row(ui: &mut Ui, player: &Player, look: &Look<'_>) -> Rect {
    let m = look.metrics;
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), m.height), Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, rows::spoken(player))
    });
    ui.add_space(rows::GAP);
    if !ui.is_rect_visible(rect) {
        return rect;
    }
    let painter = ui.painter_at(rect.expand2(vec2(space::XL, space::MD)));
    let enemy = look.side == Side::Enemy;
    let flagged = player.smurf && enemy;
    let fill = if flagged {
        shape::blend(colour::BG_RAISED, colour::WARN, 0.07)
    } else {
        colour::BG_RAISED
    };
    paint::slab(&painter, rect, fill, 0.0, look.still);
    let inside = painter.with_clip_rect(rect);
    if player.agent.is_none() {
        paint::card_behind(&inside, player, rect, (fill, m.crop()));
    }
    let zones = Zones::of(rect);
    let mut hovers = rows::identity(&inside, player, (rect, zones.name), look, flagged);
    if flagged {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(4.0, rect.height())),
            0,
            colour::WARN,
        );
    }
    if look.noted {
        paint::dog_ear(&painter, rect);
    }
    if rows::known(player)
        && let Some(spot) = card(&inside, player, rect, zones, look)
        && let Some(note) = player.history_note.as_deref()
    {
        hovers.push((spot, rows::Hover::Games(note)));
    }
    rows::explain_at(&response, &hovers, player, look);
    rect
}

fn card(
    painter: &egui::Painter,
    player: &Player,
    rect: Rect,
    zones: Zones,
    look: &Look<'_>,
) -> Option<Rect> {
    let m = look.metrics;
    let upper = rect.height().mul_add(0.34, rect.top());
    let lower = rect.height().mul_add(0.72, rect.top());
    rank(painter, player, zones.rank, (upper, lower), look);
    if let Some(kd) = player.kd {
        let few = rows::few_games(player);
        let _kd = paint::numeral(
            painter,
            &format!("{:.2}", kd * f64::from(look.counted)),
            pos2(zones.kd, upper),
            &Face::Heavy.at(m.kd),
            if few {
                colour::TEXT_FAINT
            } else {
                paint::kd_heat(look.side, Some(kd))
            },
        );
    }
    let games = player.form.len();
    let spot = (games > 0)
        .then(|| {
            let said = caps_text(
                painter,
                pos2(zones.kd, lower + 1.0),
                Align2::RIGHT_CENTER,
                &format!("{games} {}", if games == 1 { "Game" } else { "Games" }),
                paint::label(),
                colour::TEXT_FAINT,
            );
            rows::games_mark(painter, player, said, said.height() * 0.6)
        })
        .flatten();
    let (left, right) = zones.more;
    paint::pips(
        painter,
        &player.form,
        pos2(left, upper),
        m.pip,
        paint::win(look.side),
    );
    let (level, tint) = rows::level_of(player);
    let end = pair(painter, (right, upper), "Lvl", &level, tint) - space::LG;
    if player.met() > 0 {
        let _met = pair(
            painter,
            (end, upper),
            "Met",
            &format!("{}×", player.met()),
            colour::INFO,
        );
    }
    let map = player.map_win_rate.as_ref();
    let mut end = right;
    for (name, (text, tint)) in [
        (
            "Map",
            rows::rate(
                look.side,
                map.and_then(|m| m.win_rate),
                map.and_then(|m| m.games),
                rows::FEW_MAP_GAMES,
            ),
        ),
        (
            "Win",
            rows::rate(look.side, player.win_rate, player.games, rows::FEW_GAMES),
        ),
        ("HS", rows::hs(look.side, player.hs_pct)),
    ] {
        end = pair(painter, (end, lower), name, &text, tint) - space::LG;
    }
    spot
}

fn rank(
    painter: &egui::Painter,
    player: &Player,
    left: f32,
    (upper, lower): (f32, f32),
    look: &Look<'_>,
) {
    let m = look.metrics;
    let tier = player.rank_tier.unwrap_or(0);
    let centre = f32::midpoint(upper, lower);
    if tier >= 3 {
        paint::emblem(
            painter,
            tier,
            pos2(left + m.emblem / 2.0, centre + 1.0),
            m.emblem,
            if look.still { 0.0 } else { 1.0 },
        );
    }
    let x = left + m.emblem + space::MD;
    let name = player
        .rank
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or("Unranked");
    let _tier = caps_text(
        painter,
        pos2(x, upper),
        Align2::LEFT_CENTER,
        name,
        Face::Display.at(m.tier),
        if tier >= 3 {
            colour::TEXT
        } else {
            colour::TEXT_DIM
        },
    );
    let under = rows::peak_line(player, tier).map_or_else(
        || player.rr.map(|rr| (format!("{rr} RR"), colour::TEXT_FAINT)),
        |peak| Some((peak, colour::TEXT_DIM)),
    );
    if let Some((text, tint)) = under {
        let _under = caps_text(
            painter,
            pos2(x, lower + 1.0),
            Align2::LEFT_CENTER,
            &text,
            paint::label(),
            tint,
        );
    }
}

fn pair(
    painter: &egui::Painter,
    (right, y): (f32, f32),
    name: &str,
    value: &str,
    tint: Color32,
) -> f32 {
    let drawn = caps_text(
        painter,
        pos2(right, y),
        Align2::RIGHT_CENTER,
        value,
        Face::Display.at(size::BODY),
        tint,
    );
    let named = caps_text(
        painter,
        pos2(drawn.left() - space::SM, y + 0.5),
        Align2::RIGHT_CENTER,
        name,
        paint::label(),
        colour::TEXT_FAINT,
    );
    named.left()
}
