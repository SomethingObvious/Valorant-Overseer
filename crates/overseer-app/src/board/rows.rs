use egui::{Align2, Color32, Rect, Response, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{colour, motion, shape, size, space};

use super::grid::{Grid, Placed};
use super::{Side, paint};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Metrics {
    pub(crate) height: f32,
    pub(crate) name: f32,
    pub(crate) emblem: f32,
    pub(crate) tier: f32,
    pub(crate) kd: f32,
    pub(crate) stat: f32,
    pub(crate) pip: f32,
    pub(crate) tags_first: bool,
}

impl Metrics {
    /// The killfeed crop's width. Riot cuts it two by one, so it is as tall
    /// as the slab and twice as wide.
    pub(crate) fn crop(self) -> f32 {
        self.height * 2.0
    }
}

pub(crate) const ENEMY: Metrics = Metrics {
    height: 56.0,
    name: 21.0,
    emblem: 36.0,
    tier: 16.0,
    kd: 32.0,
    stat: 17.0,
    pip: 9.0,
    tags_first: false,
};

pub(crate) const ALLY: Metrics = Metrics {
    height: 42.0,
    name: 16.0,
    emblem: 24.0,
    tier: 13.0,
    kd: 21.0,
    stat: 14.0,
    pip: 7.0,
    tags_first: false,
};

pub(crate) const SMALL: Metrics = Metrics {
    height: 44.0,
    name: 18.0,
    emblem: 28.0,
    tier: 14.0,
    kd: 26.0,
    stat: 15.0,
    pip: 8.0,
    tags_first: false,
};

pub(crate) const GAP: f32 = space::SM;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Look<'a> {
    pub(crate) side: Side,
    pub(crate) metrics: Metrics,
    pub(crate) selected: bool,
    pub(crate) noted: bool,
    pub(crate) tag: Option<&'a str>,
    pub(crate) note: Option<&'a str>,
    pub(crate) counted: f32,
    pub(crate) still: bool,
    pub(crate) board: &'a overseer_core::Board,
}

const fn nothing_yet(board: &overseer_core::Board) -> &'static str {
    if board.reading.is_some() {
        "Reading their games."
    } else {
        "Nothing on them yet."
    }
}

pub(crate) fn spoken(player: &Player) -> String {
    let (name, _tag, standing_in) = shown_name(player);
    let full = player.name.as_deref().filter(|n| !n.is_empty());
    let mut said = vec![match full {
        Some(full) => full.to_owned(),
        None if player.hidden.name => name.to_owned(),
        None => "Unknown player".to_owned(),
    }];
    if standing_in && player.hidden.name && name != "Hidden" {
        said.push("name hidden".to_owned());
    }
    let rank = player.rank.as_deref().filter(|r| !r.is_empty());
    said.extend(
        agent_beside(player)
            .into_iter()
            .chain(rank)
            .map(str::to_owned),
    );
    if let Some(kd) = player.kd {
        let n = player.form.len();
        said.push(if few_games(player) {
            format!("K/D {kd:.2} from {n} game{}", if n == 1 { "" } else { "s" })
        } else {
            format!("K/D {kd:.2}")
        });
    }
    if let Some((size, earlier)) = player
        .party
        .as_ref()
        .and_then(|p| p.size.map(|size| (size, p.earlier)))
        .filter(|&(n, _)| n > 1)
    {
        let maybe = if earlier { "maybe " } else { "" };
        said.push(format!("{maybe}in a party of {size}"));
    } else if let Some(size) = player
        .stack_guess
        .as_ref()
        .and_then(|g| g.size)
        .filter(|&n| n > 1)
    {
        said.push(format!("maybe in a party of {size}"));
    }
    if player.smurf {
        said.push("worth a look".to_owned());
        said.extend(player.smurf_reasons.iter().take(3).cloned());
    }
    said.join(", ")
}

pub(crate) fn row(ui: &mut Ui, player: &Player, grid: &Grid, look: &Look<'_>) -> Response {
    let flagged = player.smurf;
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), look.metrics.height),
        Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            look.selected,
            spoken(player),
        )
    });
    ui.add_space(GAP);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect.expand2(vec2(space::XL, space::MD)));
    let key = response.id.with(player.puuid.as_deref().unwrap_or(""));
    let lift = motion::eased(ui.ctx().animate_bool_with_time(
        key,
        response.hovered(),
        if look.still { 0.0 } else { motion::INSTANT },
    ));
    let fill = if look.selected {
        colour::BG_SELECTED
    } else if flagged && super::rival(look.board, look.side) {
        shape::blend(colour::BG_RAISED, colour::WARN, 0.07)
    } else {
        colour::BG_RAISED
    };
    let fill = shape::blend(fill, colour::BG_HOVER, lift * 0.8);
    paint::slab(&painter, rect, fill, lift, look.still);
    // The emblem's glow and the crop clip to the slab itself. The painter's
    // wider clip is there for the shadow, and through it the glow leaves
    // faint dots in the gap between rows.
    let inside = painter.with_clip_rect(rect);
    // The name stops at the first column, measured. Anybody worth a look
    // says so past the last column when there is room, else in place of
    // their tag.
    let (first, last) = grid.span().unwrap_or_else(|| (rect.width(), 0.0));
    let limit = rect.left() + first - space::MD;
    let room = rect.width() - space::LG - last - space::LG;
    let at_end = flagged && caps_width(&painter, FLAG, paint::label()) <= room;
    if player.agent.is_none() {
        paint::card_behind(&inside, player, rect, (fill, look.metrics.crop()));
    }
    let mut hovers = identity(&inside, player, (rect, limit), look, flagged && !at_end);
    // The fill alone is too close to a plain row's to say which one is picked.
    if look.selected {
        brackets(&painter, rect);
    }
    if flagged && super::rival(look.board, look.side) {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(4.0, rect.height())),
            0,
            colour::WARN,
        );
    }
    hovers.extend(stats(&inside, player, (rect, grid), look));
    if look.noted {
        paint::dog_ear(&painter, rect);
    }
    if at_end {
        let drawn = caps_text(
            &painter,
            pos2(rect.right() - space::LG, rect.center().y),
            Align2::RIGHT_CENTER,
            FLAG,
            paint::label(),
            colour::WARN,
        );
        hovers.push((drawn.expand(space::SM), Hover::Flag));
    }
    explain_at(&response, &hovers, player, look);
    response
}

pub(super) fn explain_at(
    response: &Response,
    hovers: &[(Rect, Hover<'_>)],
    player: &Player,
    look: &Look<'_>,
) {
    let on = response
        .hover_pos()
        .and_then(|pointer| hovers.iter().position(|(rect, _)| rect.contains(pointer)));
    match on.and_then(|i| hovers.get(i)) {
        Some((rect, Hover::Auto(tag))) if valuable(tag) => {
            let ink = word_ink(Some(tag), false, true).1;
            let chip = rect.shrink2(vec2(0.0, 1.0));
            super::tip::chip_hovered(&response.ctx, response.layer_id, chip, ink);
        }
        Some((rect, _)) => super::tip::mark_hovered(&response.ctx, response.layer_id, *rect),
        None => {}
    }
    let group = response.id.with("card");
    if let Some((rect, what)) =
        super::tip::lingering(&response.ctx, group, on).and_then(|i| hovers.get(i))
    {
        super::tip::under(&response.ctx, group, *rect, |ui| {
            explain(ui, what, player, look);
        });
    }
}

fn stats<'a>(
    inside: &egui::Painter,
    player: &'a Player,
    (rect, grid): (Rect, &Grid),
    look: &Look<'_>,
) -> Vec<(Rect, Hover<'a>)> {
    if filled(player, grid) {
        return grid
            .placed
            .iter()
            .filter_map(|placed| cell(inside, player, rect, (*placed, grid), look))
            .filter_map(|spot| Some((spot, Hover::Games(player.history_note.as_deref()?))))
            .collect();
    }
    if let Some(first) = grid.placed.first() {
        inside.text(
            pos2(rect.left() + first.left, rect.center().y),
            Align2::LEFT_CENTER,
            unknown_because(player, look),
            Face::Body.at(size::LABEL + 1.0),
            colour::TEXT_FAINT,
        );
    }
    Vec::new()
}

pub(super) fn unknown_because(player: &Player, look: &Look<'_>) -> &'static str {
    if player.name.as_deref().is_none_or(str::is_empty) && !player.hidden.name {
        "Riot didn't say who this is."
    } else {
        nothing_yet(look.board)
    }
}

/// Whether anything but how often you've met is known about the player yet.
// The backend sends an empty rank and a level of 0 when it has neither.
pub(super) fn known(player: &Player) -> bool {
    player.rank.as_deref().is_some_and(|r| !r.is_empty())
        || player.level.is_some_and(|l| l > 0)
        || player.kd.is_some()
        || player.win_rate.is_some()
        || !player.form.is_empty()
}

/// Whether the row has anything to show in the grid's columns.
fn filled(player: &Player, grid: &Grid) -> bool {
    known(player) || (player.met() > 0 && grid.placed.iter().any(|p| p.column.head == "met"))
}

pub(super) enum Hover<'a> {
    Auto(&'a overseer_core::AutoTag),
    Yours(&'a str),
    Flag,
    Games(&'a str),
}

fn explain(ui: &mut Ui, what: &Hover<'_>, player: &Player, look: &Look<'_>) {
    let accent = paint::win(look.side);
    match what {
        Hover::Auto(tag) => super::tip::auto(ui, tag, accent),
        Hover::Yours(tag) => super::tip::show(
            ui,
            &super::tip::Card {
                kind: "Your Tag",
                word: tag,
                means: look.note.unwrap_or("A word you gave them."),
                // The overlay, the one with `tags_first`, never gets the keyboard.
                evidence: if look.metrics.tags_first {
                    ""
                } else {
                    "N opens your note to change it."
                },
                accent: colour::TEXT_STRONG,
            },
        ),
        Hover::Games(note) => super::tip::show(
            ui,
            &super::tip::Card {
                kind: "Games",
                word: if player.history_done {
                    "All Found"
                } else {
                    "Some Missing"
                },
                means: note,
                evidence: "",
                accent,
            },
        ),
        Hover::Flag => {
            let reasons = player.smurf_reasons.join("\n");
            super::tip::show(
                ui,
                &super::tip::Card {
                    kind: "Flag",
                    word: FLAG,
                    means: "Numbers that are high for this rank and level.",
                    evidence: &reasons,
                    accent: colour::WARN,
                },
            );
        }
    }
}

pub(super) const FEW_GAMES: u32 = 10;

pub(super) const FEW_MAP_GAMES: u32 = 5;

const FLAG: &str = "Worth a Look";

/// What sits after the name, in the order it matters: the flag, the tag
/// you gave them, whether Riot hid them, and their Riot tag.
enum Mark<'a> {
    Flag,
    Yours(&'a str),
    Hidden,
    Riot(&'a str),
}

/// The name to draw, its tag, and whether it is a stand-in for one.
// The backend sends the agent as the name of somebody Riot hides or whose name
// it couldn't get, and only a missing tag tells that from a real one.
pub(crate) fn shown_name(player: &Player) -> (&str, &str, bool) {
    match player.name.as_deref().filter(|n| !n.is_empty()) {
        Some(full) => {
            let (name, tag) = split_name(full);
            (name, tag, tag.is_empty())
        }
        None if player.hidden.name => (player.agent.as_deref().unwrap_or("Hidden"), "", true),
        None => ("Unknown", "", true),
    }
}

/// Their agent, unless that is already standing in for their name.
pub(crate) fn agent_beside(player: &Player) -> Option<&str> {
    let (name, _tag, standing_in) = shown_name(player);
    player
        .agent
        .as_deref()
        .filter(|agent| !(standing_in && *agent == name))
}

/// The face and the name, the name stopping at `limit`. `flag` puts the
/// worth-a-look words after the Riot tag, or in its place when only one fits.
pub(super) fn identity<'a>(
    painter: &egui::Painter,
    player: &'a Player,
    (line, limit): (Rect, f32),
    look: &Look<'a>,
    flag: bool,
) -> Vec<(Rect, Hover<'a>)> {
    let mut hovers = Vec::new();
    let m = look.metrics;
    let crop = Rect::from_min_size(line.min, vec2(m.crop(), m.height));
    paint::crop(painter, player, crop);
    let x = crop.right() + space::LG;
    let (name, tag, standing_in) = shown_name(player);
    let riot = (!tag.is_empty()).then_some(Mark::Riot(tag));
    let mark = if flag {
        Some(Mark::Flag)
    } else if let Some(yours) = look.tag {
        Some(Mark::Yours(yours))
    } else if standing_in && player.hidden.name {
        Some(Mark::Hidden)
    } else {
        None
    };
    let middle = m.name.mul_add(-0.32, line.center().y);
    let font = Face::Display.at(m.name);
    let text = fit(painter, name, &font, limit - x);
    let mut after = x + caps_width(painter, &text, font.clone()) + space::SM;
    let riot_wide = riot.as_ref().map_or(0.0, |k| mark_width(painter, k, m));
    let mark_wide = mark.as_ref().map_or(0.0, |k| mark_width(painter, k, m));
    let both = after + riot_wide + mark.as_ref().map_or(0.0, |_| space::SM + mark_wide) <= limit;
    let moved = Some(tag).filter(|t| !both && !t.is_empty());
    let riot = riot.filter(|_| both);
    let fits = mark.is_none() || after + mark_wide <= limit;
    let beside = fits && matches!(mark, Some(Mark::Hidden));
    let hidden = standing_in && player.hidden.name && !beside;
    let named = caps_text(
        painter,
        pos2(x, middle),
        Align2::LEFT_CENTER,
        &text,
        font,
        name_colour(player, look.side, standing_in, flag && !fits),
    );
    if flag && !fits {
        hovers.push((named, Hover::Flag));
    }
    if let Some(tag) = riot {
        draw_mark(painter, &tag, pos2(after, middle), m);
        after += mark_width(painter, &tag, m) + space::SM;
    }
    if let Some(mark) = mark.filter(|_| fits) {
        let rect = Rect::from_min_size(pos2(after, middle - 9.0), vec2(mark_wide, 18.0));
        match mark {
            Mark::Flag => hovers.push((rect, Hover::Flag)),
            Mark::Yours(tag) => hovers.push((rect, Hover::Yours(tag))),
            Mark::Hidden | Mark::Riot(_) => {}
        }
        draw_mark(painter, &mark, pos2(after, middle), m);
    }
    // A chip is 14 px tall, so at small names the line drops far enough to
    // keep 4 px between its top and the name's caps.
    let below = m
        .name
        .mul_add(0.9, middle)
        .max(m.name.mul_add(0.36, middle) + 11.0);
    let yours = look
        .tag
        .filter(|_| flag || !fits)
        .and_then(|tag| yours_below(painter, tag, pos2(x, below + 1.0), limit, m));
    let start = yours
        .as_ref()
        .map_or(x, |(rect, _)| rect.right() + space::MD);
    hovers.extend(yours);
    hovers.extend(
        tag_line(
            painter,
            player,
            pos2(start, below),
            limit,
            (
                !(m.tags_first && player.auto_tags.iter().any(|t| t.tag.is_some())),
                hidden,
            ),
            moved,
        )
        .into_iter()
        .map(|(rect, tag)| (rect, Hover::Auto(tag))),
    );
    hovers
}

/// Your tag at the head of the line under the name, cut to the room there.
fn yours_below<'a>(
    painter: &egui::Painter,
    tag: &'a str,
    at: egui::Pos2,
    limit: f32,
    m: Metrics,
) -> Option<(Rect, Hover<'a>)> {
    let room = 2.0f32.mul_add(-space::MD, limit - at.x);
    let short = fit_by(&crate::notes::shown_tag(tag), room, |tag| {
        overseer_ui::text::typed_width(painter, tag, paint::label())
    });
    let mark = Mark::Yours(&short);
    let wide = mark_width(painter, &mark, m);
    if at.x + wide > limit {
        return None;
    }
    draw_mark(painter, &mark, at, m);
    let rect = Rect::from_min_size(pos2(at.x, at.y - 9.0), vec2(wide, 18.0));
    Some((rect, Hover::Yours(tag)))
}

fn name_colour(player: &Player, side: Side, standing_in: bool, amber: bool) -> Color32 {
    if amber {
        colour::WARN
    } else if standing_in {
        colour::TEXT_DIM
    } else if player.is_self {
        colour::YOU
    } else if side == Side::Enemy {
        colour::TEXT_STRONG
    } else {
        colour::TEXT
    }
}

/// A word's colour and its chip's edge. The likely buy is a forecast for the
/// round coming rather than a habit, so it takes the colour for a measurement.
fn word_ink(tag: Option<&overseer_core::AutoTag>, role: bool, chip: bool) -> (Color32, Color32) {
    match tag {
        None if role => (colour::TEXT_DIM, colour::TEXT_DIM),
        None => (colour::TEXT_FAINT, colour::TEXT_DIM),
        Some(t) if likely_buy(t) => (colour::INFO, colour::INFO),
        Some(_) if chip => (colour::TEXT_STRONG, colour::TEXT_DIM),
        Some(_) => (colour::TEXT, colour::TEXT_DIM),
    }
}

fn likely_buy(tag: &overseer_core::AutoTag) -> bool {
    tag.kind
        .as_deref()
        .is_some_and(|k| k.eq_ignore_ascii_case("likely buy"))
}

fn valuable(tag: &overseer_core::AutoTag) -> bool {
    tier(tag) == 0
}

fn tier(tag: &overseer_core::AutoTag) -> u8 {
    let kind = tag.kind.as_deref().unwrap_or_default();
    let is = |name: &str| kind.eq_ignore_ascii_case(name);
    if likely_buy(tag) || is("weapon") || is("economy") {
        0
    } else if is("agent") || is("rank") {
        1
    } else if is("duels") {
        2
    } else {
        3
    }
}

fn line_words(player: &Player, with_agent: bool, hidden: bool) -> (Option<&str>, Vec<Word<'_>>) {
    let agent = agent_beside(player).filter(|_| with_agent);
    let unpicked = player.agent.is_none();
    let role = player.main_role().filter(|_| unpicked);
    let mains: Vec<&str> = if unpicked {
        player
            .mains()
            .iter()
            .filter_map(|a| a.agent.as_deref())
            .collect()
    } else {
        Vec::new()
    };
    let mut tags: Vec<&overseer_core::AutoTag> = player
        .auto_tags
        .iter()
        .filter(|t| t.tag.is_some())
        .collect();
    tags.sort_by_key(|t| t.order.unwrap_or_else(|| tier(t)));
    let words = hidden
        .then_some("Hidden")
        .into_iter()
        .chain(role)
        .chain(agent)
        .chain(mains)
        .map(|a| (a, None))
        .chain(
            tags.into_iter()
                .filter_map(|t| Some((t.tag.as_deref()?, Some(t)))),
        )
        .collect();
    (role, words)
}

type Word<'a> = (&'a str, Option<&'a overseer_core::AutoTag>);

/// The line under the name, with as many of its words as fit before `limit`.
fn tag_line<'a>(
    painter: &egui::Painter,
    player: &'a Player,
    at: egui::Pos2,
    limit: f32,
    (with_agent, hidden): (bool, bool),
    riot: Option<&str>,
) -> Vec<(Rect, &'a overseer_core::AutoTag)> {
    let font = Face::Number.at(size::MICRO + 1.0);
    let riot = riot.map(|t| format!("#{t}"));
    let (role, mut words) = line_words(player, with_agent, hidden);
    let wide = |(word, tag): &Word<'_>| {
        let around = if tag.is_some_and(valuable) {
            space::MD * 3.0
        } else {
            space::LG
        };
        around + caps_width(painter, word, font.clone())
    };
    // A Riot tag keeps the case it was typed in, here as beside the name.
    let riot_wide = |riot: &str| overseer_ui::text::typed_width(painter, riot, font.clone());
    let leads = riot
        .as_deref()
        .filter(|riot| at.x + riot_wide(riot) + words.iter().map(wide).sum::<f32>() <= limit);
    if let Some(riot) = leads {
        words.insert(0, (riot, None));
    }
    let leads = leads.is_some();
    let mut x = at.x;
    let mut last_chip = false;
    let mut first = true;
    let mut drawn_tags = Vec::new();
    for (i, (word, tag)) in words.into_iter().enumerate() {
        let chip = tag.is_some_and(valuable);
        let pad = if chip { space::MD } else { 0.0 };
        let gap = if first {
            0.0
        } else if chip || last_chip {
            space::MD
        } else {
            space::LG
        };
        let typed = leads && i == 0;
        let wide = if typed {
            riot_wide(word)
        } else {
            2.0f32.mul_add(pad, caps_width(painter, word, font.clone()))
        };
        if x + gap + wide > limit {
            continue;
        }
        if !first && !chip && !last_chip {
            painter.circle_filled(pos2(x + gap / 2.0, at.y + 0.5), 1.0, colour::TEXT_FAINT);
        }
        let left = x + gap;
        let (tint, edge) = word_ink(tag, Some(word) == role, chip);
        let draw = if typed {
            overseer_ui::text::typed_text
        } else {
            caps_text
        };
        let drawn = draw(
            painter,
            pos2(left + pad, at.y),
            Align2::LEFT_CENTER,
            word,
            font.clone(),
            tint,
        );
        let area = Rect::from_min_max(
            pos2(left, at.y - 7.0),
            pos2(drawn.right() + pad, at.y + 7.0),
        );
        if chip {
            paint::chip_outline(painter, area, edge);
        }
        if let Some(tag) = tag {
            drawn_tags.push((area.expand2(vec2(space::SM - pad / 2.0, 1.0)), tag));
        }
        last_chip = chip;
        first = false;
        x = area.right();
    }
    drawn_tags
}

fn mark_width(painter: &egui::Painter, mark: &Mark<'_>, m: Metrics) -> f32 {
    match mark {
        Mark::Flag => caps_width(painter, FLAG, paint::label()),
        Mark::Hidden => caps_width(painter, "Hidden", paint::label()),
        Mark::Yours(tag) => 2.0f32.mul_add(
            space::MD,
            overseer_ui::text::typed_width(painter, &crate::notes::shown_tag(tag), paint::label()),
        ),
        Mark::Riot(tag) => {
            painter
                .layout_no_wrap(
                    format!("#{tag}"),
                    Face::Number.at(m.name * 0.62),
                    colour::TEXT_FAINT,
                )
                .size()
                .x
        }
    }
}

fn draw_mark(painter: &egui::Painter, mark: &Mark<'_>, at: egui::Pos2, m: Metrics) {
    let label = |text: &str, tint: Color32| {
        let _drawn = caps_text(painter, at, Align2::LEFT_CENTER, text, paint::label(), tint);
    };
    match mark {
        Mark::Flag => label(FLAG, colour::WARN),
        Mark::Hidden => label("Hidden", colour::TEXT_FAINT),
        Mark::Yours(tag) => {
            let tag = crate::notes::shown_tag(tag);
            let wide = 2.0f32.mul_add(
                space::MD,
                overseer_ui::text::typed_width(painter, &tag, paint::label()),
            );
            let chip = Rect::from_min_size(pos2(at.x, at.y - 8.0), vec2(wide, 16.0));
            painter.add(paint::slant(chip, false, true, colour::TEXT_STRONG));
            let _drawn = overseer_ui::text::typed_text(
                painter,
                pos2(chip.left() + space::MD - 1.0, chip.center().y),
                Align2::LEFT_CENTER,
                &tag,
                paint::label(),
                colour::BG,
            );
        }
        Mark::Riot(tag) => {
            let galley = painter.layout_no_wrap(
                format!("#{}", overseer_ui::bidi::in_order(tag)),
                Face::Number.at(m.name * 0.62),
                colour::TEXT_FAINT,
            );
            let top = at.y + 1.0 - galley.size().y / 2.0;
            painter.galley(pos2(at.x, top), galley, colour::TEXT_FAINT);
        }
    }
}

fn games_cell(painter: &egui::Painter, player: &Player, at: egui::Pos2, tall: f32) -> Option<Rect> {
    let (text, tint) = games_of(player);
    let drawn = painter.text(at, Align2::RIGHT_CENTER, text, Face::Display.at(tall), tint);
    games_mark(painter, player, drawn, tall * 0.5)
}

/// Draws the mark before a games count that won't grow, and returns the
/// count and the mark together as the spot that explains it on hover.
pub(super) fn games_mark(
    painter: &egui::Painter,
    player: &Player,
    count: Rect,
    tall: f32,
) -> Option<Rect> {
    player.history_note.as_ref()?;
    let right = count.left() - space::SM;
    let mark = paint::games_mark(painter, right, count.center().y, tall, player.history_done);
    Some(mark.union(count).expand(space::SM))
}

fn games_of(player: &Player) -> (String, Color32) {
    match (player.kd, player.form.len()) {
        (Some(_), n) if n > 0 => (
            n.to_string(),
            if few_games(player) {
                colour::TEXT_FAINT
            } else {
                colour::TEXT_DIM
            },
        ),
        _ => ("-".to_owned(), colour::TEXT_FAINT),
    }
}

pub(super) fn level_of(player: &Player) -> (String, Color32) {
    // Riot sends 0 for a level it won't share, and no ranked player is really 0.
    match player.level.filter(|&l| l > 0) {
        Some(l) if player.hidden.level => (l.to_string(), colour::TEXT_FAINT),
        Some(l) if l < 60 && player.rank_tier.unwrap_or(0) >= 3 => {
            (l.to_string(), colour::TEXT_STRONG)
        }
        Some(l) => (l.to_string(), colour::TEXT_DIM),
        None => ("-".to_owned(), colour::TEXT_FAINT),
    }
}

fn cell(
    painter: &egui::Painter,
    player: &Player,
    line: Rect,
    (placed, grid): (Placed, &Grid),
    look: &Look<'_>,
) -> Option<Rect> {
    let peak_under_rank = grid.peak_under_rank;
    let m = look.metrics;
    let left = line.left() + placed.left;
    let right = line.left() + placed.right;
    let y = line.center().y;
    let side = look.side;
    let stat = |text: String, tint: Color32| {
        painter.text(
            pos2(right, y),
            Align2::RIGHT_CENTER,
            text,
            Face::Display.at(m.stat),
            tint,
        );
    };
    let mut spot = None;
    match placed.column.head {
        "rank" if right - left < 100.0 => {
            let centre = pos2(f32::midpoint(left, right), y);
            emblem_only(painter, player, centre, look, peak_under_rank);
        }
        "rank" => rank_cell(painter, player, pos2(left, y), look, peak_under_rank),
        "peak" => peak_cell(painter, player, pos2(left, y), look),
        "k/d" => match player.kd {
            Some(_) => kd_cell(painter, player, pos2(right, y), look),
            None => stat("-".to_owned(), colour::TEXT_FAINT),
        },
        "games" => spot = games_cell(painter, player, pos2(right, y), m.stat),
        "hs" => {
            let (text, tint) = hs(side, player.hs_pct);
            stat(text, tint);
        }
        "win" => {
            let (text, tint) = rate(side, player.win_rate, player.games, FEW_GAMES);
            stat(text, tint);
        }
        "lvl" => {
            let (text, tint) = level_of(player);
            stat(text, tint);
        }
        "met" => match player.met() {
            0 => {}
            n => stat(format!("{n}x"), colour::INFO),
        },
        "map" => {
            let map = player.map_win_rate.as_ref();
            let (text, tint) = rate(
                side,
                map.and_then(|m| m.win_rate),
                map.and_then(|m| m.games),
                FEW_MAP_GAMES,
            );
            stat(text, tint);
        }
        "rr" => match rr(player) {
            Some(rr) => stat(rr.to_string(), colour::TEXT_DIM),
            None => stat("-".to_owned(), colour::TEXT_FAINT),
        },
        "last 5" => {
            paint::pips(
                painter,
                &player.form,
                pos2(left, y),
                m.pip,
                paint::win(side),
            );
        }
        _ => {}
    }
    spot
}

pub(super) fn rate(
    side: Side,
    rate: Option<f64>,
    games: Option<u32>,
    few: u32,
) -> (String, Color32) {
    match rate {
        Some(v) if games.is_some_and(|g| g < few) => (format!("{v:.0}%"), colour::TEXT_FAINT),
        Some(v) => (
            format!("{v:.0}%"),
            paint::heat(side, (v as f32 - 46.0) / 14.0),
        ),
        None => ("-".to_owned(), colour::TEXT_FAINT),
    }
}

pub(super) fn hs(side: Side, hs: Option<f64>) -> (String, Color32) {
    hs.map_or_else(
        || ("-".to_owned(), colour::TEXT_FAINT),
        |v| {
            (
                format!("{v:.0}%"),
                paint::heat(side, (v as f32 - 16.0) / 16.0),
            )
        },
    )
}

fn emblem_only(
    painter: &egui::Painter,
    player: &Player,
    centre: egui::Pos2,
    look: &Look<'_>,
    with_peak: bool,
) {
    let tier = player.rank_tier.unwrap_or(0);
    let spin = if look.still { 0.0 } else { 1.0 };
    let side = look.metrics.emblem;
    if tier >= 3 {
        paint::emblem(painter, tier, pos2(centre.x, centre.y + 1.5), side, spin);
    } else {
        painter.text(
            centre,
            Align2::CENTER_CENTER,
            "-",
            Face::Display.at(look.metrics.tier),
            colour::TEXT_FAINT,
        );
    }
    if let Some(peak) = player
        .peak_rank_tier
        .filter(|p| with_peak && *p >= tier + 3 && *p >= 3)
    {
        let badge = side * 0.5;
        paint::emblem(
            painter,
            peak,
            pos2(side.mul_add(0.42, centre.x), side.mul_add(0.32, centre.y)),
            badge,
            spin,
        );
    }
}

const FEW_KD_GAMES: usize = 3;

pub(crate) fn few_games(player: &Player) -> bool {
    (1..FEW_KD_GAMES).contains(&player.form.len())
}

fn kd_cell(painter: &egui::Painter, player: &Player, right: egui::Pos2, look: &Look<'_>) {
    let few = few_games(player);
    let shown = player.kd.unwrap_or_default() * f64::from(look.counted);
    let _landed = paint::numeral(
        painter,
        &format!("{shown:.2}"),
        pos2(right.x, right.y - 1.5),
        &Face::Heavy.at(look.metrics.kd),
        if few {
            colour::TEXT_FAINT
        } else {
            paint::kd_heat(look.side, player.kd)
        },
    );
}

fn peak_cell(painter: &egui::Painter, player: &Player, at: egui::Pos2, look: &Look<'_>) {
    let m = look.metrics;
    let (Some(tier), Some(name)) = (
        player.peak_rank_tier.filter(|t| *t >= 3),
        player.peak_rank.as_deref(),
    ) else {
        painter.text(
            at,
            Align2::LEFT_CENTER,
            "-",
            Face::Display.at(m.tier),
            colour::TEXT_FAINT,
        );
        return;
    };
    paint::emblem(
        painter,
        tier,
        pos2(at.x + m.emblem / 2.0, at.y + 1.5),
        m.emblem,
        if look.still { 0.0 } else { 1.0 },
    );
    let x = at.x + m.emblem + space::SM;
    let act = player
        .peak_act
        .as_deref()
        .map(act_short)
        .filter(|a| !a.is_empty());
    let y = if act.is_some() {
        m.tier.mul_add(-0.4, at.y)
    } else {
        at.y
    };
    let above = tier >= player.rank_tier.unwrap_or(0) + 3;
    let _drawn = caps_text(
        painter,
        pos2(x, y),
        Align2::LEFT_CENTER,
        name,
        Face::Display.at(m.tier),
        if above {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        },
    );
    if let Some(act) = act {
        let _drawn = caps_text(
            painter,
            pos2(x, m.tier.mul_add(0.95, y)),
            Align2::LEFT_CENTER,
            &act,
            Face::Number.at(size::MICRO),
            colour::TEXT_FAINT,
        );
    }
}

fn short_rank(name: &str) -> String {
    let (group, division) = name.split_once(' ').unwrap_or((name, ""));
    let short = match group {
        "Ascendant" => "Asc",
        "Immortal" => "Imm",
        "Diamond" => "Dia",
        "Platinum" => "Plat",
        other => other,
    };
    format!("{short} {division}").trim().to_owned()
}

fn act_short(act: &str) -> String {
    let words: Vec<&str> = act.split_whitespace().collect();
    match words.as_slice() {
        [season, act_word, number] if act_word.eq_ignore_ascii_case("act") => {
            format!("{}A{number}", season.to_uppercase())
        }
        _ => words.concat(),
    }
}

fn rank_cell(
    painter: &egui::Painter,
    player: &Player,
    at: egui::Pos2,
    look: &Look<'_>,
    peak_under_rank: bool,
) {
    let m = look.metrics;
    let tier = player.rank_tier.unwrap_or(0);
    let Some(name) = player.rank.as_deref().filter(|n| !n.is_empty()) else {
        painter.text(
            at,
            Align2::LEFT_CENTER,
            "-",
            Face::Display.at(m.tier),
            colour::TEXT_FAINT,
        );
        return;
    };
    if tier >= 3 {
        paint::emblem(
            painter,
            tier,
            pos2(at.x + m.emblem / 2.0, at.y + 1.5),
            m.emblem,
            if look.still { 0.0 } else { 1.0 },
        );
    }
    let x = at.x + if tier >= 3 { m.emblem + space::SM } else { 0.0 };
    let peak = peak_line(player, tier).filter(|_| peak_under_rank);
    let y = if peak.is_some() {
        m.tier.mul_add(-0.4, at.y)
    } else {
        at.y
    };
    let _drawn = caps_text(
        painter,
        pos2(x, y),
        Align2::LEFT_CENTER,
        name,
        Face::Display.at(m.tier),
        if tier >= 3 {
            colour::TEXT
        } else {
            colour::TEXT_DIM
        },
    );
    if let Some(peak) = peak {
        let _drawn = caps_text(
            painter,
            pos2(x, m.tier.mul_add(0.95, y)),
            Align2::LEFT_CENTER,
            &peak,
            Face::Number.at(size::MICRO + 1.0),
            colour::TEXT_FAINT,
        );
    }
}

/// "Peak Asc 2 V25A4", for the rank cell when the peak has no column of its
/// own, whenever the peak is above today. With its act, because a peak on
/// its own reads as current.
pub(super) fn peak_line(player: &Player, tier: u32) -> Option<String> {
    let peak = player.peak_rank_tier?;
    let name = player.peak_rank.as_deref()?;
    let act = player
        .peak_act
        .as_deref()
        .map(act_short)
        .unwrap_or_default();
    (peak > tier && peak >= 3).then(|| {
        format!("Peak {}  {act}", short_rank(name))
            .trim()
            .to_owned()
    })
}

/// Their RR, which the backend sends as 0 for anybody who isn't ranked.
pub(crate) fn rr(player: &Player) -> Option<i64> {
    player.rank_tier.filter(|t| *t >= 3).and(player.rr)
}

fn split_name(full: &str) -> (&str, &str) {
    full.split_once('#').unwrap_or((full, ""))
}

/// The longest cut of a name that fits in `room`, measured in the face it
/// is drawn in, since a count of letters lets a wide name run into the rank.
pub(crate) fn fit(painter: &egui::Painter, name: &str, font: &egui::FontId, room: f32) -> String {
    fit_by(name, room, |name| caps_width(painter, name, font.clone()))
}

/// The same for words that aren't drawn in capitals, which `wide` measures.
fn fit_by(name: &str, room: f32, wide: impl Fn(&str) -> f32) -> String {
    let total = name.chars().count();
    if total <= 4 || wide(name) <= room {
        return name.to_owned();
    }
    let (mut low, mut high) = (4, total - 1);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if wide(&clip(name, mid)) <= room {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    clip(name, low)
}

fn clip(name: &str, keep: usize) -> String {
    if name.chars().count() <= keep {
        return name.to_owned();
    }
    let mut out: String = name.chars().take(keep.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

/// Bone brackets just outside a row's corners, the way the website marks
/// what its board key points at.
fn brackets(painter: &egui::Painter, rect: Rect) {
    let outer = rect.expand(5.0);
    let (arm, tall, thick) = (16.0, 14.0, 3.0);
    for (corner, (x, y)) in [
        (outer.left_top(), (1.0, 1.0)),
        (outer.right_top(), (-1.0, 1.0)),
        (outer.left_bottom(), (1.0, -1.0)),
        (outer.right_bottom(), (-1.0, -1.0)),
    ] {
        painter.rect_filled(
            Rect::from_two_pos(corner, corner + vec2(x * arm, y * thick)),
            0,
            colour::TEXT_STRONG,
        );
        painter.rect_filled(
            Rect::from_two_pos(corner, corner + vec2(x * thick, y * tall)),
            0,
            colour::TEXT_STRONG,
        );
    }
}

#[cfg(test)]
mod tests {
    use overseer_core::Player;

    use super::{Grid, filled, known, line_words, rr, spoken};

    fn hidden(name: &str, agent: &str) -> Player {
        let mut player = Player {
            name: Some(name.to_owned()),
            agent: Some(agent.to_owned()),
            rank: Some("Gold 2".to_owned()),
            ..Player::default()
        };
        player.hidden.name = true;
        player
    }

    #[test]
    fn a_hidden_name_is_said_once_and_keeps_the_agent() {
        assert_eq!(spoken(&hidden("Jett", "Jett")), "Jett, name hidden, Gold 2");
        let third = hidden("Player 3", "Jett");
        assert_eq!(spoken(&third), "Player 3, name hidden, Jett, Gold 2");
        let words = |player: &Player, beside: bool| -> Vec<String> {
            let (_role, words) = line_words(player, true, !beside);
            words.into_iter().map(|(word, _)| word.to_owned()).collect()
        };
        assert_eq!(words(&third, true), ["Jett"]);
        assert!(words(&hidden("Jett", "Jett"), true).is_empty());
        assert_eq!(words(&hidden("Jett", "Jett"), false), ["Hidden"]);
        assert_eq!(spoken(&Player::default()), "Unknown player");
    }

    #[test]
    fn an_unranked_zero_is_no_rating() {
        let at = |tier| Player {
            rank_tier: Some(tier),
            rr: Some(0),
            ..Player::default()
        };
        assert_eq!(rr(&at(0)), None);
        assert_eq!(rr(&at(12)), Some(0));
    }

    #[test]
    fn a_tag_with_no_room_beside_the_name_goes_below_it() {
        let ctx = egui::Context::default();
        overseer_ui::fonts::install_fonts(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let at = egui::pos2(0.0, 40.0);
            let below = |limit| super::yours_below(ui.painter(), "smurf", at, limit, super::SMALL);
            assert!(below(100.0).is_some());
            let long = "instalocks reyna every single game";
            let (chip, _) =
                super::yours_below(ui.painter(), long, at, 90.0, super::SMALL).expect("cut to fit");
            assert!(chip.width() > 60.0 && chip.right() <= 90.0, "{chip}");
            assert!(below(10.0).is_none());
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_meeting_counts_where_it_shows() {
        let player = Player {
            encounter: Some(overseer_core::Encounter {
                with_count: Some(4),
                ..overseer_core::Encounter::default()
            }),
            ..Player::default()
        };
        assert!(!known(&player));
        let grid = |hidden: &[String]| Grid::new(1400.0, 330.0, hidden);
        assert!(filled(&player, &grid(&[])));
        assert!(!filled(&player, &grid(&["met".to_owned()])));
    }
}
