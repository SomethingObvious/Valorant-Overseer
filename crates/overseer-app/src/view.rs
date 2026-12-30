use std::os::windows::process::CommandExt as _;

use egui::{Align2, Panel, Rect, ScrollArea, Sense, Ui, pos2, vec2};

use crate::app;
use crate::board::grid::{Column, Grid};
use crate::board::{self, COLUMNS, paint};
use crate::controls;
use crate::hotkey;
use crate::lineups::{COLOURS, SIZES, SPEEDS, speed_name, swatch};
use crate::offline::{Look, Offline};
use crate::overlay::Corner;
#[cfg(test)]
use crate::panel;
use crate::settings::{Discord, MapTurn, Quality, Settings, Showing, TeamKd};
#[cfg(test)]
use crate::sort::Sort;
#[cfg(test)]
use egui::CentralPanel;
#[cfg(test)]
use overseer_core::Board;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_at, caps_text, caps_width};
use overseer_ui::{colour, size, space};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Trouble<'a> {
    pub(crate) hotkey: Option<&'a str>,
    pub(crate) tray: Option<&'a str>,
}

/// The width with room for the list of sections beside the settings.
const LISTED: f32 = 800.0;
const LIST: f32 = 176.0;

pub(crate) fn settings(
    ui: &mut Ui,
    settings: &mut Settings,
    (quality, why, machine): (Quality, Option<&str>, &crate::machine::Machine),
    (trouble, root, offline): (Trouble<'_>, &std::path::Path, &mut Offline),
) -> bool {
    let mut changed = false;
    let still = quality == Quality::Efficient;
    let window = ui.available_width();
    let listed = window >= LISTED;
    let open = open_section(ui.ctx());
    if listed {
        Panel::left("settings-list")
            .exact_size(LIST)
            .resizable(false)
            .frame(egui::Frame::NONE.fill(colour::BG_RAISED.gamma_multiply(0.6)))
            .show(ui, list);
    }
    ScrollArea::vertical()
        .id_salt("settings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if listed {
                // The first section's own space above it would leave a gap.
                ui.add_space(space::LG - space::XXL);
            } else {
                ui.add_space(space::LG);
                title(ui, "Settings", LEAVE);
                jumps(ui);
            }
            forget_passed(ui);

            changed |= columns(ui, settings, window, still);
            changed |= tags(ui, settings, still);
            changed |= tendencies(ui, settings, still);
            changed |= layout(ui, settings, still);

            offline_chat(ui, offline, still);
            changed |= discord(ui, settings, still);
            changed |= overlay(ui, settings, trouble, still);

            changed |= clips(ui, settings, still);

            tray(ui, trouble.tray.is_some());
            changed |= your_pc(ui, settings, machine, still);
            changed |= effort(ui, settings, quality, why);
            changed |= updates(ui, settings, still);
            data(ui, root);
            uninstall(ui, root);
            ui.add_space(space::XXL);
        });
    // The list is drawn before the sections say which of them is at the top.
    if listed && open_section(ui.ctx()) != open {
        ui.ctx().request_repaint();
    }
    changed
}

const LEAVE: &str = "Press Esc or the gear to go back.";

fn layout(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    let mut changed = false;
    section(ui, "Layout", "How the main window is arranged.");
    for (name, about, on) in [
        (
            "Detail Panel",
            "Show the selected player's details on the right",
            &mut settings.panel,
        ),
        (
            "Enemies First",
            "List the enemy team above your team",
            &mut settings.enemies_first,
        ),
        (
            "Minimize in Matches",
            "Minimize this window when agent select ends, so closing a browser takes you back to the game",
            &mut settings.minimize_in_matches,
        ),
    ] {
        if switch(ui, name, about, *on, false, still) {
            *on = !*on;
            changed = true;
        }
    }
    changed
}

pub(crate) fn help(ui: &mut Ui) {
    ScrollArea::vertical()
        .id_salt("help")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(space::LG);
            title(ui, "Help", "Press Esc or ? to go back.");
            legend(ui);
            keys(ui);
            ui.add_space(space::XXL);
        });
}

fn updates(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    section(
        ui,
        "Updates",
        "Whether Overseer says when a newer version is out.",
    );
    let on = settings.updates.check_updates;
    let flipped = switch(
        ui,
        "Look for Updates",
        "Once a day, asks GitHub which version is newest. Nothing is downloaded",
        on,
        false,
        still,
    );
    if flipped {
        settings.updates.check_updates = !on;
    }
    let lit = settings.updates.update_light;
    let light = switch(
        ui,
        "Update Light",
        "A small light at the right of the key line, green when you're up to date and yellow when an update is out",
        lit,
        false,
        still,
    );
    if light {
        settings.updates.update_light = !lit;
    }
    ui.horizontal_wrapped(|ui| {
        ui.add_space(space::XL);
        if controls::button(ui, "Open Release Page", controls::Tone::Plain, true).clicked() {
            drop(overseer_native::launch(
                crate::explorer().arg(crate::update::LATEST),
            ));
        }
    });
    let have = crate::update::VERSION;
    let said = match crate::update::newer(&settings.updates, have) {
        Some(newest) => format!(
            "You have {have}, and {newest} is out. Its setup updates this install and keeps your lineups, notes, settings and region."
        ),
        None if settings.updates.newest_release.as_deref() == Some(have) => {
            format!("You have {have}, the newest.")
        }
        None => format!("You have {have}."),
    };
    note(ui, &said);
    flipped || light
}

fn offline_chat(ui: &mut Ui, offline: &mut Offline, still: bool) {
    section(
        ui,
        "Offline Chat",
        "Appear offline to your friends in Riot chat. Nothing changes in the game.",
    );
    let on = offline.on();
    let restarts = offline.restarts();
    if offline.playing {
        offline.armed = None;
    }
    let armed = controls::is_armed(ui.ctx(), &mut offline.armed);
    let about = match offline.state {
        _ if restarts && offline.playing => {
            "Finish this match first. Turning it on restarts the Riot Client and VALORANT"
        }
        _ if restarts && armed => "Press again to restart the Riot Client and VALORANT",
        None => "Overseer doesn't know yet whether the chat proxy is running",
        Some(s) if !s.running => "Restarts the Riot Client and VALORANT through Overseer",
        Some(s) if s.enabled && s.connected => match s.status {
            Look::Offline => "Your friends see you as offline",
            Look::Away => "Your friends see you as away",
            Look::Mobile => "Your friends see you as on mobile",
        },
        Some(s) if s.enabled => "On, from the moment the Riot Client signs in to chat",
        Some(_) => "Your friends see you online. Switch it back on without a restart",
    };
    let pressed = ui
        .add_enabled_ui(!(restarts && offline.playing), |ui| {
            let name = if restarts && armed {
                "Press Again to Restart"
            } else {
                "Appear Offline"
            };
            switch(ui, name, about, on, false, still)
        })
        .inner;
    if pressed {
        offline.press(ui.ctx());
    }
    if let Some(fault) = offline.fault.as_deref() {
        note(ui, fault);
    }
    if let Some(said) = offline.said.as_deref() {
        note(ui, said);
    }
}

fn discord(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    section(
        ui,
        "Discord",
        "What your Discord profile says while you play.",
    );
    let flipped = switch(
        ui,
        "Discord Status",
        "Show the mode, the map, the score and your agent on your profile, for anyone who can see it",
        settings.discord == Discord::On,
        false,
        still,
    );
    if flipped {
        settings.discord = match settings.discord {
            Discord::On => Discord::Off,
            Discord::Off => Discord::On,
        };
    }
    note(
        ui,
        "Overseer hands it to the Discord app on this PC, which needs to be open. Turning it off clears it.",
    );
    flipped
}

fn data(ui: &mut Ui, root: &std::path::Path) {
    section(
        ui,
        "Your Data",
        "Everything Overseer keeps is plain files on this PC, yours to open and change.",
    );
    ui.horizontal(|ui| {
        ui.add_space(space::XL);
        ui.horizontal_wrapped(|ui| {
            for (label, folder) in [
                ("Settings and Notes", root.join(".overseer")),
                ("Lineups", root.join("lineups")),
                ("Match History", root.join("backend").join("data")),
                ("App Folder", root.to_path_buf()),
            ] {
                if controls::button(ui, label, controls::Tone::Plain, true).clicked() {
                    drop(std::fs::create_dir_all(&folder));
                    crate::open_folder(&folder);
                }
            }
        });
    });
    note(
        ui,
        "Settings and Notes holds app.json, your settings, and notes.json, your notes on players. \
         Lineups has a folder per map with each lineup, its clip and its pictures. \
         Match History has your past games and who you met in them. Close Overseer before \
         changing a file, or it may write over the change when it saves.",
    );
    if twice(
        ui,
        "clear-met-armed",
        "Clear Who You've Met",
        "Click Again to Clear",
    ) {
        ui.data_mut(|d| d.insert_temp(egui::Id::new(CLEAR_MET), true));
    }
    note(
        ui,
        "Overseer keeps everyone you've played with or against, with how your games went and \
         the last one you shared, up to 50 MB. Past that, whoever you saw longest ago goes first.",
    );
}

/// What cmd runs to open the uninstaller.
// Quoted by hand, because cmd takes an ampersand in a folder's name for the
// start of another command otherwise. With /s it takes off the outer quotes.
fn uninstall_line(powershell: &std::path::Path, script: &std::path::Path) -> std::ffi::OsString {
    let mut line = std::ffi::OsString::from(r#"/d /s /c "start "Uninstall Valorant Overseer" ""#);
    line.push(powershell);
    line.push(r#"" -NoProfile -ExecutionPolicy Bypass -File ""#);
    line.push(script);
    line.push(r#""""#);
    line
}

fn uninstaller(root: &std::path::Path) -> std::path::PathBuf {
    root.join("scripts").join("uninstall.ps1")
}

pub(crate) fn open_uninstaller(root: &std::path::Path) -> bool {
    let windows = crate::windows().join("System32");
    // Through start, so the uninstaller's parent is cmd and not this window:
    // it spares its parent, which would keep overseer.exe locked.
    overseer_native::launch(std::process::Command::new(windows.join("cmd.exe")).raw_arg(
        uninstall_line(
            &windows.join(r"WindowsPowerShell\v1.0\powershell.exe"),
            &uninstaller(root),
        ),
    ))
    .is_ok()
}

fn cannot_uninstall(root: &std::path::Path) -> Option<&'static str> {
    if root.join(".git").exists() {
        Some("This is a copy of the source, so there's nothing to uninstall.")
    } else if uninstaller(root).is_file() {
        None
    } else {
        Some(
            "The uninstaller is missing from Overseer's folder. Installing Overseer again puts it back.",
        )
    }
}

fn uninstall(ui: &mut Ui, root: &std::path::Path) {
    section(ui, "Uninstall", "Take Overseer off this PC.");
    if let Some(why) = cannot_uninstall(root) {
        note(ui, why);
        return;
    }
    if twice(
        ui,
        "uninstall-armed",
        "Uninstall Overseer",
        "Click Again to Uninstall",
    ) {
        let now = ui.input(|i| i.time);
        ui.data_mut(|d| d.insert_temp(egui::Id::new(UNINSTALL), now));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
    note(
        ui,
        "Opens the uninstaller in its own window and closes Overseer. It asks whether to delete \
         your notes, lineups and match history too, and keeps them unless you say yes.",
    );
}

fn twice(ui: &mut Ui, id: &str, label: &str, again: &str) -> bool {
    let armed_at = egui::Id::new(id);
    let mut first = ui
        .data(|d| d.get_temp::<Option<controls::Armed>>(armed_at))
        .flatten();
    let armed = controls::is_armed(ui.ctx(), &mut first);
    let mut confirmed = false;
    ui.horizontal_wrapped(|ui| {
        ui.add_space(space::XL);
        let label = if armed { again } else { label };
        if controls::button(ui, label, controls::Tone::Danger, true).clicked() {
            confirmed = controls::pressed_twice(ui.ctx(), &mut first);
        }
    });
    ui.data_mut(|d| d.insert_temp(armed_at, first));
    confirmed
}

pub(crate) const CLEAR_MET: &str = "clear-met";
/// When Uninstall was confirmed, for the close it asks for.
pub(crate) const UNINSTALL: &str = "uninstall";

const MARKS: [(&str, &str); 13] = [
    (
        "Worth a Look",
        "An amber row and label. Rest on the label for the reasons.",
    ),
    (
        "Party Tab",
        "A tab down the left joins players who queued together.",
    ),
    (
        "Last 5 Games",
        "Newest at the left. A solid pip is a win, an outlined one a loss, and a grey one a draw.",
    ),
    (
        "Faint Numbers",
        "Too few games behind them to trust, like a K/D off one or two.",
    ),
    ("Peak", "Their highest rank, and the act it was in."),
    (
        "Tags",
        "Rest on a tag, like FORCES, for what it's based on.",
    ),
    (
        "Mark by Games",
        "A tick means Overseer found every recent game of theirs. A cross means some couldn't be read. Rest on either for why.",
    ),
    (
        "Blue Tag",
        "The gun an enemy will likely hold this round, in the first two rounds of each half.",
    ),
    (
        "Number Colours",
        "On the enemy's side a high K/D runs from amber to red, since it's bad news for you. On yours it runs to green.",
    ),
    (
        "Bright Level",
        "Under level 60 at a real rank, which is young for an account that has ranked.",
    ),
    (
        "Met",
        "How many times you've played with or against them before.",
    ),
    ("Folded Corner", "You wrote a note about them."),
    (
        "Side",
        "Red for Attack and blue for Defense, beside the map's name.",
    ),
];

fn legend(ui: &mut Ui) {
    section(
        ui,
        "Reading the Board",
        "What the marks on a player's row mean.",
    );
    let font = Face::Display.at(size::LABEL);
    let widest = MARKS
        .iter()
        .map(|(mark, _)| caps_width(ui.painter(), mark, font.clone()))
        .fold(0.0, f32::max);
    for (mark, what) in MARKS {
        meaning(ui, widest, (mark, what), |painter, at| {
            let _mark = caps_text(
                painter,
                at,
                Align2::LEFT_CENTER,
                mark,
                font.clone(),
                colour::TEXT,
            );
        });
    }
}

/// One mark or key drawn by `draw`, at most `widest`, and what it means beside it.
fn meaning(
    ui: &mut Ui,
    widest: f32,
    (name, what): (&str, &str),
    draw: impl FnOnce(&egui::Painter, egui::Pos2),
) {
    let at = space::XL + widest + space::LG;
    let galley = ui.painter().layout(
        what.to_owned(),
        Face::Body.at(size::LABEL + 1.0),
        colour::TEXT_FAINT,
        (ui.available_width() - at - space::XL).max(120.0),
    );
    let tall = (galley.size().y + space::MD).max(space::ROW);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{name}. {what}"))
    });
    if !ui.is_rect_visible(rect) {
        return;
    }
    draw(ui.painter(), pos2(rect.left() + space::XL, rect.center().y));
    let top = rect.center().y - galley.size().y / 2.0;
    ui.painter()
        .galley(pos2(rect.left() + at, top), galley, colour::TEXT_FAINT);
}

fn keys(ui: &mut Ui) {
    section(
        ui,
        "Keyboard Shortcuts",
        "These work while the Overseer window is in front.",
    );
    let overlay = format!(
        "Show the overlay for 15 seconds, or hide it. {} does the same in game",
        hotkey::label()
    );
    let keys = [
        (",", "Open or close settings"),
        ("h", "Open or close your match history"),
        ("l", "Open or close your lineups"),
        ("w", "Jump to the next player worth a look"),
        ("o", overlay.as_str()),
        (
            "arrows",
            "Select the previous or next player. On Lineups, pick the next lineup that way",
        ),
        ("home, end", "Select the first or last player"),
        ("n", "On the board, write a note about the selected player"),
        ("ctrl c", "On the board, copy the selected player's Riot ID"),
        (
            "?",
            "Open this list and what the marks on the board mean. F1 does the same",
        ),
        ("ctrl z", "Undo the last change in Draw"),
        ("escape", "Leave a full screen clip, or close this screen"),
        ("space", "Play or pause a lineup's clip"),
        (
            "t",
            "On the board, jump to the other team. On Lineups, show or hide every lineup's name",
        ),
        ("r", "Turn the lineup map a quarter turn"),
        ("m", "Measure on the lineup map, or put the ruler away"),
        (
            "f",
            "Show a lineup's clip full screen, or leave full screen",
        ),
        (
            "left, right",
            "Skip a clip back or on 5 seconds, in full screen or while you fill in a lineup",
        ),
    ];
    let widest = keys
        .iter()
        .map(|(key, _)| overseer_ui::widgets::keycap_width(ui.painter(), key))
        .fold(0.0, f32::max);
    for (key, what) in keys {
        meaning(ui, widest, (key, what), |painter, at| {
            let _plate = overseer_ui::widgets::keycap(painter, at, key);
        });
    }
}

fn columns(ui: &mut Ui, settings: &mut Settings, window: f32, still: bool) -> bool {
    let on = COLUMNS
        .iter()
        .filter(|c| !settings.hidden_columns.iter().any(|h| h == c.head))
        .count();
    section_with(
        ui,
        "Columns",
        &format!("{on} on"),
        "Click a stat to show or hide it. This is how a row looks with your choices.",
    );
    preview(ui, settings, window);
    let changed = if ui.available_width() < TWO_ABREAST {
        switches(ui, &COLUMNS, settings, still)
    } else {
        let (first, second) = COLUMNS.split_at(COLUMNS.len().div_ceil(2));
        let mut changed = false;
        // Scoped, so the chips under this keep their own spacing.
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.columns(2, |side| {
                if let [left, right] = side {
                    changed |= switches(left, first, settings, still);
                    changed |= switches(right, second, settings, still);
                }
            });
        });
        changed
    };
    section(
        ui,
        "Games Counted",
        "How many games each row's numbers come from, and how long they're kept.",
    );
    changed | games_read(ui, settings) | party_kept(ui, settings) | team_kd(ui, settings, still)
}

/// The columns the board drops in a window this wide.
fn dropped(settings: &Settings, window: f32) -> Vec<&'static str> {
    let panel = settings.panel && window >= app::COMPACT;
    let panel = if panel {
        app::split::panel_width(window, settings.panel_width)
    } else {
        0.0
    };
    let room = board::GUTTER.mul_add(-2.0, (window - panel).min(board::full_width()));
    Grid::new(
        room,
        board::identity(room < board::NARROW),
        &settings.hidden_columns,
    )
    .dropped
}

/// What the row under Columns says about the choices.
fn fits(dropped: &[&str], panel: bool) -> String {
    let named = match dropped {
        [] => return "Everything you chose fits at this width.".to_owned(),
        [one] => (*one).to_owned(),
        [one, two] => format!("{one} and {two}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    };
    let or = if panel {
        " or the detail panel is off"
    } else {
        ""
    };
    format!("{named} won't fit until the window is wider{or}.")
}

/// What a column of the row under Columns shows.
#[derive(Clone, Copy)]
enum Sample {
    Words(&'static str, f32, egui::Color32),
    Rank(&'static str, u32),
    Last(&'static str),
}

/// An invented player on the row under Columns.
fn sample(head: &str) -> Sample {
    let words = |text| Sample::Words(text, size::BODY + 1.0, colour::TEXT);
    match head {
        "rank" => Sample::Rank("Gold 2", 13),
        "peak" => Sample::Rank("Gold 3", 14),
        "k/d" => Sample::Words("0.94", size::DISPLAY, colour::TEXT_STRONG),
        "games" => words("20"),
        "hs" => words("17%"),
        "win" => words("48%"),
        "lvl" => words("118"),
        "met" => Sample::Words("2x", size::BODY + 1.0, colour::INFO),
        "map" => words("58%"),
        "rr" => words("12"),
        _ => Sample::Last("WLWWL"),
    }
}

const PREVIEW: f32 = 92.0;
const PIP: f32 = 7.0;
const EMBLEM: f32 = 20.0;

/// A row with the stats that are on, those the board has no room for dimmed,
/// and what that means in words.
fn preview(ui: &mut Ui, settings: &Settings, window: f32) {
    let dropped = dropped(settings, window);
    let (outer, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), PREVIEW), Sense::hover());
    let rect = outer.shrink2(vec2(space::XL, space::SM));
    let said = fits(&dropped, settings.panel && window >= app::COMPACT);
    let shown: Vec<&Column> = COLUMNS
        .iter()
        .filter(|c| !settings.hidden_columns.iter().any(|h| h == c.head))
        .collect();
    response.widget_info(|| {
        let names: Vec<&str> = shown.iter().map(|c| c.label).collect();
        let said = format!("A row shows {}", names.join(", "));
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, said)
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        painter.rect(
            rect,
            0,
            colour::VOID,
            egui::Stroke::new(1.0, colour::LINE),
            egui::StrokeKind::Inside,
        );
        let row = Rect::from_min_max(
            pos2(rect.left() + space::MD, rect.top() + space::XXL),
            rect.max - vec2(space::MD, space::MD),
        );
        painter.rect_filled(row, 0, colour::BG_RAISED);
        let face = Rect::from_min_size(row.min, vec2(row.height() * 1.8, row.height()));
        let yoru = overseer_core::Player {
            agent: Some("Yoru".to_owned()),
            ..overseer_core::Player::default()
        };
        paint::crop(&painter, &yoru, face);
        let left = face.right() + space::LG;
        for (down, text, points, tint) in [
            (-8.0, "Lessless", size::TITLE, colour::TEXT_STRONG),
            (9.0, "Yoru", size::LABEL, colour::TEXT_FAINT),
        ] {
            let at = pos2(left, row.center().y + down);
            let font = Face::Display.at(points);
            caps_at(&painter, at, Align2::LEFT_CENTER, text, font, tint);
        }
        let from = left + caps_width(&painter, "Lessless", Face::Display.at(size::TITLE));
        cells(
            &painter,
            Rect::from_min_max(pos2(from + space::LG, row.top()), row.max),
            (rect.top() + space::LG + 1.0, &shown),
            &dropped,
        );
    }
    note(ui, &said);
}

/// The stats across `area` with their names at `heads`, spread to fill it. A
/// rank loses its name before a column is left out.
fn cells(painter: &egui::Painter, area: Rect, (heads, shown): (f32, &[&Column]), dropped: &[&str]) {
    let label = |c: &Column| {
        if c.head == "last 5" {
            "Last 5"
        } else {
            c.label
        }
    };
    let font = |points: f32| Face::Number.at(points);
    let wide = |c: &Column, named: bool| {
        let value = match sample(c.head) {
            Sample::Words(text, points, _) => caps_width(painter, text, font(points)),
            Sample::Rank(name, _) if named => {
                EMBLEM + space::SM + caps_width(painter, name, font(size::BODY))
            }
            Sample::Rank(..) => EMBLEM,
            Sample::Last(form) => (PIP + 2.0) * form.len() as f32,
        };
        value.max(caps_width(painter, label(c), paint::label()))
    };
    let sum = |shown: &[&Column], named: bool| {
        shown
            .iter()
            .map(|c| wide(c, named) + space::MD)
            .sum::<f32>()
    };
    let mut shown = shown.to_vec();
    let named = sum(&shown, true) <= area.width();
    if sum(&shown, named) > area.width() {
        shown.retain(|c| !dropped.contains(&c.label));
    }
    let spare = (area.width() - sum(&shown, named)) / shown.len().max(1) as f32;
    let spare = space::MD + spare.clamp(0.0, space::XXL * 2.0);
    let mut x = area.left();
    for column in shown {
        let whole = wide(column, named);
        let middle = x + f32::midpoint(whole, spare);
        let mut painter = painter.clone();
        if dropped.contains(&column.label) {
            painter.multiply_opacity(0.35);
        }
        caps_at(
            &painter,
            pos2(middle, heads),
            Align2::CENTER_CENTER,
            label(column),
            paint::label(),
            colour::TEXT_FAINT,
        );
        let at = pos2(middle, area.center().y);
        let named = named.then_some(whole);
        value(&painter, sample(column.head), at, named);
        x += whole + spare;
    }
}

/// One stat centred on `at`. A rank has its name beside it when `named` says
/// how wide the two are together.
fn value(painter: &egui::Painter, sample: Sample, at: egui::Pos2, named: Option<f32>) {
    match sample {
        Sample::Words(text, points, tint) => {
            let font = Face::Number.at(points);
            caps_at(painter, at, Align2::CENTER_CENTER, text, font, tint);
        }
        Sample::Rank(name, tier) => {
            let left = named.map_or(at.x, |whole| at.x - (whole - EMBLEM) / 2.0);
            paint::emblem(painter, tier, pos2(left, at.y), EMBLEM, 0.0);
            if named.is_some() {
                let at = pos2(left + EMBLEM / 2.0 + space::SM, at.y);
                let font = Face::Number.at(size::BODY);
                caps_at(painter, at, Align2::LEFT_CENTER, name, font, colour::TEXT);
            }
        }
        Sample::Last(form) => {
            let form: Vec<String> = form.chars().map(String::from).collect();
            let left = at.x - (PIP + 2.0) * form.len() as f32 / 2.0;
            paint::pips(painter, &form, pos2(left, at.y), PIP, colour::ENEMY);
        }
    }
}

fn tags(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    section(
        ui,
        "Tags",
        "The short reads under each name. The arrows set which kind comes first.",
    );
    let kinds = settings.tags.kinds();
    let mut changed = false;
    for (at, &kind) in kinds.iter().enumerate() {
        let words = crate::settings::TAG_KINDS
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(&[][..], |(_, words)| *words);
        let off = settings.tags.hides_kind(kind);
        let about = kind_about(settings, words, off);
        let mut flipped = false;
        let mut moved = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(space::LG);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if mover(ui, true, at > 0, kind) {
                    moved = Some(false);
                }
                if mover(ui, false, at + 1 < kinds.len(), kind) {
                    moved = Some(true);
                }
            });
            ui.vertical(|ui| flipped = switch(ui, kind, &about, !off, false, still));
        });
        if let Some(later) = moved {
            settings.tags.shift(kind, later);
            changed = true;
        }
        if flipped {
            crate::settings::TagSettings::flip(&mut settings.tags.hidden_kinds, kind);
            changed = true;
        }
        if words.is_empty() {
            ui.add_space(space::MD);
        }
        if off || words.is_empty() {
            continue;
        }
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: (space::XL + MOVER + space::LG) as i8,
                right: space::XL as i8,
                top: 0,
                bottom: space::MD as i8,
            })
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
                    for word in words {
                        let on = !settings.tags.hides_word(word);
                        if controls::word_chip(ui, word, on)
                            .on_hover_text(if on {
                                "Shown. A click hides it."
                            } else {
                                "Hidden. A click shows it."
                            })
                            .clicked()
                        {
                            crate::settings::TagSettings::flip(&mut settings.tags.hidden, word);
                            changed = true;
                        }
                    }
                });
            });
    }
    changed
}

fn kind_about(settings: &Settings, words: &[&str], off: bool) -> String {
    if off {
        return "Hidden".to_owned();
    }
    if words.is_empty() {
        return "The first two rounds of each half".to_owned();
    }
    let shown = words
        .iter()
        .filter(|w| !settings.tags.hides_word(w))
        .count();
    format!("{shown} of {} shown", words.len())
}

fn tendencies(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    section(
        ui,
        "Tendencies",
        "Which habits and buys the player panel shows. Switch a category off, or pick individual reads.",
    );
    let mut changed = tendency_controls(ui, settings);
    for &(group, items) in &crate::settings::TENDENCY_GROUPS {
        let off = settings.tendencies.hides_group(group);
        let about = tendency_about(settings, items, off);
        if switch(ui, group, &about, !off, false, still) {
            crate::settings::TagSettings::flip(&mut settings.tendencies.hidden_groups, group);
            changed = true;
        }
        if off {
            continue;
        }
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: space::XL as i8,
                right: space::XL as i8,
                top: 0,
                bottom: space::MD as i8,
            })
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
                    for &(key, label) in items {
                        let on = !settings.tendencies.hides_item(key);
                        if controls::word_chip(ui, label, on)
                            .on_hover_text(if on {
                                "Shown. A click hides it."
                            } else {
                                "Hidden. A click shows it."
                            })
                            .clicked()
                        {
                            crate::settings::TagSettings::flip(
                                &mut settings.tendencies.hidden,
                                key,
                            );
                            changed = true;
                        }
                    }
                });
            });
    }
    changed
}

fn tendency_controls(ui: &mut Ui, settings: &mut Settings) -> bool {
    let mut changed = false;
    let options: Vec<(f32, String)> = crate::settings::TENDENCY_LIMITS
        .iter()
        .map(|&n| {
            let said = if n == 0 {
                "All".to_owned()
            } else {
                n.to_string()
            };
            (f32::from(n), said)
        })
        .collect();
    let mut picked = f32::from(settings.tendencies.limit);
    if choice(ui, "Habits", &options, &mut picked)
        && let Some(limit) = crate::settings::TENDENCY_LIMITS
            .into_iter()
            .find(|&n| (f32::from(n) - picked).abs() < 0.5)
    {
        settings.tendencies.limit = limit;
        changed = true;
    }
    let custom =
        !settings.tendencies.hidden_groups.is_empty() || !settings.tendencies.hidden.is_empty();
    ui.horizontal_wrapped(|ui| {
        ui.add_space(space::XL);
        if controls::button(ui, "Show All", controls::Tone::Plain, custom).clicked() {
            settings.tendencies.show_all();
            changed = true;
        }
        if controls::button(
            ui,
            "Clear All",
            controls::Tone::Plain,
            !settings.tendencies.hides_all(),
        )
        .clicked()
        {
            settings.tendencies.clear_all();
            changed = true;
        }
    });
    ui.add_space(space::SM);
    changed
}

fn tendency_about(settings: &Settings, items: &[(&str, &str)], off: bool) -> String {
    if off {
        return "Hidden".to_owned();
    }
    let shown = items
        .iter()
        .filter(|(k, _)| !settings.tendencies.hides_item(k))
        .count();
    format!("{shown} of {} shown", items.len())
}

const MOVER: f32 = 24.0;

fn mover(ui: &mut Ui, up: bool, can: bool, kind: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        vec2(MOVER, 16.0),
        if can { Sense::click() } else { Sense::hover() },
    );
    let said = format!("Move {kind} {}", if up { "up" } else { "down" });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, can, &said));
    if ui.is_rect_visible(rect) {
        let tint = if !can {
            colour::TEXT_FAINT.gamma_multiply(0.4)
        } else if response.hovered() {
            colour::TEXT_STRONG
        } else {
            colour::TEXT_DIM
        };
        let c = rect.center();
        let tip = if up { -2.5 } else { 2.5 };
        ui.painter().add(egui::Shape::line(
            vec![
                c + vec2(-5.0, -tip),
                c + vec2(0.0, tip),
                c + vec2(5.0, -tip),
            ],
            egui::Stroke::new(1.4, tint),
        ));
    }
    can && response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn games_read(ui: &mut Ui, settings: &mut Settings) -> bool {
    let options: Vec<(f32, String)> = crate::settings::GAMES_READ
        .iter()
        .map(|&g| (f32::from(g), g.to_string()))
        .collect();
    let mut picked = f32::from(settings.games_read);
    let picked = choice(ui, "Games", &options, &mut picked)
        .then(|| {
            crate::settings::GAMES_READ
                .into_iter()
                .find(|&g| (f32::from(g) - picked).abs() < 0.5)
        })
        .flatten();
    if let Some(games) = picked {
        settings.games_read = games;
    }
    let windows: Vec<(f32, String)> = crate::settings::GAMES_WITHIN
        .iter()
        .map(|&d| {
            let said = if d == 0 {
                "Any Age".to_owned()
            } else {
                format!("{d} Days")
            };
            (f32::from(d), said)
        })
        .collect();
    let mut within = f32::from(settings.games_within);
    let within = choice(ui, "Within", &windows, &mut within)
        .then(|| {
            crate::settings::GAMES_WITHIN
                .into_iter()
                .find(|&d| (f32::from(d) - within).abs() < 0.5)
        })
        .flatten();
    if let Some(days) = within {
        settings.games_within = days;
    }
    note(
        ui,
        "Games each row's K/D and reads come from, and how old they can be. Every row gets 5 first, then works back to this. More is steadier but takes Riot longer.",
    );
    picked.is_some() || within.is_some()
}

fn team_kd(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    let mut changed = false;
    section(ui, "Team K/D", "How each side's average K/D is calculated.");
    for mode in TeamKd::ALL {
        let (name, about) = mode.label();
        if switch(ui, name, about, settings.team_kd == mode, true, still) {
            settings.team_kd = mode;
            changed = true;
        }
    }
    changed
}

fn party_kept(ui: &mut Ui, settings: &mut Settings) -> bool {
    let options: Vec<(f32, String)> = crate::settings::PARTY_KEPT
        .iter()
        .map(|&d| {
            let said = if d == 0 {
                "Off".to_owned()
            } else {
                format!("{d} Days")
            };
            (f32::from(d), said)
        })
        .collect();
    let mut kept = f32::from(settings.party_kept);
    let picked = choice(ui, "Keep", &options, &mut kept)
        .then(|| {
            crate::settings::PARTY_KEPT
                .into_iter()
                .find(|&d| (f32::from(d) - kept).abs() < 0.5)
        })
        .flatten();
    if let Some(days) = picked {
        settings.party_kept = days;
    }
    note(
        ui,
        "How long your party's games stay on disk, so a restart reads them back instead of asking Riot again. Games with somebody you have met more than 3 times in a month stay for a month. Stats still only count your newest games.",
    );
    picked.is_some()
}

const TWO_ABREAST: f32 = 660.0;

fn switches(ui: &mut Ui, columns: &[Column], settings: &mut Settings, still: bool) -> bool {
    let mut changed = false;
    for column in columns {
        let hidden = settings.hidden_columns.iter().any(|h| h == column.head);
        if switch(ui, column.label, column.about, !hidden, false, still) {
            changed = true;
            if hidden {
                settings.hidden_columns.retain(|h| h != column.head);
            } else {
                settings.hidden_columns.push(column.head.to_owned());
            }
        }
    }
    changed
}

fn overlay(ui: &mut Ui, settings: &mut Settings, trouble: Trouble<'_>, still: bool) -> bool {
    let mut changed = false;
    section(
        ui,
        "Overlay",
        "A small window over the game that shows the enemy team. It never takes the focus from the game.",
    );
    if switch(
        ui,
        "Overlay in Agent Select",
        "Show it through agent select, until the match loads",
        settings.overlay.auto,
        false,
        still,
    ) {
        settings.overlay.auto = !settings.overlay.auto;
        changed = true;
    }
    for corner in Corner::ALL {
        if switch(
            ui,
            corner.label(),
            corner.about(),
            settings.overlay.corner == corner,
            true,
            still,
        ) {
            settings.overlay.corner = corner;
            changed = true;
        }
    }
    overlay_key(ui, &settings.overlay.key.label(), trouble.hotkey);
    changed
}

fn overlay_key(ui: &mut Ui, label: &str, failed: Option<&str>) {
    let catching = hotkey::catching();
    ui.horizontal(|ui| {
        ui.set_height(space::ROW + space::SM);
        ui.add_space(space::XL);
        row_name(ui, "Key");
        let (text, tone) = if catching {
            ("Press a Key or Button", controls::Tone::Primary)
        } else {
            (label, controls::Tone::Plain)
        };
        let enabled = failed.is_none();
        let picked = controls::button(ui, text, tone, enabled)
            .on_hover_text("Click, then press the key or mouse button you want");
        if picked.clicked() {
            picked.surrender_focus();
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::new(CATCH_KEY), true));
        }
    });
    match failed {
        None if catching => note(
            ui,
            &format!(
                "Press the key or mouse button for the overlay, holding Ctrl, Alt or Shift with it for a combination. Esc keeps {label}."
            ),
        ),
        None => note(
            ui,
            &format!(
                "Press {label} in game to turn the overlay on or off. Click it to pick another key or mouse button (any but the left one), and it keeps doing its usual job in VALORANT too. The overlay only shows when VALORANT runs in windowed fullscreen, not fullscreen."
            ),
        ),
        Some(why) => warning(
            ui,
            &format!(
                "Overseer couldn't listen for the overlay's key ({}), so it can't come up in game. Restarting Overseer tries again.",
                why.trim_end_matches('.')
            ),
        ),
    }
}

fn tray(ui: &mut Ui, failed: bool) {
    section(ui, "System Tray", "The Overseer icon near the clock.");
    if !failed {
        note(
            ui,
            "Closing the window quits Overseer. While it runs, click the icon to bring the window back, or right-click it and choose Quit.",
        );
        return;
    }
    warning(
        ui,
        "Overseer couldn't add its tray icon. Try Again asks Windows once more, and if it still fails, reinstalling Overseer puts it back.",
    );
    ui.horizontal(|ui| {
        ui.add_space(space::XL);
        if controls::button(ui, "Try Again", controls::Tone::Plain, true).clicked() {
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::new(TRAY_AGAIN), true));
        }
    });
}

/// Set when Try Again is pressed under a tray icon that failed, for the app
/// to make it again on its own thread.
pub(crate) const TRAY_AGAIN: &str = "tray-again";

pub(crate) const CATCH_KEY: &str = "catch-key";

/// A button that installs yt-dlp and `FFmpeg`, or updates them, with winget in
/// a console of its own so the progress shows. Nothing runs until it's
/// clicked, since this build never updates anything by itself.
fn clip_tools(ui: &mut Ui) {
    ui.add_space(space::SM);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(space::XL);
        if controls::button(ui, "Update Clip Tools", controls::Tone::Plain, true).clicked() {
            // CREATE_NEW_CONSOLE. winget installs a missing package and
            // upgrades one that is already there.
            let get = |id: &str| {
                format!(
                    "winget install --id {id} --exact --accept-package-agreements \
                     --accept-source-agreements"
                )
            };
            let script = format!("{} & {} & pause", get("yt-dlp.yt-dlp"), get("Gyan.FFmpeg"));
            let system = crate::windows().join("System32");
            drop(overseer_native::launch(
                std::process::Command::new(system.join("cmd.exe"))
                    // cmd looks for winget in the folder it starts in first.
                    .current_dir(&system)
                    .raw_arg(format!("/c {script}"))
                    .creation_flags(0x0000_0010),
            ));
        }
    });
    note(
        ui,
        "Clips from a link need yt-dlp, and cutting and playing them needs FFmpeg. This \
         installs both, or updates them, with winget. A link that stops downloading usually \
         means yt-dlp is out of date, since video sites change often.",
    );
}

fn clips(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    let mut changed = false;
    section(
        ui,
        "Lineup Clips",
        "How a lineup's video plays when you open it.",
    );
    if switch(
        ui,
        "Autoplay",
        "Play a lineup's clip as soon as you pick it",
        settings.lineups.clip_autoplay,
        false,
        still,
    ) {
        settings.lineups.clip_autoplay = !settings.lineups.clip_autoplay;
        changed = true;
    }
    if switch(
        ui,
        "Loop",
        "Start a clip over when it ends, so you can watch the throw again",
        settings.lineups.clip_loop,
        false,
        still,
    ) {
        settings.lineups.clip_loop = !settings.lineups.clip_loop;
        changed = true;
    }
    let speeds: Vec<(f32, String)> = SPEEDS.iter().map(|&s| (s, speed_name(s))).collect();
    changed |= choice(ui, "Speed", &speeds, &mut settings.lineups.clip_speed);
    let volumes: Vec<(f32, String)> = [0.0, 25.0, 50.0, 75.0, 100.0]
        .iter()
        .map(|&v| {
            (
                v,
                if v == 0.0 {
                    "Muted".to_owned()
                } else {
                    format!("{v}%")
                },
            )
        })
        .collect();
    changed |= choice(ui, "Volume", &volumes, &mut settings.lineups.clip_volume);
    let sizes: Vec<(f32, String)> = SIZES.iter().map(|&(s, n)| (s, n.to_owned())).collect();
    changed |= choice(ui, "Size", &sizes, &mut settings.lineups.clip_size);
    clip_tools(ui);
    changed | lineup_maps(ui, settings, still)
}

fn lineup_maps(ui: &mut Ui, settings: &mut Settings, still: bool) -> bool {
    section(ui, "Lineup Maps", "How each map is drawn.");
    let mut changed = false;
    changed |= area_colour(ui, settings);
    if switch(
        ui,
        "Lineup Names",
        "Start with every lineup's name on the map. T switches it until you leave Lineups",
        settings.lineups.names_on_map,
        false,
        still,
    ) {
        settings.lineups.names_on_map = !settings.lineups.names_on_map;
        changed = true;
    }
    if switch(
        ui,
        "Mark After Map Updates",
        "Mark a lineup saved before a game update changed its map, until you check it and press Confirm",
        settings.lineups.redraws.mark_redrawn,
        false,
        still,
    ) {
        settings.lineups.redraws.mark_redrawn = !settings.lineups.redraws.mark_redrawn;
        changed = true;
    }
    for showing in Showing::ALL {
        let (name, about) = showing.label();
        if switch(
            ui,
            name,
            about,
            settings.lineups.shown_on_map == showing,
            true,
            still,
        ) {
            settings.lineups.shown_on_map = showing;
            changed = true;
        }
    }
    for turn in MapTurn::ALL {
        let (name, about) = turn.label();
        if switch(
            ui,
            name,
            about,
            settings.lineups.map_turn == turn,
            true,
            still,
        ) {
            settings.lineups.map_turn = turn;
            changed = true;
        }
    }
    changed
}

fn area_colour(ui: &mut Ui, settings: &mut Settings) -> bool {
    let mut changed = false;
    ui.horizontal_top(|ui| {
        ui.add_space(space::XL);
        row_name(ui, "Area Colour");
        ui.horizontal_wrapped(|ui| {
            ui.set_min_height(space::ROW + space::SM);
            if controls::chip(ui, "By Side", settings.lineups.area_colour.is_none()).clicked() {
                settings.lineups.area_colour = None;
                changed = true;
            }
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for hex in COLOURS {
                let on = settings
                    .lineups
                    .area_colour
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(hex));
                if swatch(ui, hex, on).clicked() {
                    settings.lineups.area_colour = Some(hex.to_owned());
                    changed = true;
                }
            }
        });
    });
    changed
}

fn choice(ui: &mut Ui, name: &str, options: &[(f32, String)], value: &mut f32) -> bool {
    let mut changed = false;
    ui.horizontal_top(|ui| {
        ui.add_space(space::XL);
        row_name(ui, name);
        ui.horizontal_wrapped(|ui| {
            ui.set_min_height(space::ROW + space::SM);
            for (option, label) in options {
                if controls::chip(ui, label, (*value - option).abs() < 0.001).clicked() {
                    *value = *option;
                    changed = true;
                }
            }
        });
    });
    changed
}

fn row_name(ui: &mut Ui, name: &str) {
    let (rect, _response) =
        ui.allocate_exact_size(vec2(96.0, space::ROW + space::SM), Sense::hover());
    let _drawn = caps_text(
        ui.painter(),
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        name,
        Face::Heavy.at(size::BODY),
        colour::TEXT,
    );
}

fn effort(ui: &mut Ui, settings: &mut Settings, quality: Quality, why: Option<&str>) -> bool {
    let mut changed = false;
    let still = quality == Quality::Efficient;
    section(ui, "Graphics", "Animations and visual effects.");
    for option in [Quality::Auto, Quality::Efficient, Quality::Rich] {
        let about = match option {
            Quality::Auto => {
                "Full effects, or Efficient when the window lags or Windows' animation effects are off"
            }
            Quality::Efficient => "No animations or glow, which uses the least of your PC",
            Quality::Rich => "Every animation and effect",
        };
        if switch(
            ui,
            option.label(),
            about,
            settings.quality == option,
            true,
            still,
        ) {
            settings.quality = option;
            changed = true;
        }
    }
    if let Some(why) = why {
        note(ui, why);
    } else {
        note(ui, &format!("Currently using {}.", quality.label()));
    }
    changed
}

fn your_pc(
    ui: &mut Ui,
    settings: &mut Settings,
    machine: &crate::machine::Machine,
    still: bool,
) -> bool {
    let mut changed = false;
    section(
        ui,
        "Your PC",
        "How much Overseer holds back to leave VALORANT room.",
    );
    for option in crate::settings::Pc::ALL {
        let (name, about) = option.label();
        if switch(ui, name, about, settings.pc == option, true, still) {
            settings.pc = option;
            changed = true;
        }
    }
    let why = machine.slow_because();
    let said = match why.as_slice() {
        [] => "This PC looks fast enough for full quality.".to_owned(),
        [one] => format!("This PC looks slow: {one}."),
        [rest @ .., last] => format!("This PC looks slow: {} and {last}.", rest.join(", ")),
    };
    note(ui, &said);
    changed
}

pub(crate) fn title(ui: &mut Ui, text: &str, about: &str) {
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XXL), Sense::hover());
    if ui.is_rect_visible(rect) {
        caps_at(
            ui.painter(),
            pos2(rect.left() + space::XL, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            Face::Heavy.at(size::DISPLAY),
            colour::TEXT_STRONG,
        );
    }
    let galley = ui.painter().layout(
        about.to_owned(),
        Face::Body.at(size::BODY),
        colour::TEXT_DIM,
        2.0f32.mul_add(-space::XL, ui.available_width()).max(120.0),
    );
    // Each line past the first adds its own height.
    let lines = galley.rows.len().max(1) as f32;
    let tall = galley.size().y.mul_add(1.0 - 1.0 / lines, space::XL);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    if ui.is_rect_visible(rect) {
        let top = rect.center().y - galley.size().y / 2.0;
        ui.painter()
            .galley(pos2(rect.left() + space::XL, top), galley, colour::TEXT_DIM);
    }
}

const SECTIONS: [(&str, &[&str]); 4] = [
    ("Board", &["Columns", "Tags", "Tendencies", "Layout"]),
    ("In Game", &["Offline Chat", "Discord", "Overlay"]),
    ("Lineups", &["Lineup Clips", "Lineup Maps"]),
    (
        "App",
        &[
            "System Tray",
            "Your PC",
            "Graphics",
            "Updates",
            "Your Data",
            "Uninstall",
        ],
    ),
];

const GROUP: f32 = 64.0;

const JUMP: &str = "settings-jump";

pub(crate) fn open_at(ctx: &egui::Context, name: &str) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(JUMP), name.to_owned()));
}

/// A section's name under its group, which says the rest of it.
fn short(name: &str) -> &str {
    name.trim_start_matches("Lineup ")
}

const AT: &str = "settings-at";
const PICKED: &str = "settings-picked";

/// The section that is open: the one picked in the list, until the settings
/// are scrolled, and then the last one to pass the top.
// Picked ones near the end can't reach the top, so where the scrolling
// stopped would light another.
fn open_section(ctx: &egui::Context) -> String {
    let read = |id: &str| ctx.data(|d| d.get_temp::<String>(egui::Id::new(id)));
    read(PICKED)
        .or_else(|| read(AT))
        .unwrap_or_else(|| "Columns".to_owned())
}

/// Starts the count of passed sections over, and lets go of the picked one
/// once the wheel or a drag moves the page.
fn forget_passed(ui: &Ui) {
    let moved = ui.input(|i| {
        i.smooth_scroll_delta().y != 0.0
            || (i.pointer.primary_down() && i.pointer.is_decidedly_dragging())
    });
    ui.ctx().data_mut(|d| {
        d.remove::<String>(egui::Id::new(AT));
        if moved {
            d.remove::<String>(egui::Id::new(PICKED));
        }
    });
}

fn list(ui: &mut Ui) {
    let all = ui.max_rect();
    ui.painter()
        .vline(all.right() - 0.5, all.y_range(), (1.0, colour::LINE));
    ScrollArea::vertical()
        .id_salt("settings-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(space::LG);
            title(ui, "Settings", LEAVE);
            ui.spacing_mut().item_spacing.y = 0.0;
            let open = open_section(ui.ctx());
            for (group, names) in SECTIONS {
                ui.add_space(space::LG);
                let (rect, _response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), space::XL), Sense::hover());
                caps_at(
                    ui.painter(),
                    pos2(rect.left() + space::XL, rect.center().y),
                    Align2::LEFT_CENTER,
                    group,
                    Face::Display.at(size::LABEL),
                    colour::TEXT_FAINT,
                );
                for &name in names {
                    if listed(ui, name, name == open) {
                        open_at(ui.ctx(), name);
                        let picked = egui::Id::new(PICKED);
                        ui.data_mut(|d| d.insert_temp(picked, name.to_owned()));
                    }
                }
            }
            ui.add_space(space::LG);
        });
}

fn listed(ui: &mut Ui, name: &str, open: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::ROW), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, open, name)
    });
    if ui.is_rect_visible(rect) {
        let plate = rect.shrink2(vec2(space::MD, 0.0));
        if open || response.hovered() {
            let fill = if open {
                colour::TEXT_STRONG
            } else {
                colour::BG_HOVER
            };
            ui.painter().add(paint::slant(plate, true, true, fill));
        }
        caps_at(
            ui.painter(),
            pos2(plate.left() + space::LG, rect.center().y),
            Align2::LEFT_CENTER,
            short(name),
            Face::Display.at(size::BODY + 1.0),
            if open { colour::BG } else { colour::TEXT },
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn jumps(ui: &mut Ui) {
    ui.add_space(space::SM);
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(space::XL as i8, 0))
        .show(ui, |ui| {
            for (group, names) in SECTIONS {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
                    let (rect, _response) =
                        ui.allocate_exact_size(vec2(GROUP, space::ROW - space::SM), Sense::hover());
                    let _drawn = caps_text(
                        ui.painter(),
                        pos2(rect.left(), rect.center().y),
                        Align2::LEFT_CENTER,
                        group,
                        Face::Display.at(size::MICRO),
                        colour::TEXT_FAINT,
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.set_min_height(space::ROW - space::SM);
                        for &name in names {
                            if controls::chip(ui, short(name), false).clicked() {
                                open_at(ui.ctx(), name);
                            }
                        }
                    });
                });
            }
        });
}

fn section(ui: &mut Ui, text: &str, about: &str) {
    section_with(ui, text, "", about);
}

/// A section's heading with `right` at the end of its line, and what it is
/// under that.
fn section_with(ui: &mut Ui, text: &str, right: &str, about: &str) {
    ui.add_space(space::XXL);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::ROW), Sense::hover());
    let asked = ui.ctx().data(|d| d.get_temp::<String>(egui::Id::new(JUMP)));
    if asked.as_deref() == Some(text) {
        ui.scroll_to_rect(rect, Some(egui::Align::TOP));
        ui.ctx()
            .data_mut(|d| d.remove::<String>(egui::Id::new(JUMP)));
    }
    let known = SECTIONS.iter().any(|(_, names)| names.contains(&text));
    if known && rect.top() <= space::XXL.mul_add(2.0, ui.clip_rect().top()) {
        ui.data_mut(|d| d.insert_temp(egui::Id::new(AT), text.to_owned()));
    }
    let inside = rect.shrink2(vec2(space::XL, 0.0));
    let _name = paint::heading(ui.painter(), inside, text, right, 19.0);
    let about = ui.painter().layout(
        about.to_owned(),
        Face::Body.at(size::LABEL + 1.0),
        colour::TEXT_DIM,
        inside.width().max(120.0),
    );
    let (under, _response) = ui.allocate_exact_size(
        vec2(rect.width(), about.size().y + space::SM),
        Sense::hover(),
    );
    ui.painter()
        .galley(pos2(inside.left(), under.top()), about, colour::TEXT_DIM);
}

/// One switch, true when clicked. `one_of` draws it as one choice among
/// siblings instead of an on/off pip, so nobody tries to pick two corners.
fn switch(ui: &mut Ui, name: &str, about: &str, on: bool, one_of: bool, still: bool) -> bool {
    overseer_ui::widgets::choice(ui, name, about, on, one_of, still)
}

pub(crate) fn note(ui: &mut Ui, text: &str) {
    note_in(ui, text, colour::TEXT_DIM);
}

pub(crate) fn note_in(ui: &mut Ui, text: &str, tint: egui::Color32) {
    let galley = ui.painter().layout(
        text.to_owned(),
        Face::Body.at(size::MICRO),
        tint,
        2.0f32.mul_add(-space::XL, ui.available_width()).max(120.0),
    );
    let tall = galley.size().y.max(space::ROW - space::MD) + space::MD;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let top = rect.center().y - galley.size().y / 2.0;
    ui.painter()
        .galley(pos2(rect.left() + space::XL, top), galley, tint);
}

pub(crate) fn welcome(ui: &mut Ui) -> bool {
    let mut done = false;
    egui::Frame::NONE
        .fill(colour::BG_RAISED)
        .inner_margin(egui::Margin::symmetric(space::XL as i8, space::MD as i8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let room = ui.available_width() - controls::width(ui, "Got It") - space::LG;
                ui.scope(|ui| {
                    ui.set_max_width(room);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                "New here? Click a player for everything on them, rest on any mark or tag for what it means, and press ? for every key and mark.",
                            )
                            .font(Face::Body.at(size::LABEL + 1.0))
                            .color(colour::TEXT),
                        )
                        .wrap(),
                    );
                });
                done = controls::button(ui, "Got It", controls::Tone::Plain, true).clicked();
            });
        });
    done
}

pub(crate) fn warning(ui: &mut Ui, text: &str) {
    let sign = space::LG;
    let galley = ui.painter().layout(
        text.to_owned(),
        Face::Body.at(size::LABEL + 1.0),
        colour::WARN,
        (space::XL.mul_add(-2.0, ui.available_width()) - sign - space::MD).max(120.0),
    );
    let tall = galley.size().y.max(space::ROW - space::MD) + space::MD;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let top = rect.center().y - galley.size().y / 2.0;
    let line = Face::Body.at(size::LABEL + 1.0).size;
    let middle = pos2(rect.left() + space::XL + sign / 2.0, top + line * 0.6);
    let corners = vec![
        middle + vec2(0.0, -sign * 0.5),
        middle + vec2(sign * 0.55, sign * 0.45),
        middle + vec2(-sign * 0.55, sign * 0.45),
    ];
    ui.painter().add(egui::Shape::convex_polygon(
        corners,
        colour::WARN,
        egui::Stroke::NONE,
    ));
    ui.painter().line_segment(
        [
            middle + vec2(0.0, -sign * 0.22),
            middle + vec2(0.0, sign * 0.12),
        ],
        egui::Stroke::new(1.5, colour::VOID),
    );
    ui.painter()
        .circle_filled(middle + vec2(0.0, sign * 0.27), 1.0, colour::VOID);
    ui.painter().galley(
        pos2(rect.left() + space::XL + sign + space::MD, top),
        galley,
        colour::WARN,
    );
}

#[cfg(test)]
pub(crate) struct Shown<'a> {
    pub(crate) board: &'a Board,
    pub(crate) selected: Option<&'a str>,
    pub(crate) settings: &'a Settings,
    pub(crate) sort: &'a Sort,
    pub(crate) notes: &'a mut crate::notes::Notes,
    pub(crate) career: &'a crate::career::Career,
    pub(crate) recap: &'a crate::recap::Recap<'a>,
    pub(crate) store: &'a crate::store::StoreView<'a>,
}

#[cfg(test)]
fn beside(
    ui: &mut Ui,
    width: f32,
    board: &Board,
    selected: Option<&str>,
    notes: &mut crate::notes::Notes,
    career: &crate::career::Career,
) {
    let panel_width = app::split::panel_width(width, None);
    Panel::right("detail")
        .exact_size(panel_width)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            let all = ui.max_rect();
            ui.painter().add(egui::Shape::gradient_rect(
                all,
                egui::Direction::TopDown,
                [colour::BG_RAISED, colour::BG],
            ));
            ui.painter()
                .vline(all.left(), all.y_range(), (1.0, colour::VOID));
            ui.painter().vline(
                all.left() + 1.0,
                all.y_range(),
                (1.0, colour::TEXT_STRONG.gamma_multiply(0.07)),
            );
            ui.add_space(space::MD);
            let player = selected
                .and_then(|id| board.players.iter().find(|p| p.name.as_deref() == Some(id)));
            let side = player.map_or(board::Side::Enemy, |p| board::side_of(board, p));
            panel::show(
                ui,
                player,
                side,
                notes,
                career,
                (None, false, &crate::settings::TendencySettings::default()),
            );
        });
}

#[cfg(test)]
pub(crate) fn snapshot(ui: &mut Ui, shown: Shown<'_>) {
    let Shown {
        board,
        selected,
        settings,
        sort,
        notes,
        career,
        recap,
        store,
    } = shown;
    let width = ui.available_width();
    app::snapshot_chrome(ui, board, 12, settings);
    if width >= app::COMPACT && settings.panel && !board.players.is_empty() {
        beside(ui, width, board, selected, notes, career);
    }
    CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            let all = ui.max_rect();
            ui.painter().add(egui::Shape::gradient_rect(
                all,
                egui::Direction::TopDown,
                [colour::BG, colour::VOID],
            ));
            if board.players.is_empty() {
                app::snapshot_empty(ui, board, recap, store);
                return;
            }
            if settings.welcome == crate::settings::Welcome::Due {
                let _done = welcome(ui);
            }
            let chosen = selected
                .and_then(|name| {
                    board
                        .players
                        .iter()
                        .find(|p| p.name.as_deref() == Some(name))
                })
                .and_then(|p| p.puuid.as_deref());
            let _touched = board::draw(
                ui,
                &board::Scene {
                    board,
                    sort,
                    selected: chosen,
                    notes,
                    hidden: &settings.hidden_columns,
                    enemies_first: settings.enemies_first,
                    team_kd: settings.team_kd,
                    place: board::Place::Window,
                    still: false,
                    since: 10.0,
                    lost: false,
                    recap: (app::snapshot_in_lobby(board) && !recap.games.is_empty())
                        .then_some(recap),
                    store: app::snapshot_in_lobby(board).then_some(store),
                },
            );
        });
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{cannot_uninstall, dropped, fits, uninstall_line, uninstaller};

    #[test]
    fn the_sample_row_says_what_a_window_has_no_room_for() {
        let mut settings = crate::settings::Settings::default();
        let wide = crate::board::full_width();
        settings.panel = false;
        assert!(dropped(&settings, wide).is_empty());
        assert_eq!(fits(&[], false), "Everything you chose fits at this width.");
        let narrow = dropped(&settings, 700.0);
        assert!(!narrow.is_empty(), "a narrow board fits them all");
        settings.panel = true;
        assert!(dropped(&settings, wide).len() > dropped(&settings, wide + 400.0).len());
        assert_eq!(
            fits(&["HS", "Map", "RR"], true),
            "HS, Map, and RR won't fit until the window is wider or the detail panel is off."
        );
    }

    #[test]
    fn a_folder_without_the_uninstaller_says_so() {
        let root =
            std::env::temp_dir().join(format!("overseer-no-uninstall-{}", std::process::id()));
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        assert!(cannot_uninstall(&root).is_some_and(|why| why.contains("missing")));
        std::fs::write(uninstaller(&root), "").unwrap();
        assert_eq!(cannot_uninstall(&root), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_uninstaller_opens_from_a_folder_with_an_ampersand() {
        let line = uninstall_line(Path::new(r"C:\ps.exe"), Path::new(r"D:\Me & You\u.ps1"));
        assert_eq!(
            line.to_string_lossy(),
            r#"/d /s /c "start "Uninstall Valorant Overseer" "C:\ps.exe" -NoProfile -ExecutionPolicy Bypass -File "D:\Me & You\u.ps1"""#
        );
    }
}
