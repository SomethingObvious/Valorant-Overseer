//! The bottom half of the panel, with one account's recent history. The board
//! is pushed once a second and has to stay small, so this is only asked for
//! when somebody is selected. It answers what the board raises, like whether
//! that Diamond 3 came last week on the way up or last month on the way down.

use std::collections::HashMap;

use egui::{Align2, Rect, Sense, Ui, pos2, vec2};
use overseer_core::{Bridge, CareerMatch, Profile};

use crate::board::{self, Side};
use crate::panel::{self, heading, line, stat};
use overseer_ui::{Face, caps_text, colour, size, space};

const CHART: f32 = 44.0;
const LISTED: usize = 5;

#[derive(Debug, Default)]
pub(crate) enum Career {
    #[default]
    Nothing,
    Asking {
        id: u64,
        puuid: String,
    },
    Have {
        puuid: String,
        profile: Box<Profile>,
    },
    Refused {
        puuid: String,
        why: String,
    },
}

impl Career {
    fn about(&self) -> Option<&str> {
        match self {
            Self::Nothing => None,
            Self::Asking { puuid, .. } | Self::Have { puuid, .. } | Self::Refused { puuid, .. } => {
                Some(puuid)
            }
        }
    }

    pub(crate) fn follow(
        &mut self,
        bridge: &Bridge,
        selected: Option<&str>,
        live: bool,
        seen: &HashMap<String, Box<Profile>>,
    ) {
        let Some(puuid) = selected else {
            *self = Self::Nothing;
            return;
        };
        if self.about() == Some(puuid) {
            return;
        }
        if let Some(profile) = seen.get(puuid) {
            *self = Self::Have {
                puuid: puuid.to_owned(),
                profile: profile.clone(),
            };
            return;
        }
        if !live {
            return;
        }
        let id = bridge.ask("profile", serde_json::json!({ "puuid": puuid }));
        *self = Self::Asking {
            id,
            puuid: puuid.to_owned(),
        };
    }

    pub(crate) fn reconnected(&mut self) {
        if matches!(self, Self::Asking { .. }) {
            *self = Self::Nothing;
        }
    }

    pub(crate) fn answered(
        &mut self,
        id: u64,
        result: Result<serde_json::Value, String>,
        seen: &mut HashMap<String, Box<Profile>>,
    ) {
        let Self::Asking { id: waiting, puuid } = self else {
            return;
        };
        if *waiting != id {
            return;
        }
        let puuid = puuid.clone();
        *self = match result {
            Err(why) => Self::Refused { puuid, why },
            Ok(value) => match serde_json::from_value::<Profile>(value) {
                Ok(profile) => {
                    let profile = Box::new(profile);
                    seen.insert(puuid.clone(), profile.clone());
                    Self::Have { puuid, profile }
                }
                Err(_) => Self::Refused {
                    puuid,
                    why: "Their history came back in a shape this version can't read. Updating Overseer usually fixes this.".to_owned(),
                },
            },
        };
    }
}

pub(crate) fn show(ui: &mut Ui, career: &Career, puuid: &str, side: Side) {
    match career {
        Career::Asking { puuid: who, .. } if who == puuid => {
            heading(ui, "Career");
            line(
                ui,
                "Reading their last matches.",
                colour::TEXT_FAINT,
                size::MICRO,
            );
        }
        Career::Refused { puuid: who, why } if who == puuid => {
            heading(ui, "Career");
            line(ui, why, colour::TEXT_DIM, size::MICRO);
        }
        Career::Have {
            puuid: who,
            profile,
        } if who == puuid => {
            let id = egui::Id::new(("career-in", who));
            overseer_ui::motion::arrive(ui, id, 0.0, |ui| history(ui, profile, side));
        }
        _ => {}
    }
}

fn history(ui: &mut Ui, profile: &Profile, side: Side) {
    if profile.matches.is_empty() {
        heading(ui, "Career");
        line(ui, "No matches on record.", colour::TEXT_DIM, size::MICRO);
        return;
    }
    averages(ui, profile);
    rating(ui, profile, side);
    per_match_kd(ui, profile, side);
    guns(ui, profile);
    matches(ui, profile, side);
    together(ui, profile);
    habits(ui, profile);
}

fn averages(ui: &mut Ui, profile: &Profile) {
    let a = &profile.averages;
    let games = a.games.unwrap_or(profile.matches.len() as u32);
    heading(ui, &format!("Career, Last {games}"));
    let [kills, deaths, assists] =
        [a.kills, a.deaths, a.assists].map(|v| format!("{:.1}", v.unwrap_or(0.0)));
    let over = format!(
        "a game, averaged over their last {games} games of competitive, unrated, swiftplay and premier."
    );
    let [kills_are, deaths_are, assists_are] =
        ["Kills", "Deaths", "Assists"].map(|what| format!("{what} {over}"));
    panel::figures(
        ui,
        &[
            (&kills, colour::TEXT, "Kills a game", &kills_are),
            (&deaths, colour::TEXT, "Deaths", &deaths_are),
            (&assists, colour::TEXT, "Assists", &assists_are),
        ],
    );
}

fn rating(ui: &mut Ui, profile: &Profile, side: Side) {
    let run = profile.rating_run();
    if run.len() < 2 {
        return;
    }
    panel::subheading(ui, "Rating", colour::TEXT_DIM);
    let points: Vec<f32> = run.iter().map(|m| ladder(m)).collect();
    let flat = points
        .iter()
        .all(|p| (p - points.first().copied().unwrap_or(0.0)).abs() < 0.5);
    if !flat {
        rating_chart(ui, &run, &points);
    }

    let first = run.first().and_then(|m| m.rank_after.as_deref());
    let last = run.last().and_then(|m| m.rank_after.as_deref());
    let moved = points
        .last()
        .zip(points.first())
        .map_or(0.0, |(end, start)| end - start);
    let path = match (first, last) {
        (Some(a), Some(b)) if a != b => format!("{a} to {b}"),
        (_, Some(b)) => b.to_owned(),
        _ => String::new(),
    };
    let change = if flat {
        "Unchanged".to_owned()
    } else {
        format!("{moved:+.0} RR")
    };
    let tint = if moved > 0.0 {
        board::paint::win(side)
    } else {
        colour::TEXT_DIM
    };
    rating_summary(ui, &path, (&change, tint), run.len());
}

fn rating_summary(ui: &mut Ui, path: &str, (change, tint): (&str, egui::Color32), games: usize) {
    let (rect, _response) = ui.allocate_exact_size(
        vec2(ui.available_width(), space::XL + space::SM),
        Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    let y = rect.center().y;
    let over = caps_text(
        &painter,
        pos2(rect.right() - space::LG, y + 1.0),
        Align2::RIGHT_CENTER,
        &format!("over {games} games"),
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
    let changed = caps_text(
        &painter,
        pos2(over.left() - space::MD, y),
        Align2::RIGHT_CENTER,
        change,
        Face::Heavy.at(size::TITLE + 1.0),
        tint,
    );
    let font = Face::Display.at(size::LABEL + 1.0);
    let room = changed.left() - space::LG - (rect.left() + space::LG);
    let _path = caps_text(
        &painter,
        pos2(rect.left() + space::LG, y),
        Align2::LEFT_CENTER,
        &board::fit(&painter, path, &font, room),
        font,
        colour::TEXT,
    );
}

fn played(m: &CareerMatch) -> String {
    let mode = m
        .mode
        .as_deref()
        .filter(|mode| !mode.eq_ignore_ascii_case("competitive"));
    [m.agent.as_deref(), mode]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

const RATING_CHART: f32 = 96.0;

const TIER_LABELS: f32 = 64.0;

const BREATHE: f32 = 4.0;

/// The rating chart's scale, which has a dashed line at every tier's edge,
/// each tier named down the left in its own colour, and a barely there 0 and
/// 100 when it holds one tier. Over two, an edge is one tier's 100 and the
/// next one's 0 at once, so the names say it instead.
fn scale(painter: &egui::Painter, (rect, inner): (Rect, Rect), (low, high): (f32, f32)) {
    let y_of = |v: f32| inner.bottom() - inner.height() * (v - low) / (high - low);
    let tiers = ((high - low) / 100.0).round() as u32;
    let band = inner.height() / tiers.max(1) as f32;
    let every = if band >= 13.0 { 1 } else { 2 };
    let first = (low / 100.0).round() as u32;
    let rule = egui::Stroke::new(1.0, colour::TEXT_FAINT.gamma_multiply(0.35));
    for k in 0..=tiers {
        let y = y_of(100.0f32.mul_add(k as f32, low));
        // The top and bottom lines stand a little off the chart, so a game
        // at 0 or 100 RR has room around it instead of lying on the line.
        let (nudge, edge) = match k {
            0 => (BREATHE, Some("0")),
            k if k == tiers => (-BREATHE, Some("100")),
            _ => (0.0, None),
        };
        let edge = edge.filter(|_| tiers == 1);
        painter.extend(egui::Shape::dashed_line(
            &[
                pos2(inner.left(), y + nudge),
                pos2(inner.right(), y + nudge),
            ],
            rule,
            3.0,
            3.0,
        ));
        if let Some(rr) = edge {
            painter.text(
                pos2(inner.left() - space::SM, y + nudge),
                Align2::RIGHT_CENTER,
                rr,
                Face::Number.at(size::MICRO),
                colour::TEXT_FAINT,
            );
        }
        if k < tiers && k % every == 0 {
            let tier = first + k;
            let _named = caps_text(
                painter,
                pos2(rect.left() + space::LG, y - band / 2.0),
                Align2::LEFT_CENTER,
                &band_name(tier),
                Face::Display.at(size::MICRO),
                tier_ink(tier.min(IMMORTAL)),
            );
        }
    }
}

fn rating_chart(ui: &mut Ui, run: &[&CareerMatch], points: &[f32]) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), RATING_CHART), Sense::hover());
    if !ui.is_rect_visible(rect) || points.len() < 2 {
        return;
    }
    let inner = Rect::from_min_max(
        pos2(
            rect.left() + space::LG + TIER_LABELS,
            rect.top() + space::SM + BREATHE,
        ),
        pos2(
            rect.right() - space::LG,
            rect.bottom() - space::SM - BREATHE,
        ),
    );
    let (low, high) = points
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &p| {
            (lo.min(p), hi.max(p))
        });
    let low = (low / 100.0).floor() * 100.0;
    let high = ((high / 100.0).ceil() * 100.0).max(low + 100.0);
    let y_of = |v: f32| inner.bottom() - inner.height() * (v - low) / (high - low);
    let painter = ui.painter().clone();
    scale(&painter, (rect, inner), (low, high));
    let n = points.len() as f32;
    let spots: Vec<egui::Pos2> = points
        .iter()
        .enumerate()
        .map(|(i, &v)| pos2(inner.left() + inner.width() * i as f32 / (n - 1.0), y_of(v)))
        .collect();
    painter.add(egui::Shape::line(
        spots.clone(),
        egui::Stroke::new(2.0, colour::TEXT_STRONG),
    ));
    for spot in [spots.first(), spots.last()].into_iter().flatten() {
        painter.circle_filled(*spot, 3.0, colour::TEXT_STRONG);
    }
    if let Some(pointer) = response.hover_pos() {
        let i = nearest(inner, points.len(), pointer.x);
        if let (Some(spot), Some(m)) = (spots.get(i), run.get(i)) {
            readout(&painter, inner, *spot, m);
        }
    }
}

fn readout(painter: &egui::Painter, inner: Rect, spot: egui::Pos2, m: &CareerMatch) {
    painter.vline(spot.x, inner.y_range(), (1.0, colour::TEXT_FAINT));
    painter.circle_filled(spot, 3.5, colour::TEXT_STRONG);
    painter.circle_stroke(spot, 5.5, egui::Stroke::new(1.5, colour::TEXT_STRONG));
    let said = [
        m.rank_after.clone(),
        m.rr_after.map(|rr| format!("{rr} RR")),
        m.rr_delta.map(|d| format!("{d:+}")),
        m.map.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  \u{b7}  ");
    let galley = painter.layout_no_wrap(said, Face::Number.at(size::LABEL), colour::TEXT_STRONG);
    let size = galley.size() + vec2(2.0 * space::MD, space::SM);
    let x = if spot.x + space::MD + size.x <= inner.right() {
        spot.x + space::MD
    } else {
        (spot.x - space::MD - size.x).max(inner.left() - TIER_LABELS)
    };
    let y = if spot.y - space::MD - size.y >= inner.top() {
        spot.y - space::MD - size.y
    } else {
        spot.y + space::MD
    };
    let plate = Rect::from_min_size(pos2(x, y), size);
    painter.rect_filled(plate, 0, colour::BG_INSET);
    painter.rect_stroke(plate, 0, (1.0, colour::LINE), egui::StrokeKind::Inside);
    painter.galley(
        pos2(
            plate.left() + space::MD,
            plate.center().y - galley.size().y / 2.0,
        ),
        galley,
        colour::TEXT_STRONG,
    );
}

/// A band on the rating chart. Past Immortal 1 a band is another 100 RR, not
/// another tier.
fn band_name(band: u32) -> String {
    match band.checked_sub(IMMORTAL) {
        Some(0) => "Immortal".to_owned(),
        Some(above) => format!("Immortal +{} RR", above * 100),
        None => tier_name(band),
    }
}

/// A tier's name the way the game writes it: "Gold 2", "Radiant".
fn tier_name(tier: u32) -> String {
    if tier < 3 {
        return "Unranked".to_owned();
    }
    let group = overseer_ui::rank_group(tier);
    let mut name: String = group.chars().take(1).flat_map(char::to_uppercase).collect();
    name.push_str(group.get(1..).unwrap_or_default());
    if tier >= 27 {
        name
    } else {
        format!("{name} {}", tier.rem_euclid(3) + 1)
    }
}

fn tier_ink(tier: u32) -> egui::Color32 {
    // Toward the text colour rather than a label's, so Immortal's dark red
    // still reads at 5:1.
    overseer_ui::shape::blend(overseer_ui::rank(Some(tier)), colour::TEXT, 0.35)
}

fn ladder(m: &CareerMatch) -> f32 {
    // From Immortal 1 up, Riot's RR keeps counting past 100 instead of
    // starting again at each tier, so it climbs from Immortal 1's floor.
    let tier = f64::from(m.tier_after.unwrap_or(0).min(IMMORTAL)) * 100.0;
    let rr = f64::from(m.rr_after.unwrap_or(0));
    (tier + rr) as f32
}

/// Immortal 1's tier, where the RR stops starting again at each tier.
const IMMORTAL: u32 = 24;

fn per_match_kd(ui: &mut Ui, profile: &Profile, side: Side) {
    let mut values: Vec<f32> = profile
        .matches
        .iter()
        .filter_map(|m| m.kd)
        .map(|v| v as f32)
        .collect();
    if values.len() < 2 {
        return;
    }
    values.reverse();
    panel::subheading(ui, "K/D per Match", colour::TEXT_DIM);
    let _read = plot(ui, &values, 1.0, board::paint::win(side))
        .on_hover_text("Oldest first. The line marks a K/D of 1.");
}

/// Guns shown before the list is opened, and the most it opens to.
const GUNS_SHUT: usize = 3;

fn guns(ui: &mut Ui, profile: &Profile) {
    if profile.top_guns.is_empty() {
        return;
    }
    panel::subheading(ui, "Kills by Weapon", colour::TEXT_DIM);
    let open = ui.id().with("all-weapons");
    let open = ui
        .data(|store| store.get_temp::<bool>(open))
        .unwrap_or(false);
    let shown = if open {
        profile.top_guns.len()
    } else {
        GUNS_SHUT
    };
    let painter = ui.painter().clone();
    let small = Face::Number.at(size::LABEL);
    let widest = |text: &dyn Fn(&overseer_core::profile::Gun) -> String| {
        profile
            .top_guns
            .iter()
            .take(shown)
            .map(|gun| overseer_ui::caps_width(&painter, &text(gun), small.clone()))
            .fold(0.0_f32, f32::max)
    };
    // Both columns are as wide as their widest entry, so the figures line up
    // down the list and the bars all end at one edge.
    let kills_wide = widest(&gun_kills);
    let hs_wide = widest(&gun_hs);
    for gun in profile.top_guns.iter().take(shown) {
        gun_row(ui, &painter, gun, (kills_wide, hs_wide));
    }
    if profile.top_guns.len() > GUNS_SHUT {
        let _open = panel::toggle(
            ui,
            ui.id().with("all-weapons"),
            "Top Weapons",
            profile.top_guns.len(),
        );
    }
}

fn gun_row(
    ui: &mut Ui,
    painter: &egui::Painter,
    gun: &overseer_core::profile::Gun,
    (kills_wide, hs_wide): (f32, f32),
) {
    let Some(name) = gun.name.as_deref() else {
        return;
    };
    let small = Face::Number.at(size::LABEL);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::ROW_TIGHT), Sense::hover());
    let share = gun.share.unwrap_or(0).min(100);
    let said = gun.hs_pct.map_or_else(
        || format!("{name}: {share}% of their kills, no hits recorded"),
        |hs| format!("{name}: {share}% of their kills, {hs}% of hits to the head"),
    );
    let _read = response.on_hover_text(format!(
        "{said}. A victim's hits count for the weapon that killed them, and \
         the rest for that round's main gun."
    ));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let share = f32::from(u16::try_from(share).unwrap_or(0));
    let numeral = caps_text(
        painter,
        pos2(rect.left() + space::LG + 44.0, rect.center().y),
        Align2::RIGHT_CENTER,
        &format!("{}%", share as u32),
        Face::Heavy.at(size::TITLE + 2.0),
        colour::TEXT_STRONG,
    );
    let kills_at = rect.right() - space::LG;
    let hs_at = kills_at - kills_wide - space::LG;
    let start = numeral.right() + space::MD;
    let room = (hs_at - hs_wide - space::LG - start).max(space::XXL);
    let track = Rect::from_min_size(pos2(start, rect.center().y - 9.0), vec2(room, 18.0));
    painter.add(board::paint::slant(track, false, true, colour::BG_RAISED));
    let bar = Rect::from_min_size(track.min, vec2((room * share / 100.0).max(space::SM), 18.0));
    painter.add(board::paint::slant(
        bar,
        false,
        true,
        overseer_ui::shape::blend(colour::LINE, colour::TEXT_DIM, 0.22),
    ));
    let _name = caps_text(
        painter,
        pos2(start + space::SM, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        Face::Display.at(size::LABEL + 1.0),
        colour::TEXT,
    );
    let _hs = caps_text(
        painter,
        pos2(hs_at, rect.center().y),
        Align2::RIGHT_CENTER,
        &gun_hs(gun),
        small.clone(),
        if gun.hs_pct.is_some() {
            colour::TEXT
        } else {
            colour::TEXT_FAINT
        },
    );
    let _kills = caps_text(
        painter,
        pos2(kills_at, rect.center().y),
        Align2::RIGHT_CENTER,
        &gun_kills(gun),
        small,
        colour::TEXT_FAINT,
    );
}

fn gun_kills(gun: &overseer_core::profile::Gun) -> String {
    match gun.kills.unwrap_or(0) {
        1 => "1 kill".to_owned(),
        kills => format!("{kills} kills"),
    }
}

fn gun_hs(gun: &overseer_core::profile::Gun) -> String {
    gun.hs_pct
        .map_or_else(|| "HS -".to_owned(), |hs| format!("HS {hs}%"))
}

fn matches(ui: &mut Ui, profile: &Profile, side: Side) {
    panel::subheading(ui, "Last Matches", colour::TEXT_DIM);
    for m in profile.matches.iter().take(LISTED) {
        let (rect, _response) =
            ui.allocate_exact_size(vec2(ui.available_width(), space::ROW_TIGHT), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let painter = ui.painter().clone();
        let won = m.won();
        let tint = if won {
            board::paint::win(side)
        } else {
            colour::TEXT_FAINT
        };
        painter.rect_filled(
            Rect::from_min_size(
                pos2(rect.left() + space::LG, rect.top() + 3.0),
                vec2(2.0, rect.height() - 6.0),
            ),
            0,
            tint,
        );
        let left = rect.left() + space::LG + space::MD;
        let after = painter.text(
            pos2(left, rect.center().y),
            Align2::LEFT_CENTER,
            m.map.as_deref().unwrap_or("-"),
            Face::Body.at(size::MICRO),
            colour::TEXT,
        );
        painter.text(
            pos2(after.right() + space::MD, rect.center().y),
            Align2::LEFT_CENTER,
            played(m),
            Face::Body.at(size::MICRO),
            colour::TEXT_FAINT,
        );
        let mut right = rect.right() - space::LG;
        if let Some(delta) = m.rr_delta {
            let drawn = painter.text(
                pos2(right, rect.center().y),
                Align2::RIGHT_CENTER,
                format!("{delta:+}"),
                Face::Number.at(size::MICRO),
                if delta >= 0 {
                    board::paint::win(side)
                } else {
                    colour::TEXT_DIM
                },
            );
            right = drawn.left() - space::MD;
        }
        painter.text(
            pos2(right, rect.center().y),
            Align2::RIGHT_CENTER,
            format!(
                "{}/{}/{}",
                m.kills.unwrap_or(0),
                m.deaths.unwrap_or(0),
                m.assists.unwrap_or(0)
            ),
            Face::Number.at(size::MICRO),
            colour::TEXT_DIM,
        );
    }
}

fn together(ui: &mut Ui, profile: &Profile) {
    let named: Vec<&overseer_core::CoPlayer> = profile
        .co_players
        .iter()
        .filter(|c| c.name.is_some() && c.shared_matches.unwrap_or(0) >= 2)
        .take(5)
        .collect();
    if named.is_empty() {
        return;
    }
    if profile.co_players_from.as_deref() == Some("log") {
        panel::subheading(ui, "Played With Most", colour::TEXT_DIM);
    } else {
        panel::subheading(
            ui,
            &format!("Played With, Last {}", profile.matches.len()),
            colour::TEXT_DIM,
        );
    }
    for mate in named {
        stat(
            ui,
            &format!("{} games", mate.shared_matches.unwrap_or(0)),
            mate.name.as_deref().unwrap_or("-"),
            colour::TEXT,
            &mate
                .win_rate
                .map_or_else(String::new, |rate| format!("Won {rate}%")),
        );
    }
}

fn habits(ui: &mut Ui, profile: &Profile) {
    let force = &profile.force_habit;
    let bonus = profile.bonus_buys.first();
    if force.pct.is_none() && bonus.is_none() {
        return;
    }
    panel::subheading(ui, "Habits", colour::TEXT_DIM);
    if let (Some(pct), Some(chances)) = (force.pct, force.chances) {
        stat(
            ui,
            "Force",
            &format!("{pct}%"),
            if pct >= 60 {
                colour::WARN
            } else {
                colour::TEXT
            },
            &format!("of {chances} lost pistols"),
        );
    }
    if let Some(buy) = bonus {
        stat(
            ui,
            "Bonus",
            buy.name.as_deref().unwrap_or("-"),
            colour::TEXT,
            &format!(
                "{}% of {} bonus rounds",
                buy.share.unwrap_or(0),
                profile.bonus_rounds.unwrap_or(0)
            ),
        );
    }
}

/// Draws a series as bars measured from `rule`.
fn plot(ui: &mut Ui, values: &[f32], rule: f32, hot: egui::Color32) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), CHART), Sense::hover());
    if !ui.is_rect_visible(rect) || values.len() < 2 {
        return response;
    }
    let inner = Rect::from_min_max(
        pos2(rect.left() + space::LG, rect.top() + space::SM),
        pos2(rect.right() - space::LG, rect.bottom() - space::SM),
    );
    let (low, high) = bounds(values, rule);
    let height_of = |v: f32| inner.bottom() - inner.height() * (v - low) / (high - low);
    let painter = ui.painter();
    // Bars sit centred in equal slots, since on evenly spaced points the
    // first and last would hang half outside the box.
    let slot = inner.width() / values.len() as f32;
    let y = height_of(rule);
    painter.hline(inner.x_range(), y, (1.0, colour::LINE));
    for (i, &v) in values.iter().enumerate() {
        let middle = slot.mul_add(i as f32 + 0.5, inner.left());
        let top = height_of(v);
        let half = slot * 0.275;
        let bar = Rect::from_min_max(
            pos2(middle - half, top.min(y)),
            pos2(middle + half, top.max(y)),
        );
        let tint = if v >= rule { hot } else { colour::TEXT_FAINT };
        painter.rect_filled(bar, 0, tint);
    }
    response
}

fn nearest(inner: Rect, n: usize, x: f32) -> usize {
    let last = n.saturating_sub(1);
    let t = ((x - inner.left()) / inner.width().max(1.0)).clamp(0.0, 1.0);
    ((t * last as f32).round() as usize).min(last)
}

fn bounds(values: &[f32], rule: f32) -> (f32, f32) {
    let mut low = f32::INFINITY;
    let mut high = f32::NEG_INFINITY;
    for &v in values.iter().chain([&rule]) {
        low = low.min(v);
        high = high.max(v);
    }
    if !low.is_finite() || !high.is_finite() {
        return (0.0, 1.0);
    }
    let pad = ((high - low) * 0.15).max(0.05);
    (low - pad, high + pad)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{Career, band_name, ladder};
    use overseer_core::CareerMatch;

    /// Rating restarts at zero on promotion, so a raw plot draws a rank up as
    /// a crash.
    #[test]
    fn a_promotion_reads_as_a_rise() {
        let before = CareerMatch {
            tier_after: Some(17),
            rr_after: Some(96),
            ..CareerMatch::default()
        };
        let after = CareerMatch {
            tier_after: Some(18),
            rr_after: Some(12),
            ..CareerMatch::default()
        };
        assert!(
            ladder(&after) > ladder(&before),
            "ranking up drew as a fall"
        );
    }

    /// Immortal 1 at 85 RR to Immortal 2 at 120 is a 35 RR climb, since
    /// Immortal RR doesn't start again at each tier.
    #[test]
    fn immortal_rr_is_one_climb() {
        let at = |tier, rr| {
            ladder(&CareerMatch {
                tier_after: Some(tier),
                rr_after: Some(rr),
                ..CareerMatch::default()
            })
        };
        assert!((at(25, 120) - at(24, 85) - 35.0).abs() < f32::EPSILON);
        assert!((at(27, 600) - 3000.0).abs() < f32::EPSILON);
        assert_eq!(band_name(24), "Immortal");
        assert_eq!(band_name(26), "Immortal +200 RR");
        assert_eq!(band_name(21), "Ascendant 1");
    }

    #[test]
    fn a_late_answer_to_an_abandoned_question_is_dropped() {
        let mut career = Career::Asking {
            id: 4,
            puuid: "b".to_owned(),
        };
        let mut seen = HashMap::new();
        career.answered(3, Ok(serde_json::json!({ "puuid": "a" })), &mut seen);
        assert!(
            matches!(career, Career::Asking { id: 4, .. }),
            "an old answer landed on the current question"
        );
        career.answered(4, Ok(serde_json::json!({ "puuid": "b" })), &mut seen);
        assert!(matches!(career, Career::Have { .. }));
        assert!(seen.contains_key("b"), "an answer was not remembered");
        assert!(
            !seen.contains_key("a"),
            "an abandoned answer was remembered"
        );

        career.answered(4, Err("no".to_owned()), &mut seen);
        assert!(matches!(career, Career::Have { .. }));
    }

    #[test]
    fn a_reconnect_forgets_what_it_was_waiting_for() {
        let mut career = Career::Asking {
            id: 1,
            puuid: "a".to_owned(),
        };
        career.reconnected();
        assert!(matches!(career, Career::Nothing));

        let mut career = Career::Have {
            puuid: "a".to_owned(),
            profile: Box::default(),
        };
        career.reconnected();
        assert!(matches!(career, Career::Have { .. }));
    }
}
