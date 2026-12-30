use std::path::PathBuf;

use egui::{Align2, Color32, Panel, Rect, ScrollArea, Sense, Ui, pos2, vec2};
use overseer_core::{Atlas, Lineup};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{colour, motion, size, space};

use super::clip::length;
use super::draft::Draft;
use super::export::Export;
use super::request::Request;
use super::{FoundImports, Mode, View, form, pictures, player, sketch};
use crate::controls::{self, Tone};

const ROW: f32 = 46.0;

const BELOW: f32 = 96.0;

const PINNED_FROM: f32 = 500.0;

pub(super) fn show(ui: &mut Ui, atlas: &Atlas, view: &mut View) -> Option<Request> {
    let mut asked = None;
    if matches!(view.mode, Mode::Edit(_)) {
        Panel::bottom("lineup-footer")
            .frame(
                egui::Frame::NONE
                    .fill(colour::BG_RAISED)
                    .inner_margin(egui::Margin {
                        left: space::XL as i8,
                        right: space::XL as i8,
                        top: space::LG as i8,
                        bottom: space::MD as i8,
                    }),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
                asked = form::footer(ui, view);
            });
    }
    let pinned = matches!(view.mode, Mode::Browse)
        && clip_shown(atlas, view)
        && ui.available_height() >= PINNED_FROM;
    // The form says it in its footer, which is always in sight too.
    if !pinned && !matches!(view.mode, Mode::Edit(_)) && view.said.is_some() {
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(space::XL as i8, 0))
            .show(ui, |ui| said(ui, view));
    }
    let mut body = |ui: &mut Ui| {
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(space::XL as i8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
                let doing = match view.mode {
                    Mode::Browse => "browse",
                    Mode::Edit(_) => "edit",
                    Mode::Draw(_) => "draw",
                };
                let form = match &view.mode {
                    Mode::Edit(draft) => draft.form,
                    Mode::Browse | Mode::Draw(_) => 0,
                };
                let id = egui::Id::new(("lineups-side", doing, view.map.clone()));
                let wanted = motion::arrive(ui, id, 0.0, |ui| match view.mode {
                    Mode::Browse => browse(ui, atlas, view, pinned),
                    // An id of its own, or a new form's text boxes would undo
                    // into what was typed in the last one.
                    Mode::Edit(_) => {
                        ui.push_id(("lineup-form", form), |ui| form::body(ui, atlas, view))
                            .inner
                    }
                    Mode::Draw(_) => {
                        sketch::show(ui, atlas, view);
                        None
                    }
                });
                // A press in the footer goes first, since the form asks for
                // a video's length or its copy again by itself.
                asked = asked.or(wanted);
                if pinned {
                    said(ui, view);
                }
            });
    };
    if pinned {
        body(ui);
    } else {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, body);
    }
    asked
}

pub(super) fn title(ui: &mut Ui, text: &str, under: &str) {
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let _title = caps_text(
        ui.painter(),
        pos2(rect.left(), rect.top() + 14.0),
        Align2::LEFT_CENTER,
        text,
        Face::Heavy.at(22.0),
        colour::TEXT_STRONG,
    );
    let _under = caps_text(
        ui.painter(),
        pos2(rect.left() + 1.0, rect.top() + 36.0),
        Align2::LEFT_CENTER,
        under,
        Face::Display.at(size::MICRO),
        colour::TEXT_DIM,
    );
}

pub(super) fn words(ui: &mut Ui, text: &str, tint: Color32) {
    let galley = overseer_ui::text::prose(
        ui.painter(),
        text,
        Face::Body.at(size::MICRO + 1.0),
        tint,
        ui.available_width(),
    );
    let (rect, _response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, tint);
}

pub(super) fn notice(ui: &mut Ui, text: &str, tint: Color32) {
    let galley = ui.painter().layout(
        text.to_owned(),
        Face::Bold.at(size::MICRO + 1.0),
        tint,
        ui.available_width(),
    );
    let (rect, _response) = ui.allocate_exact_size(
        vec2(ui.available_width(), galley.size().y + 4.0),
        Sense::hover(),
    );
    ui.painter().galley(rect.min + vec2(0.0, 2.0), galley, tint);
}

fn said(ui: &mut Ui, view: &View) {
    let Some((text, failed)) = &view.said else {
        return;
    };
    ui.add_space(space::MD);
    notice(ui, text, if *failed { colour::BAD } else { colour::ALLY });
}

fn clip_shown(atlas: &Atlas, view: &View) -> bool {
    atlas.lineups.iter().any(|l| {
        l.id.is_some() && l.id == view.selected && l.clip.as_ref().is_some_and(|c| c.file.is_some())
    })
}

fn browse(ui: &mut Ui, atlas: &Atlas, view: &mut View, pinned: bool) -> Option<Request> {
    let map = view.map.clone().unwrap_or_default();
    let here: Vec<&Lineup> = atlas.lineups.iter().filter(|l| l.map == map).collect();
    let count = match here.len() {
        0 => "No lineups yet".to_owned(),
        1 => "1 lineup".to_owned(),
        n => format!("{n} lineups"),
    };
    title(ui, &map, &count);
    let shared = ui
        .horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let wide = gap.mul_add(-2.0, ui.available_width()) / 3.0;
            if controls::button_wide(ui, "Add Lineup", (Tone::Primary, true), wide).clicked() {
                view.mode = Mode::Edit(Box::new(view.draft()));
                view.said = None;
                view.found_imports = FoundImports::None;
            }
            draw_menu(ui, atlas, view, wide);
            exports(ui, view, wide)
        })
        .inner;
    if !matches!(view.mode, Mode::Browse) {
        return shared;
    }
    let shared = shared.or_else(|| archive_buttons(ui, atlas, view));
    let shared = shared.or_else(|| found_imports(ui, view));
    if here.is_empty() {
        ui.add_space(space::MD);
        for step in [
            "1. Press Add Lineup.",
            "2. Drag on the map from where you stand to where it lands.",
            "3. Pick the agent and the ability, like Brimstone's Incendiary.",
            "4. Add a clip of the throw if you like, then save.",
        ] {
            words(ui, step, colour::TEXT_DIM);
        }
        return shared;
    }
    let shown = view.shown(atlas);
    if !shown
        .iter()
        .any(|l| l.id.is_some() && l.id == view.selected)
    {
        view.selected = None;
    }
    let hint = if shown.is_empty() {
        "No lineup matches the filter"
    } else {
        "Pick a lineup, here or on the map"
    };
    picker(ui, atlas, (&here, hint), view);
    let picked = atlas
        .lineups
        .iter()
        .find(|l| l.id.is_some() && l.id == view.selected && l.map == map);
    let Some(picked) = picked else {
        return shared;
    };
    let id = egui::Id::new(("lineup-details", picked.id.clone()));
    let marked = view.marked(atlas, picked);
    motion::arrive(ui, id, 0.0, |ui| {
        details(ui, picked, view, (marked, pinned))
    })
    .or(shared)
}

/// Why the map can't be drawn on now, when it can't. Drawing saves every
/// shape on it, so one that isn't here would be lost.
fn no_drawing(atlas: &Atlas, view: &View) -> Option<String> {
    if !view.fresh {
        return Some(
            if view.list_again.is_some() {
                "Your drawings didn't load. Overseer asks for them again in a few seconds."
            } else {
                "Your drawings are still loading."
            }
            .to_owned(),
        );
    }
    let map = view.map.as_ref().filter(|m| atlas.unread.contains(*m))?;
    Some(format!(
        "Overseer can't read all of lineups/{}/drawing.json, and drawing here would lose what's in it. Close any program that has it open, or fix the file if you edited it, then open Lineups again.",
        map.to_lowercase()
    ))
}

fn archive_buttons(ui: &mut Ui, atlas: &Atlas, view: &mut View) -> Option<Request> {
    let busy = view.pending.is_some();
    let has_any =
        !atlas.lineups.is_empty() || atlas.drawings.values().any(|shapes| !shapes.is_empty());
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let wide = (ui.available_width() - gap) / 2.0;
        let asked = controls::button_wide(ui, "Import", (Tone::Plain, !busy), wide)
            .on_hover_text("Find new lineup zips automatically, or pick a zip file")
            .clicked()
            .then(|| {
                view.said = None;
                view.found_imports = FoundImports::None;
                Request::FindImport
            });
        if controls::button_wide(ui, "Export", (Tone::Plain, !busy && has_any), wide)
            .on_hover_text("Export all lineups, clips, pictures, and drawings to a zip file")
            .clicked()
        {
            view.said = None;
            let ctx = ui.ctx().clone();
            overseer_native::save_lineup_zip(
                "valorant-overseer-lineups.zip".to_owned(),
                move || {
                    ctx.request_repaint();
                },
            );
        }
        asked
    })
    .inner
}

fn describe_candidate(candidate: &super::FoundArchive) -> String {
    let mut parts = Vec::new();
    if candidate.new_lineups > 0 {
        let word = if candidate.new_lineups == 1 {
            "new lineup"
        } else {
            "new lineups"
        };
        parts.push(format!("{} {word}", candidate.new_lineups));
    }
    if candidate.new_media > 0 {
        parts.push(format!("{} with new media", candidate.new_media));
    }
    if candidate.new_drawings > 0 {
        let word = if candidate.new_drawings == 1 {
            "new drawing"
        } else {
            "new drawings"
        };
        parts.push(format!("{} {word}", candidate.new_drawings));
    }
    let summary = parts.join(", ");
    if candidate.maps.is_empty() {
        format!("{} ({summary})", candidate.location)
    } else {
        format!(
            "{} · {summary} ({})",
            candidate.location,
            candidate.maps.join(", ")
        )
    }
}

fn found_imports(ui: &mut Ui, view: &mut View) -> Option<Request> {
    let FoundImports::List(list) = &view.found_imports else {
        return None;
    };
    let list = list.clone();
    let busy = view.pending.is_some();
    let mut chosen: Option<PathBuf> = None;
    let mut browse = false;
    let mut close = false;
    ui.add_space(space::SM);
    egui::Frame::NONE
        .fill(colour::BG_INSET)
        .stroke(egui::Stroke::new(1.0, colour::LINE))
        .inner_margin(egui::Margin::same(space::MD as i8))
        .show(ui, |ui| {
            let heading = if list.len() == 1 {
                "Found a new lineup zip"
            } else {
                "Found new lineup zips"
            };
            notice(ui, heading, colour::ALLY);
            for item in &list {
                ui.push_id(&item.path, |ui| {
                    ui.add_space(space::SM);
                    words(ui, &item.name, colour::TEXT_STRONG);
                    words(ui, &describe_candidate(item), colour::TEXT_DIM);
                    if controls::button(ui, "Import This", Tone::Primary, !busy).clicked() {
                        chosen = Some(PathBuf::from(&item.path));
                    }
                });
            }
            ui.add_space(space::MD);
            ui.horizontal(|ui| {
                if controls::button(ui, "Choose File", Tone::Plain, !busy).clicked() {
                    browse = true;
                }
                if controls::button(ui, "Cancel", Tone::Plain, true).clicked() {
                    close = true;
                }
            });
        });
    if let Some(path) = chosen {
        view.found_imports = FoundImports::None;
        view.import_zip = Some(path);
        return Some(Request::ImportZip);
    }
    if browse {
        view.found_imports = FoundImports::Browse;
    } else if close {
        view.found_imports = FoundImports::None;
    }
    None
}

fn draw_menu(ui: &mut Ui, atlas: &Atlas, view: &mut View, wide: f32) {
    let button = controls::button_wide(ui, "Draw", (Tone::Plain, true), wide);
    let _menu = egui::Popup::menu(&button)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(4.0)
        .frame(controls::menu_card())
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(why) = no_drawing(atlas, view) {
                ui.set_max_width(180.0);
                words(ui, &why, colour::TEXT_DIM);
            } else if controls::menu_row(ui, "Draw on the Map", false, 150.0).clicked() {
                view.mode = Mode::Draw(Box::new(view.sketch(atlas)));
                view.said = None;
                ui.close();
            }
            if controls::menu_row(ui, "Sandbox", false, 150.0).clicked() {
                view.mode = Mode::Draw(Box::new(view.sandbox(atlas)));
                view.said = None;
                ui.close();
            }
        });
}

fn exports(ui: &mut Ui, view: &mut View, wide: f32) -> Option<Request> {
    let busy = view.export.is_some();
    let mut asked = None;
    let button = controls::button_wide(ui, "Share", (Tone::Plain, !busy), wide);
    let _menu = egui::Popup::menu(&button)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(4.0)
        .frame(controls::menu_card())
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if controls::menu_row(ui, "Save Picture", false, 150.0).clicked() {
                view.export = Some(Export::Save);
                view.said = None;
                ui.close();
            }
            if controls::menu_row(ui, "Copy Picture", false, 150.0).clicked() {
                view.export = Some(Export::Copy);
                view.said = None;
                ui.close();
            }
            if controls::menu_row(ui, "Copy Map Code", false, 150.0).clicked() {
                asked = Some(Request::ShareMap);
                ui.close();
            }
            if controls::menu_row(ui, "Paste a Code", false, 150.0).clicked() {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                view.pasting = Some(ui.ctx().cumulative_pass_nr());
                view.said = None;
                ui.close();
            }
            if let Some(folder) = view.saved_to.as_ref()
                && controls::menu_row(ui, "Open Folder", false, 150.0).clicked()
            {
                crate::open_folder(folder);
                ui.close();
            }
        });
    asked
}

fn ordering(ui: &mut Ui, view: &mut View) {
    ui.horizontal(|ui| {
        let label = view.order.label();
        let wide = ui.available_width() - controls::chip_width(ui, label) - space::SM;
        let _typed = controls::field(ui, &mut view.looking_for, "Filter", wide);
        if controls::chip(ui, label, false).clicked() {
            view.order = view.order.next();
        }
    });
}

fn picker(ui: &mut Ui, atlas: &Atlas, (here, hint): (&[&Lineup], &str), view: &mut View) {
    ui.add_space(space::SM);
    if clip_shown(atlas, view) {
        chooser(ui, &view.shown(atlas), view);
        return;
    }
    filter(ui, here, view);
    if here.len() > 1 || !view.looking_for.trim().is_empty() {
        ordering(ui, view);
    }
    let list = view.shown(atlas);
    if view.selected.is_none() {
        words(ui, hint, colour::TEXT_DIM);
    }
    let main = view.main.clone();
    let room = if view.selected.is_some() {
        ui.clip_rect().height() * 0.35
    } else {
        f32::INFINITY
    };
    ScrollArea::vertical()
        .id_salt("lineup-list")
        .max_height(room)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for lineup in list {
                let on = lineup.id.is_some() && lineup.id == view.selected;
                let marked = view.marked(atlas, lineup);
                if row(ui, atlas, lineup, (on, main.as_deref(), marked)).clicked() {
                    view.selected = if on { None } else { lineup.id.clone() };
                    view.confirm = None;
                }
            }
        });
}

fn chooser(ui: &mut Ui, list: &[&Lineup], view: &mut View) {
    controls::heading(ui, "Lineup");
    let wide = ui.available_width();
    let label = list
        .iter()
        .find(|l| l.id.is_some() && l.id == view.selected)
        .map_or("Pick a Lineup", |l| l.title.as_str());
    let button = controls::select(ui, label, wide);
    let _menu = egui::Popup::menu(&button)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(4.0)
        .frame(controls::menu_card())
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if controls::menu_row(ui, "Show All Lineups", false, wide).clicked() {
                view.selected = None;
                view.confirm = None;
                ui.close();
            }
            ScrollArea::vertical()
                .max_height(ui.ctx().content_rect().height() * 0.5)
                .show(ui, |ui| {
                    for lineup in list {
                        let on = lineup.id.is_some() && lineup.id == view.selected;
                        if controls::menu_row(ui, &lineup.title, on, wide).clicked() {
                            view.selected.clone_from(&lineup.id);
                            view.confirm = None;
                            ui.close();
                        }
                    }
                });
        });
}

fn filter(ui: &mut Ui, here: &[&Lineup], view: &mut View) {
    let mut agents: Vec<&str> = here.iter().map(|l| l.agent.as_str()).collect();
    agents.sort_unstable();
    agents.dedup();
    if view.agent.as_deref().is_some_and(|a| !agents.contains(&a)) {
        view.agent = None;
    }
    if agents.len() < 2 {
        return;
    }
    controls::heading(ui, "Agent");
    ui.horizontal_wrapped(|ui| {
        if controls::chip(ui, "All", view.agent.is_none()).clicked() {
            view.agent = None;
        }
        for agent in agents {
            if controls::chip(ui, agent, view.agent.as_deref() == Some(agent)).clicked() {
                view.agent = Some(agent.to_owned());
            }
        }
    });
}

fn row(
    ui: &mut Ui,
    atlas: &Atlas,
    lineup: &Lineup,
    (picked, main, marked): (bool, Option<&str>, bool),
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            picked,
            &lineup.title,
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if picked {
        painter.rect_filled(rect, 0, colour::BG_SELECTED);
    } else if response.hovered() {
        painter.rect_filled(rect, 0, colour::BG_HOVER);
    }
    let rail = if lineup.side.as_deref() == Some("defense") {
        colour::INFO
    } else {
        colour::ENEMY
    };
    painter.rect_filled(Rect::from_min_size(rect.min, vec2(3.0, ROW)), 0, rail);
    let portrait = Rect::from_min_size(rect.min + vec2(8.0, 5.0), vec2(36.0, 36.0));
    super::faces::portrait(painter, portrait, lineup, 1.0, main);
    if marked {
        super::plan::pins::badge(painter, portrait.right_top() + vec2(-2.0, 2.0));
    }
    let text_at = portrait.right() + space::LG;
    let font = Face::Display.at(size::TITLE);
    let _title = overseer_ui::text::typed_text(
        painter,
        pos2(text_at, rect.top() + 16.0),
        Align2::LEFT_CENTER,
        &crate::board::fit(
            painter,
            &lineup.title,
            &font,
            rect.right() - text_at - space::MD,
        ),
        font.clone(),
        colour::TEXT_STRONG,
    );
    let _about = caps_text(
        painter,
        pos2(text_at, rect.top() + 33.0),
        Align2::LEFT_CENTER,
        &about(atlas, lineup),
        Face::Display.at(size::MICRO),
        colour::TEXT_DIM,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Asks for a wider panel when the picked lineup's clip, `clip` times as
/// wide as it is tall or 0 with none, or one of its pictures is wider than it
/// is tall and the panel is too narrow to show it at its tallest. Once a pick.
fn make_room(ui: &Ui, lineup: &Lineup, view: &mut View, clip: f32) {
    if view.widened == lineup.id {
        return;
    }
    view.widened.clone_from(&lineup.id);
    let tall = ui.ctx().content_rect().height();
    let pictures = lineup
        .images
        .iter()
        .filter_map(|p| pictures::aspect(ui.ctx(), p))
        .fold(0.0, f32::max)
        * tall
        * pictures::TALLEST;
    let clip = clip * tall * view.prefs.size;
    let more = pictures.max(clip) - ui.available_width();
    view.widen = (more > 1.0).then_some(more);
}

pub(super) fn about(atlas: &Atlas, lineup: &Lineup) -> String {
    let mut parts = Vec::new();
    if let Some(name) = lineup.ability.as_deref() {
        let key = super::faces::ability(atlas, &lineup.agent, name).map(|(_, a)| a.key.clone());
        parts.push(key.map_or_else(|| name.to_owned(), |k| format!("{k} {name}")));
    }
    match lineup.side.as_deref() {
        Some("attack") => parts.push("Attacking".to_owned()),
        Some("defense") => parts.push("Defending".to_owned()),
        _ => {}
    }
    if let Some(site) = lineup.site.as_deref() {
        parts.push(format!("{site} Site"));
    }
    parts.join("  \u{b7}  ")
}

fn delete(ui: &mut Ui, view: &mut View, busy: bool) -> bool {
    let armed = controls::is_armed(ui.ctx(), &mut view.confirm);
    let label = if armed {
        "Click Again to Delete"
    } else {
        "Delete"
    };
    controls::button(ui, label, Tone::Danger, !busy).clicked()
        && controls::pressed_twice(ui.ctx(), &mut view.confirm)
}

fn details(
    ui: &mut Ui,
    lineup: &Lineup,
    view: &mut View,
    (marked, pinned): (bool, bool),
) -> Option<Request> {
    let busy = view.pending.is_some();
    let mut asked = None;
    ui.add_space(space::SM);
    ui.horizontal_wrapped(|ui| {
        if controls::button(ui, "Edit", Tone::Plain, !busy && view.fresh).clicked() {
            view.mode = Mode::Edit(Box::new(Draft::of(lineup)));
            view.said = None;
        }
        if controls::button(ui, "Copy Code", Tone::Plain, !busy).clicked() {
            asked = Some(Request::Share);
        }
        if delete(ui, view, busy) {
            asked = Some(Request::Delete);
        }
    });
    if !view.fresh {
        let why = "You can edit it once your lineups have loaded.";
        words(ui, why, colour::TEXT_FAINT);
    }
    ui.add_space(space::SM);
    if marked && still_lands(ui, lineup, busy) {
        asked = Some(Request::Confirm);
    }
    let clip = lineup.clip.as_ref();
    // The cut clip already has its volume in it, so it plays as it is.
    // Windows won't let the backend replace or delete a file a player has
    // open, so the clip stays off while it is cut again or thrown away.
    let saving = view
        .saving
        .as_ref()
        .filter(|d| d.id() == lineup.id.as_ref());
    let deleting = view.deleting.is_some() && view.deleting == lineup.id;
    let file = clip
        .and_then(|c| c.file.as_deref())
        .filter(|_| saving.is_none() && !deleting);
    let queued = lineup
        .id
        .as_ref()
        .is_some_and(|id| view.cutting.contains(id));
    let coming = (queued || saving.is_some_and(|d| d.cuts_anew(lineup))) && !deleting;
    let idle = !coming && saving.is_none();
    let runs = clip.and_then(length).unwrap_or(form::LONGEST);
    let mut shape = idle.then_some(0.0);
    if let Some(file) = file {
        let under = has_content(lineup);
        let tall = ui.ctx().content_rect().height();
        let room = if !pinned {
            0.0
        } else if under {
            view.prefs
                .size
                .mul_add(tall, BELOW - ui.available_height())
                .max(0.0)
        } else {
            let notice = if view.said.is_some() { space::XXL } else { 0.0 };
            view.prefs
                .size
                .mul_add(tall, space::SM + notice - ui.available_height())
        };
        let player = player::of(&mut view.player, file, 0.0, view.prefs);
        player.show(ui, (0.0, runs), 100.0, room);
        shape = player.shape();
        ui.add_space(space::SM);
    } else if coming {
        on_its_way(ui);
        ui.add_space(space::SM);
    }
    let quiet = file.is_none() && idle;
    if pinned {
        // Only what is under the clip scrolls, so the clip never moves.
        // Windows' engine draws it from another process a frame behind, and a
        // clip that scrolled would trail its box and show the black behind it.
        // The line saying what the last request came to goes under all this.
        let notice_room = if view.said.is_some() { space::XXL } else { 0.0 };
        ScrollArea::vertical()
            .id_salt("lineup-under-clip")
            .max_height((ui.available_height() - notice_room).max(0.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                under_clip(ui, lineup, view, shape, (deleting, quiet));
            });
    } else {
        under_clip(ui, lineup, view, shape, (deleting, quiet));
    }
    asked
}

fn under_clip(
    ui: &mut Ui,
    lineup: &Lineup,
    view: &mut View,
    shape: Option<f32>,
    (deleting, quiet): (bool, bool),
) {
    if let Some(shape) = shape {
        make_room(ui, lineup, view, shape);
    }
    if let Some(at) = pictures::column(ui, &lineup.images) {
        view.viewing = Some((lineup.images.clone(), at));
    }
    if let Some(notes) = lineup.notes.as_deref() {
        words(ui, notes, colour::TEXT);
    }
    if let Some(description) = lineup.description.as_deref() {
        words(ui, description, colour::TEXT_DIM);
    }
    let clip = lineup.clip.as_ref();
    if deleting {
        words(ui, "Deleting the lineup.", colour::TEXT_DIM);
    } else if let Some(why) = clip.and_then(|c| c.failed.as_deref()) {
        let said =
            format!("The clip couldn't be cut. {why} Edit the lineup and save it to try again.");
        notice(ui, &said, colour::WARN);
    } else if quiet {
        if clip.is_some_and(|c| c.source.is_some()) {
            words(
                ui,
                "The clip isn't cut yet. Edit the lineup and save it to cut it.",
                colour::TEXT_DIM,
            );
        } else if !has_content(lineup) {
            words(ui, "No clip yet. Edit it to add one.", colour::TEXT_DIM);
        }
    }
}

fn has_content(lineup: &Lineup) -> bool {
    let said = |text: &Option<String>| text.as_deref().is_some_and(|t| !t.trim().is_empty());
    !lineup.images.is_empty() || said(&lineup.notes) || said(&lineup.description)
}

fn still_lands(ui: &mut Ui, lineup: &Lineup, busy: bool) -> bool {
    let said = format!(
        "Saved before {} changed in a game update. Check it still lands where it should, then confirm it.",
        lineup.map
    );
    notice(ui, &said, colour::WARN);
    let confirmed = controls::button(ui, "Confirm", Tone::Plain, !busy).clicked();
    ui.add_space(space::SM);
    confirmed
}

fn on_its_way(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _response) =
        ui.allocate_exact_size(vec2(width, (width * 9.0 / 16.0).min(220.0)), Sense::hover());
    ui.painter().rect_filled(rect, 0, Color32::BLACK);
    let spinner = Rect::from_center_size(rect.center() - vec2(0.0, 14.0), vec2(28.0, 28.0));
    if motion::is_still(ui.ctx()) {
        ui.painter()
            .circle_stroke(spinner.center(), 10.0, (2.0, colour::TEXT_DIM));
    } else {
        egui::Spinner::new()
            .color(colour::TEXT_DIM)
            .paint_at(ui, spinner);
    }
    let mut job = egui::text::LayoutJob::simple(
        "Cutting the clip. It plays here once it's ready.".to_owned(),
        Face::Body.at(size::MICRO + 1.0),
        colour::TEXT_DIM,
        rect.shrink(space::MD).width(),
    );
    job.halign = egui::Align::Center;
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        pos2(rect.center().x, spinner.bottom() + space::SM),
        galley,
        colour::TEXT_DIM,
    );
}

#[cfg(test)]
mod tests {
    use overseer_core::Lineup;

    #[test]
    fn no_clip_hint_hides_when_lineup_has_text_or_images() {
        let shown_hint = |lineup: &Lineup| {
            let mut view = super::View::default();
            let ctx = egui::Context::default();
            overseer_ui::fonts::install_fonts(&ctx);
            let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::under_clip(ui, lineup, &mut view, None, (false, true));
            });
            drawn.textures_delta.clear();
            drawn.shapes.iter().any(|s| {
                matches!(
                    &s.shape,
                    egui::Shape::Text(t) if t.galley.text() == "No clip yet. Edit it to add one."
                )
            })
        };
        let bare = Lineup::default();
        assert!(shown_hint(&bare));
        assert!(!shown_hint(&Lineup {
            notes: Some("Jump throw".to_owned()),
            ..Lineup::default()
        }));
        assert!(!shown_hint(&Lineup {
            description: Some("Aim at the corner.".to_owned()),
            ..Lineup::default()
        }));
        assert!(!shown_hint(&Lineup {
            images: vec!["shot.png".to_owned()],
            ..Lineup::default()
        }));
    }
}
