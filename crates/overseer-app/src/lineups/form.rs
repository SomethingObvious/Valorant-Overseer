use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};
use overseer_core::{Atlas, Plan, Tools};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{colour, motion, size, space};

use super::draft::{Draft, Measure, Place};
use super::player::{self, Player, Prefs};
use super::request::{Job, Request};
use super::side::{notice, title, words};
use super::sketch::on_step;
use super::{GUNS, Mode, SPIKE, View, areas, pick, pictures, plan};
use crate::controls::{self, Tone};

/// The page above the footer. Returns a request when the clip's source
/// should be measured, or fetched to watch.
pub(super) fn body(ui: &mut Ui, atlas: &Atlas, view: &mut View) -> Option<Request> {
    let View {
        mode: Mode::Edit(draft),
        player,
        prefs,
        default_agent,
        new_default,
        main,
        viewing,
        ..
    } = view
    else {
        return None;
    };
    let default = &mut (default_agent.as_str(), new_default);
    let heading = if draft.lineup.id.is_some() {
        "Edit Lineup"
    } else {
        "Add a Lineup"
    };
    title(ui, heading, &draft.lineup.map);
    let planted = draft.lineup.agent == SPIKE;
    let placed = (planted || draft.lineup.stand.is_some()) && draft.lineup.land.is_some();
    section(ui, "On the Map", placed, false);
    placing(ui, atlas, draft, main.as_deref());
    section(ui, "Agent", !draft.lineup.agent.is_empty(), false);
    pick::agent(ui, atlas, draft, (main.as_deref(), default));
    if planted {
    } else if draft.lineup.agent == GUNS {
        section(ui, "Gun", draft.lineup.ability.is_some(), true);
        pick::gun(ui, draft);
    } else if draft.lineup.agent.is_empty() {
        section(ui, "Utility", false, true);
        words(ui, "Pick the agent first.", colour::TEXT_FAINT);
    } else {
        section(ui, "Utility", draft.lineup.ability.is_some(), true);
        pick::utility(ui, atlas, draft);
    }
    section(ui, "Side and Site", draft.lineup.site.is_some(), true);
    whereabouts(
        ui,
        atlas.maps.iter().find(|p| p.name == draft.lineup.map),
        draft,
    );
    section(ui, "Clip", !draft.source.trim().is_empty(), true);
    let asked = clip(ui, atlas.tools, draft, (player, *prefs));
    section(
        ui,
        "Name and Notes",
        !draft.lineup.title.trim().is_empty(),
        true,
    );
    let wide = ui.available_width();
    let hint = draft.named();
    let _title = controls::field(ui, &mut draft.lineup.title, &hint, wide);
    if draft.notes_open || !draft.notes.is_empty() {
        let _notes = controls::notes(
            ui,
            &mut draft.notes,
            "How to throw it, like jump and left click",
        );
    } else if controls::button(ui, "Add Notes", Tone::Plain, true).clicked() {
        draft.notes_open = true;
    }
    if let Some(at) = extras(ui, draft) {
        *viewing = Some((draft.lineup.images.clone(), at));
    }
    ui.add_space(space::XL);
    asked
}

pub(super) fn footer(ui: &mut Ui, view: &mut View) -> Option<Request> {
    let busy = view.pending.map(|(_, job)| job);
    let Mode::Edit(draft) = &mut view.mode else {
        return None;
    };
    let missing = draft.missing();
    let armed = controls::is_armed(ui.ctx(), &mut draft.discard);
    let (mut saved, mut cancelled) = (false, false);
    ui.horizontal(|ui| {
        saved = controls::button(
            ui,
            "Save Lineup",
            Tone::Primary,
            missing.is_none() && busy.is_none(),
        )
        .clicked();
        let cancel = if armed {
            "Click Again to Discard"
        } else {
            "Cancel"
        };
        cancelled = controls::button(ui, cancel, Tone::Plain, busy.is_none()).clicked();
    });
    ui.add_space(space::SM);
    // What a save of another lineup came to can come while this one's own
    // trouble is up.
    let refused = draft.refused.as_ref().map(|why| (why, true));
    let said = view.said.as_ref().map(|(text, failed)| (text, *failed));
    let said = said.filter(|(text, _)| draft.refused.as_ref() != Some(*text));
    let trouble = [refused, said];
    match (busy, missing) {
        (Some(Job::Save), _) => words(ui, "Saving.", colour::TEXT_DIM),
        (_, Some(why)) => notice(ui, why, colour::WARN),
        _ if trouble.iter().flatten().any(|(_, failed)| *failed) => {}
        _ if draft.lineup.title.trim().is_empty() => notice(
            ui,
            &format!("Ready to save as {}.", draft.named()),
            colour::ALLY,
        ),
        _ => notice(ui, "Ready to save.", colour::ALLY),
    }
    for (text, failed) in trouble.into_iter().flatten() {
        notice(ui, text, if failed { colour::BAD } else { colour::ALLY });
    }
    if cancelled
        && let Mode::Edit(draft) = &mut view.mode
        && draft.started()
        && !controls::pressed_twice(ui.ctx(), &mut draft.discard)
    {
    } else if cancelled {
        view.mode = Mode::Browse;
        view.said = None;
        return None;
    }
    saved.then_some(Request::Save)
}

fn section(ui: &mut Ui, name: &str, done: bool, optional: bool) {
    ui.add_space(space::LG);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let said = caps_text(
        painter,
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        name,
        Face::Display.at(size::BODY),
        colour::TEXT_STRONG,
    );
    let mut right = rect.right();
    if done {
        right = tick(painter, pos2(right - 8.0, rect.center().y)).left();
    } else if optional {
        let drawn = caps_text(
            painter,
            pos2(right, rect.center().y + 1.0),
            Align2::RIGHT_CENTER,
            "Optional",
            Face::Display.at(size::MICRO),
            colour::TEXT_FAINT,
        );
        right = drawn.left();
    }
    if right - space::MD > said.right() + space::MD {
        painter.hline(
            said.right() + space::MD..=right - space::MD,
            rect.center().y + 1.0,
            (1.0, colour::LINE),
        );
    }
}

fn tick(painter: &egui::Painter, centre: egui::Pos2) -> Rect {
    let mark = Rect::from_center_size(centre, vec2(12.0, 16.0));
    overseer_ui::widgets::pip(painter, mark, true);
    mark
}

const PLACE_ROW: f32 = 44.0;

fn placing(ui: &mut Ui, atlas: &Atlas, draft: &mut Draft, main: Option<&str>) {
    let most = areas::spots(draft.lineup.ability.as_deref()).map_or(1, |s| s.0);
    for (place, name, set) in rows(draft, most) {
        let next = draft.placing == place;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), PLACE_ROW), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, next, name)
        });
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let fill = if next {
                colour::BG_SELECTED
            } else if response.hovered() {
                colour::BG_HOVER
            } else {
                colour::BG_INSET
            };
            painter.rect_filled(rect, 0, fill);
            if next {
                let rail = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
                painter.rect_filled(rail, 0, colour::TEXT_STRONG);
            }
            let ink = if set {
                colour::TEXT_STRONG
            } else {
                colour::TEXT_FAINT.gamma_multiply(0.7)
            };
            let at = pos2(rect.left() + 26.0, rect.center().y);
            match place {
                Place::Stand => {
                    plan::pins::stand_mark(painter, at, 13.0, &draft.lineup, (ink, main));
                }
                Place::Land | Place::More | Place::Point(_) => {
                    plan::pins::land_mark(painter, at, 12.0, atlas, &draft.lineup, ink);
                }
            }
            let placed = draft.lineup.points.len() + usize::from(draft.lineup.land.is_some());
            let (status, tint) = status(place, (set, next), (placed, most));
            let text_at = rect.left() + 52.0;
            let _name = caps_text(
                painter,
                pos2(text_at, rect.top() + 15.0),
                Align2::LEFT_CENTER,
                name,
                Face::Display.at(size::TITLE),
                if next || set {
                    colour::TEXT_STRONG
                } else {
                    colour::TEXT_DIM
                },
            );
            painter.text(
                pos2(text_at, rect.top() + 31.0),
                Align2::LEFT_CENTER,
                &status,
                Face::Body.at(size::LABEL),
                tint,
            );
            if set {
                let _tick = tick(painter, pos2(rect.right() - 18.0, rect.center().y));
            }
        }
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            draft.placing = place;
        }
    }
}

fn rows(draft: &Draft, most: usize) -> Vec<(Place, &'static str, bool)> {
    let land = draft.lineup.land.is_some();
    let mut rows = if draft.lineup.agent == SPIKE {
        vec![(Place::Land, "Where It's Planted", land)]
    } else {
        vec![
            (
                Place::Stand,
                "Where You Stand",
                draft.lineup.stand.is_some(),
            ),
            (Place::Land, "Where It Lands", land),
        ]
    };
    if most > 1 {
        rows.push((
            Place::More,
            "More Places It Lands",
            !draft.lineup.points.is_empty(),
        ));
    }
    rows
}

fn status(
    place: Place,
    (set, next): (bool, bool),
    (placed, most): (usize, usize),
) -> (String, Color32) {
    let (words, tint) = match (place, set, next) {
        (Place::More, _, next) => {
            let words = format!(
                "{placed} of {most} placed. Click the map to add one, or one to take it off"
            );
            return (words, if next { colour::TEXT } else { colour::TEXT_DIM });
        }
        (_, true, true) => ("Click the map to move it", colour::TEXT),
        (_, true, false) => ("Placed", colour::TEXT_DIM),
        (_, false, true) => ("Click the map to place it", colour::TEXT),
        (_, false, false) => ("Not placed yet", colour::TEXT_FAINT),
    };
    (words.to_owned(), tint)
}

fn whereabouts(ui: &mut Ui, plan: Option<&Plan>, draft: &mut Draft) {
    ui.horizontal_wrapped(|ui| {
        for (side, name) in [("attack", "Attacking"), ("defense", "Defending")] {
            if controls::chip(ui, name, draft.lineup.side.as_deref() == Some(side)).clicked() {
                draft.lineup.side = Some(side.to_owned());
            }
        }
        ui.add_space(space::LG);
        for site in plan.map(|p| p.sites.as_slice()).unwrap_or_default() {
            let on = draft.lineup.site.as_ref() == Some(site);
            if controls::chip(ui, &format!("{site} Site"), on).clicked() {
                draft.lineup.site = if on { None } else { Some(site.clone()) };
            }
        }
    });
}

const GRIP: f32 = 11.0;
const SHORTEST: f64 = 0.5;
const CUTTING_ROOM: f32 = 150.0;
pub(super) const LONGEST: f64 = 90.0;
const ZOOM: f32 = 0.25;

/// The long description and the pictures, both optional. A picture comes in
/// from Windows' Open dialog or by dropping it onto the window.
/// Returns which picture was clicked.
fn extras(ui: &mut Ui, draft: &mut Draft) -> Option<usize> {
    let filled = !draft.description.trim().is_empty() || !draft.lineup.images.is_empty();
    section(ui, "Description and Pictures", filled, true);
    let _description = controls::notes(
        ui,
        &mut draft.description,
        "Anything else worth knowing about it, as long as it needs",
    );
    let (opened, removed) = pictures::thumbnails(ui, &draft.lineup.images, true);
    if let Some(at) = removed {
        draft.lineup.images.remove(at);
    }
    let room = draft.lineup.images.len() < pictures::MOST;
    if controls::button(ui, "Choose Pictures", Tone::Plain, room).clicked() {
        let ctx = ui.ctx().clone();
        overseer_native::pick_pictures(draft.form, move || ctx.request_repaint());
    }
    words(
        ui,
        &format!(
            "Or drop pictures onto the window. Up to {} each, as PNG or JPEG.",
            pictures::MOST
        ),
        colour::TEXT_FAINT,
    );
    opened
}

/// What is inside the quotes that Explorer's Copy as Path puts around a path.
fn unquoted(source: &str) -> Option<String> {
    let inside = source.trim().strip_prefix('"')?.strip_suffix('"')?;
    Some(inside.to_owned())
}

fn clip(
    ui: &mut Ui,
    tools: Tools,
    draft: &mut Draft,
    (slot, prefs): (&mut Option<Player>, Prefs),
) -> Option<Request> {
    if !draft.clip_open && draft.source.trim().is_empty() {
        if controls::button(ui, "Add a Clip", Tone::Plain, true).clicked() {
            draft.clip_open = true;
        }
        return None;
    }
    let source = draft.source.trim().to_owned();
    let loaded = !source.is_empty() && source == draft.measure.of;
    let busy = draft.measure.asking || draft.measure.fetching;
    let (label, can) = match (loaded, busy, draft.measure.file.is_some()) {
        (true, true, _) => ("Loading", false),
        (true, false, true) => ("Loaded", false),
        (true, false, false) => ("Load Again", true),
        (false, _, _) => ("Load Video", !source.is_empty()),
    };
    let mut wanted = false;
    ui.horizontal(|ui| {
        let wide = ui.available_width() - controls::width(ui, label) - space::SM;
        let typed = controls::field(
            ui,
            &mut draft.source,
            "A YouTube link, or a video file on this PC",
            wide,
        );
        if typed.changed() {
            if let Some(path) = unquoted(&draft.source) {
                draft.source = path;
            }
            draft.measure = Measure::default();
            *slot = None;
        }
        wanted = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        wanted |= controls::button(ui, label, Tone::Primary, can).clicked();
    });
    if wanted && can {
        draft.measure = Measure {
            wanted: true,
            ..Measure::default()
        };
        *slot = None;
    }
    watch(ui, draft, slot, prefs);
    scrub(ui, draft, slot);
    let (mut from, mut to) = (false, false);
    ui.horizontal(|ui| {
        caption(ui, "From");
        from = controls::field(ui, &mut draft.from, "0:00", 72.0).changed();
        ui.add_space(space::MD);
        caption(ui, "To");
        to = controls::field(ui, &mut draft.to, "9:99", 72.0).changed();
    });
    if let (Some(player), Some((start, end))) = (slot.as_mut(), kept(draft))
        && (from || to)
    {
        player.still(if to { end } else { start });
    }
    ui.horizontal(|ui| {
        caption(ui, "Volume");
        loudness(ui, &mut draft.volume);
    });
    let link = draft.source.trim().starts_with("http");
    missing(ui, tools, link);
    if controls::button(ui, "Remove Clip", Tone::Plain, true).clicked() {
        draft.source.clear();
        draft.from.clear();
        draft.to.clear();
        draft.clip_open = false;
        draft.measure = Measure::default();
        *slot = None;
    }
    if measure_now(draft, tools) {
        return Some(Request::Measure);
    }
    watch_now(draft, tools, link).then_some(Request::Watch)
}

pub(super) fn loudness(ui: &mut Ui, volume: &mut f32) {
    let mut shown = on_step(*volume, (0.0, 200.0, 5.0));
    let slid = ui.add(
        egui::Slider::new(&mut shown, 0.0..=200.0)
            .suffix("%")
            .step_by(5.0),
    );
    slid.widget_info(|| egui::WidgetInfo::slider(true, f64::from(shown), "Volume"));
    if slid.changed() {
        *volume = shown;
    }
}

fn watch(ui: &mut Ui, draft: &Draft, slot: &mut Option<Player>, prefs: Prefs) {
    let prefs = Prefs {
        autoplay: false,
        size: prefs.size * 0.6,
        ..prefs
    };
    let Some(file) = draft.measure.file.as_deref() else {
        if draft.measure.asking {
            words(ui, "Reading how long the video is.", colour::TEXT_FAINT);
        } else if draft.measure.fetching {
            words(
                ui,
                "Getting a copy of the video to watch here. A link downloads once, at up to 1080p.",
                colour::TEXT_FAINT,
            );
        } else if let Some(why) = draft.measure.failed.as_deref() {
            notice(ui, why, colour::WARN);
        } else if let Some((cut, runs)) = draft.cut.as_ref().filter(|_| draft.same_source()) {
            player::of(slot, cut, 0.0, prefs).show(ui, (0.0, *runs), 100.0, CUTTING_ROOM);
            words(
                ui,
                "The clip as it was saved. Load Video to trim it again.",
                colour::TEXT_FAINT,
            );
        }
        return;
    };
    let span = kept(draft).unwrap_or((0.0, LONGEST));
    let player = player::of(slot, file, span.0, prefs);
    player.follow(draft.volume, ui.input(|i| i.time));
    player.show(ui, span, 100.0, CUTTING_ROOM);
}

/// The trim bar, and the video following a handle while it is dragged, then
/// on the exact frame once it is let go. Windows' engine seeks as the handle
/// moves. When ffmpeg plays it instead, a strip of small frames is decoded
/// for the stretch the bar shows whenever nothing is held.
fn scrub(ui: &mut Ui, draft: &mut Draft, slot: &mut Option<Player>) {
    let held = draft.measure.held.is_some();
    let dragged = trim(ui, draft, slot.as_ref().and_then(Player::playhead));
    if let Some(player) = slot.as_mut() {
        if let Some(at) = dragged {
            draft.measure.last = Some(at);
            player.preview(ui.ctx(), at);
        } else if held
            && draft.measure.held.is_none()
            && let Some(at) = draft.measure.last.take()
        {
            player.still(at);
        }
        if draft.measure.held.is_none()
            && let Some(reach) = reach(draft)
        {
            player.prepare(reach);
        }
    }
}

fn reach(draft: &Draft) -> Option<(f64, f64)> {
    let (start, end) = kept(draft)?;
    Some(widened(start, end, draft.measure.length?))
}

fn widened(start: f64, end: f64, total: f64) -> (f64, f64) {
    let margin = (end - start).max(5.0);
    ((start - margin).max(0.0), (end + margin).min(total))
}

fn kept(draft: &Draft) -> Option<(f64, f64)> {
    let total = draft.measure.length?;
    let start = super::clip::seconds(&draft.from)
        .unwrap_or(0.0)
        .min(total)
        .max(0.0);
    let end = super::clip::seconds(&draft.to)
        .unwrap_or(total)
        .min(total)
        .max(start);
    Some((start, end))
}

fn missing(ui: &mut Ui, tools: Tools, link: bool) {
    for (needed, missing) in [
        (
            link && !tools.ytdlp,
            "yt-dlp isn't installed, so a clip can't come from a link. Install it with: winget install yt-dlp.yt-dlp",
        ),
        (
            !tools.ffmpeg,
            "ffmpeg isn't installed, so a clip can't be watched or cut. Install it with: winget install Gyan.FFmpeg",
        ),
    ] {
        if needed {
            notice(ui, missing, colour::WARN);
        }
    }
}

const fn watch_now(draft: &Draft, tools: Tools, link: bool) -> bool {
    let measure = &draft.measure;
    measure.length.is_some()
        && measure.file.is_none()
        && !measure.fetching
        && measure.failed.is_none()
        && tools.ffmpeg
        && (!link || tools.ytdlp)
}

fn measure_now(draft: &Draft, tools: Tools) -> bool {
    let source = draft.source.trim();
    if !draft.measure.wanted
        || source.is_empty()
        || source == draft.measure.of
        || draft.measure.asking
    {
        return false;
    }
    let link = source.starts_with("http");
    !((link && !tools.ytdlp) || (!link && !tools.ffmpeg))
}

fn trim(ui: &mut Ui, draft: &mut Draft, playhead: Option<f64>) -> Option<f64> {
    let (total, (mut start, mut end)) = draft.measure.length.zip(kept(draft))?;
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let track = Rect::from_min_max(
        pos2(rect.left() + GRIP, rect.top() + 16.0),
        pos2(rect.right() - GRIP, rect.top() + 32.0),
    );
    let (span, mut off) = draft
        .measure
        .held
        .unwrap_or_else(|| (around(ui, start, end, total), 0.0));
    let x_of = |t: f64| scale(track, span, t);
    let t_of = |x: f32| {
        let share = f64::from(((x - track.left()) / track.width()).clamp(0.0, 1.0));
        ((span.1 - span.0).mul_add(share, span.0) * 10.0).round() / 10.0
    };
    let mut held = false;
    let mut dragged = None;
    for left in [true, false] {
        let at = x_of(if left { start } else { end });
        // Each grip reaches outward, so two handles close together are both
        // still there to take.
        let (from, to) = if left {
            (2.0f32.mul_add(-GRIP, at), at + 3.0)
        } else {
            (at - 3.0, 2.0f32.mul_add(GRIP, at))
        };
        let grip = Rect::from_x_y_ranges(from..=to, track.top() - 7.0..=track.bottom() + 7.0);
        let response = ui
            .interact(grip, ui.id().with(("trim", left)), Sense::drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let value = if left { start } else { end };
        response.widget_info(|| {
            egui::WidgetInfo::slider(
                true,
                value,
                if left {
                    "Clip start, in seconds"
                } else {
                    "Clip end, in seconds"
                },
            )
        });
        held |= response.dragged();
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            if response.drag_started() {
                off = at - pointer.x;
            }
            let to = t_of(pointer.x + off);
            if left {
                start = to.min(end - SHORTEST).max(0.0);
                draft.from = super::clip::clock(start);
                dragged = Some(start);
            } else {
                end = to.max(start + SHORTEST).min(total);
                draft.to = super::clip::clock(end);
                dragged = Some(end);
            }
        }
    }
    draft.measure.held = held.then_some((span, off));
    if ui.is_rect_visible(rect) {
        bar(ui.painter(), (rect, track), total, span, (start, end));
        if let Some(at) = playhead.filter(|t| (span.0..=span.1).contains(t)) {
            let x = scale(track, span, at);
            let line =
                Rect::from_x_y_ranges(x - 1.0..=x + 1.0, track.top() - 3.0..=track.bottom() + 3.0);
            ui.painter().rect_filled(line, 0, colour::TEXT_STRONG);
        }
    }
    dragged
}

fn around(ui: &Ui, start: f64, end: f64, total: f64) -> (f64, f64) {
    let (lo, hi) = widened(start, end, total);
    let ease = |name: &str, to: f64| {
        f64::from(ui.ctx().animate_value_with_time(
            ui.id().with(name),
            to as f32,
            motion::lasting(ui.ctx(), ZOOM),
        ))
    };
    let lo = ease("trim-lo", lo);
    let hi = ease("trim-hi", hi);
    (lo, hi.max(lo + 0.1))
}

fn scale(track: Rect, span: (f64, f64), t: f64) -> f32 {
    let share = ((t - span.0) / (span.1 - span.0)).clamp(0.0, 1.0);
    track.width().mul_add(share as f32, track.left())
}

fn bar(
    painter: &egui::Painter,
    (rect, track): (Rect, Rect),
    total: f64,
    span: (f64, f64),
    (start, end): (f64, f64),
) {
    if span.1 - span.0 < total - 0.05 {
        let strip = Rect::from_x_y_ranges(track.x_range(), rect.top() + 5.0..=rect.top() + 8.0);
        let whole = |t: f64| scale(strip, (0.0, total), t);
        painter.rect_filled(strip, 0, colour::BG_INSET);
        let shown = Rect::from_x_y_ranges(whole(span.0)..=whole(span.1), strip.y_range());
        painter.rect_filled(shown, 0, colour::TEXT_FAINT);
        let kept = Rect::from_x_y_ranges(
            whole(start)..=whole(end).max(whole(start) + 1.0),
            strip.y_range(),
        );
        painter.rect_filled(kept, 0, colour::ENEMY);
    }
    painter.rect_filled(track, 0, colour::BG_INSET);
    let kept = Rect::from_x_y_ranges(
        scale(track, span, start)..=scale(track, span, end),
        track.y_range(),
    );
    painter.rect_filled(kept, 0, colour::ENEMY.gamma_multiply(0.7));
    for at in [kept.left(), kept.right()] {
        let handle =
            Rect::from_center_size(pos2(at, track.center().y), vec2(4.0, track.height() + 10.0));
        painter.rect_filled(handle, 0, colour::TEXT_STRONG);
    }
    // Rounded like the backend's, since 128.3 less 38.3 comes to a hair over 90.
    let length = ((end - start) * 1000.0).round() / 1000.0;
    let (said, tint) = if length > LONGEST {
        (
            format!(
                "Keeps {}, over the {} limit",
                super::clip::clock(length),
                super::clip::clock(LONGEST)
            ),
            colour::WARN,
        )
    } else {
        (format!("Keeps {length:.1} seconds"), colour::TEXT_DIM)
    };
    let y = track.bottom() + 14.0;
    let font = crate::board::paint::label();
    for (x, align, text, tint) in [
        (
            track.left(),
            Align2::LEFT_CENTER,
            super::clip::clock(span.0),
            colour::TEXT_FAINT,
        ),
        (track.center().x, Align2::CENTER_CENTER, said, tint),
        (
            track.right(),
            Align2::RIGHT_CENTER,
            super::clip::clock(span.1),
            colour::TEXT_FAINT,
        ),
    ] {
        let _drawn = caps_text(painter, pos2(x, y), align, &text, font.clone(), tint);
    }
}

fn caption(ui: &mut Ui, text: &str) {
    let font = crate::board::paint::label();
    let wide = overseer_ui::text::caps_width(ui.painter(), text, font.clone());
    let (rect, _response) = ui.allocate_exact_size(vec2(wide, 24.0), Sense::hover());
    let _drawn = caps_text(
        ui.painter(),
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        colour::TEXT_FAINT,
    );
}

#[cfg(test)]
mod tests {
    use egui_kittest::kittest::Queryable as _;

    #[test]
    fn a_trim_handle_keeps_its_distance_from_the_pointer() {
        let mut draft = super::Draft::new("Ascent", None);
        draft.measure.length = Some(60.0);
        "0:20".clone_into(&mut draft.from);
        "0:40".clone_into(&mut draft.to);
        let mut shot = egui_kittest::Harness::builder().build_ui_state(
            |ui, (ready, draft): &mut (bool, super::Draft)| {
                if *ready {
                    super::trim(ui, draft, None);
                }
            },
            (false, draft),
        );
        overseer_ui::fonts::install_fonts(&shot.ctx);
        shot.state_mut().0 = true;
        shot.run();
        for (name, beside) in [
            ("Clip start, in seconds", 2.0),
            ("Clip end, in seconds", -2.0),
        ] {
            let grip = shot.get_by_label(name).rect();
            let edge = if beside > 0.0 {
                grip.left()
            } else {
                grip.right()
            };
            let at = egui::pos2(edge + beside, grip.center().y);
            shot.hover_at(at);
            shot.run();
            shot.drag_at(at);
            shot.run();
            shot.drop_at(at);
            shot.run();
        }
        let (_, draft) = shot.state();
        assert_eq!((draft.from.as_str(), draft.to.as_str()), ("0:20", "0:40"));

        let at = shot.get_by_label("Clip start, in seconds").rect().center();
        shot.drag_at(at);
        shot.run();
        shot.hover_at(at + egui::vec2(-60.0, 0.0));
        shot.run();
        shot.drop_at(at + egui::vec2(-60.0, 0.0));
        shot.run();
        assert_ne!(shot.state().1.from, "0:20", "the handle no longer moves");
    }

    #[test]
    fn ready_to_save_is_bold_and_centered_with_no_secondary_line() {
        let mut draft = super::Draft::new("Ascent", Some("Viper"));
        draft.lineup.title = "B Main".to_owned();
        draft.lineup.stand = Some([0.3, 0.7]);
        draft.lineup.land = Some([0.6, 0.2]);
        let mut view = super::View {
            map: Some("Ascent".to_owned()),
            mode: super::Mode::Edit(Box::new(draft)),
            ..super::View::default()
        };
        let atlas = overseer_core::Atlas::default();
        let ctx = egui::Context::default();
        overseer_ui::fonts::install_fonts(&ctx);
        ctx.set_style_of(egui::Theme::Dark, overseer_ui::style());
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(380.0, 400.0),
            )),
            ..egui::RawInput::default()
        };
        let mut drawn = egui::FullOutput::default();
        for _ in 0..2 {
            drawn = ctx.run_ui(input.clone(), |ui| {
                let _asked = super::super::side::show(ui, &atlas, &mut view);
            });
            drawn.textures_delta.clear();
        }
        let mut save_rect = None;
        let mut ready_rect = None;
        let mut ready_face = None;
        let mut line_ys = Vec::new();
        for clipped in &drawn.shapes {
            match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "SAVE LINEUP" => {
                    save_rect = Some(egui::Rect::from_min_size(text.pos, text.galley.size()));
                }
                egui::Shape::Text(text) if text.galley.text() == "Ready to save." => {
                    ready_rect = Some(egui::Rect::from_min_size(text.pos, text.galley.size()));
                    ready_face = text
                        .galley
                        .job
                        .sections
                        .first()
                        .map(|s| s.format.font_id.family.clone());
                }
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == overseer_ui::colour::LINE
                        && (points[0].y - points[1].y).abs() < 0.5
                        && points[0].y > 300.0 =>
                {
                    line_ys.push(points[0].y);
                }
                _ => {}
            }
        }
        let save = save_rect.expect("Save Lineup label was not drawn");
        let ready = ready_rect.expect("Ready to save label was not drawn");
        assert_eq!(
            ready_face,
            Some(overseer_ui::fonts::Face::Bold.at(11.0).family)
        );
        let button_bottom = save.center().y + 12.0;
        let button_top = save.center().y - 12.0;
        let box_bottom = 400.0;
        let above = ready.top() - button_bottom;
        let below = box_bottom - ready.bottom();
        assert!(
            (above - below).abs() <= 1.0,
            "Ready to save is not vertically centered: above={above:.2}, below={below:.2}"
        );
        assert!(
            !line_ys.iter().any(|&y| (y - button_top).abs() < 2.0),
            "secondary line across button tops still drawn at {line_ys:?} (button_top={button_top:.1})"
        );
    }
}
