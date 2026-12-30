//! The Lineups screen: every map with bomb sites, its plantable ground lit,
//! your own lineups on it, and shapes drawn over it to show ranges, with a
//! click on the map to add a lineup and a button to save the map as a picture.
//!
//! Lineups stay in this window and never reach the overlay, since Riot's
//! rules rule out telling somebody where to go in the middle of a round.

mod areas;
mod clip;
mod draft;
mod drawing;
mod export;
mod faces;
mod form;
mod pick;
mod pictures;
mod plan;
mod player;
mod request;
mod ruler;
mod shapes;
mod side;
mod sight;
mod sketch;
mod unfinished;
pub(crate) use unfinished::{OnItsWay, Unfinished};

use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{CentralPanel, Color32, Panel, Rect, Ui};
use overseer_core::{Atlas, Bridge, Lineup};
use overseer_ui::colour;

use crate::settings::{MapTurn, RedrawSettings, Showing};
use crate::view;
use clip::uncut;
use draft::Draft;
use drawing::{Drawings, Sketch};
use export::Export;
use pick::{GUNS, SPIKE};
use request::{Job, Load, Request, UNCONNECTED};

pub(crate) use player::{Prefs, SIZES, SPEEDS, speed_name};
pub(crate) use shapes::COLOURS;
pub(crate) use sketch::swatch;

const SIDE: f32 = 380.0;
const SIDE_SHARE: f32 = 0.6;
const NARROW: f32 = 760.0;
const PASTE_MOST: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Order {
    #[default]
    Site,
    Name,
    Agent,
    Side,
}

impl Order {
    const fn label(self) -> &'static str {
        match self {
            Self::Site => "By Site",
            Self::Name => "By Name",
            Self::Agent => "By Agent",
            Self::Side => "By Side",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Site => Self::Name,
            Self::Name => Self::Agent,
            Self::Agent => Self::Side,
            Self::Side => Self::Site,
        }
    }

    fn compare(self, a: &Lineup, b: &Lineup) -> std::cmp::Ordering {
        let key = |v: Option<&String>| (v.is_none(), v.cloned().unwrap_or_default());
        match self {
            Self::Site => key(a.site.as_ref()).cmp(&key(b.site.as_ref())),
            Self::Name => std::cmp::Ordering::Equal,
            Self::Agent => a.agent.cmp(&b.agent),
            Self::Side => key(a.side.as_ref()).cmp(&key(b.side.as_ref())),
        }
    }
}

fn matches(lineup: &Lineup, wanted: &str) -> bool {
    let all = [
        Some(&lineup.title),
        Some(&lineup.agent),
        lineup.ability.as_ref(),
        lineup.site.as_ref(),
        lineup.notes.as_ref(),
        lineup.description.as_ref(),
    ]
    .into_iter()
    .flatten()
    .map(|s| s.to_lowercase())
    .collect::<Vec<_>>()
    .join(" ");
    wanted
        .split_whitespace()
        .all(|word| all.contains(&word.to_lowercase()))
}

#[derive(Debug, Default)]
enum Mode {
    #[default]
    Browse,
    Edit(Box<Draft>),
    Draw(Box<Sketch>),
}

pub(crate) const ARMED: f64 = 5.0;

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FoundArchive {
    pub(super) path: String,
    pub(super) name: String,
    #[serde(rename = "where")]
    pub(super) location: String,
    pub(super) new_lineups: usize,
    pub(super) new_media: usize,
    pub(super) new_drawings: usize,
    pub(super) maps: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) enum FoundImports {
    #[default]
    None,
    Browse,
    List(Vec<FoundArchive>),
}

#[derive(Debug, Default)]
struct View {
    map: Option<String>,
    agent: Option<String>,
    looking_for: String,
    order: Order,
    selected: Option<String>,
    cutting: Vec<String>,
    /// When the list started being asked for again for them, and when it
    /// last was, on egui's clock.
    polled: Option<(f64, f64)>,
    widen: Option<f32>,
    widened: Option<String>,
    mode: Mode,
    pending: Option<(u64, Job)>,
    saving: Option<Box<Draft>>,
    /// Forms to open again, once no other one is.
    failed: Vec<Draft>,
    deleting: Option<String>,
    /// What came back while the list was being asked for again, which that
    /// list may be too old to have.
    landed: Vec<(Job, serde_json::Value)>,
    /// Whether the backend has sent its list since launch. Until then the
    /// one on screen may be older than what is on disk.
    fresh: bool,
    measuring: Option<(u64, String)>,
    watching: Option<(u64, String)>,
    player: Option<player::Player>,
    prefs: Prefs,
    viewing: Option<(Vec<String>, usize)>,
    turn_to: MapTurn,
    names_by_default: bool,
    area: Option<Color32>,
    names: Option<bool>,
    showing_by_default: Showing,
    /// Whether wallbangs, other lineups or both are shown, asked for since
    /// Lineups opened, over the setting.
    showing: Option<Showing>,
    /// Quarter turns clockwise asked for with Turn since Lineups opened, on
    /// top of the way the settings turn each map.
    turned: u8,
    said: Option<(String, bool)>,
    confirm: Option<crate::controls::Armed>,
    default_agent: String,
    new_default: Option<String>,
    main: Option<String>,
    drawings: Drawings,
    /// When to ask for the first list again, once it has failed.
    list_again: Option<Instant>,
    export: Option<Export>,
    shot: Option<Rect>,
    saved_to: Option<PathBuf>,
    export_zip: Option<PathBuf>,
    import_zip: Option<PathBuf>,
    found_imports: FoundImports,
    pasting: Option<u64>,
    pasted: Option<String>,
    copy: Option<String>,
    slow: bool,
    redraws: RedrawSettings,
    redraw_seen: Option<String>,
    new_looping: Option<bool>,
    ruler: ruler::Ruler,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Look<'a> {
    pub(crate) turn: MapTurn,
    pub(crate) names: bool,
    pub(crate) showing: Showing,
    pub(crate) area: Option<&'a str>,
    pub(crate) agent: &'a str,
    pub(crate) slow: bool,
    pub(crate) redraws: &'a RedrawSettings,
}

#[derive(Debug, Default)]
pub(crate) struct Lineups {
    load: Load,
    view: View,
    kept: Kept,
}

/// The last lineups the backend sent, kept on disk so the screen shows at
/// once next time while the backend starts. Saving still waits for it.
#[derive(Debug, Default)]
struct Kept {
    looked: bool,
    write: Option<String>,
    written: String,
}

impl Lineups {
    pub(crate) const fn new_default(&mut self) -> Option<String> {
        self.view.new_default.take()
    }

    pub(crate) const fn new_looping(&mut self) -> Option<bool> {
        self.view.new_looping.take()
    }

    pub(crate) const fn redraw_seen(&mut self) -> Option<String> {
        self.view.redraw_seen.take()
    }

    pub(crate) fn open(
        &mut self,
        bridge: &Bridge,
        live: bool,
        map: Option<&str>,
        main: Option<&str>,
    ) {
        if let Some(main) = main {
            self.view.main = Some(main.to_owned());
        }
        if let Some(map) = map
            && matches!(self.view.mode, Mode::Browse)
        {
            if self.atlas().is_some() {
                self.follow(map);
            } else {
                self.view.map = Some(map.to_owned());
            }
        }
        if !live || matches!(self.load, Load::Asking { .. }) {
            return;
        }
        self.ask(bridge);
    }

    pub(crate) fn follow(&mut self, map: &str) {
        let known = self
            .atlas()
            .is_some_and(|atlas| atlas.maps.iter().any(|m| m.name == map));
        if known && matches!(self.view.mode, Mode::Browse) && self.view.map.as_deref() != Some(map)
        {
            self.view.map = Some(map.to_owned());
            self.view.selected = None;
        }
    }

    fn take_look(&mut self, prefs: Prefs, look: Look<'_>) {
        (self.view.prefs, self.view.turn_to) = (prefs, look.turn);
        self.view.names_by_default = look.names;
        self.view.showing_by_default = look.showing;
        self.view.area = look.area.map(shapes::ink);
        look.agent.clone_into(&mut self.view.default_agent);
        self.view.slow = look.slow;
        if self.view.redraws != *look.redraws {
            self.view.redraws.clone_from(look.redraws);
        }
    }

    pub(crate) fn step_down(&mut self) {
        self.step(plan::step::Way::Down);
    }

    fn step(&mut self, way: plan::step::Way) {
        if let Load::Have(atlas)
        | Load::Asking {
            kept: Some(atlas), ..
        } = &self.load
            && matches!(self.view.mode, Mode::Browse)
            && let Some(next) = plan::step::stepped(atlas, &self.view, way)
        {
            self.view.selected = Some(next);
            self.view.confirm = None;
        }
    }

    /// The arrows go from lineup to lineup, taken before the clip in the
    /// panel sees them. A clip or picture full screen, an open menu and the
    /// lineup form keep them.
    fn arrows(&mut self, ui: &Ui) {
        if !matches!(self.view.mode, Mode::Browse)
            || self.fullscreen()
            || egui::Popup::is_any_open(ui.ctx())
            // The arrows move on from a control that has the keyboard.
            || ui.memory(|m| m.focused().is_some())
        {
            return;
        }
        let pressed = ui.input_mut(|i| {
            [
                (egui::Key::ArrowUp, plan::step::Way::Up),
                (egui::Key::ArrowDown, plan::step::Way::Down),
                (egui::Key::ArrowLeft, plan::step::Way::Left),
                (egui::Key::ArrowRight, plan::step::Way::Right),
            ]
            .map(|(key, way)| (i.consume_key(egui::Modifiers::NONE, key), way))
        });
        for (hit, way) in pressed {
            if hit {
                self.step(way);
            }
        }
    }

    pub(crate) fn fullscreen(&self) -> bool {
        self.view.viewing.is_some() || self.view.player.as_ref().is_some_and(player::Player::big)
    }

    #[cfg(test)]
    pub(crate) fn placed(&self) -> Option<&Lineup> {
        match &self.view.mode {
            Mode::Edit(draft) => Some(&draft.lineup),
            Mode::Browse | Mode::Draw(_) => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn sketched(&self) -> Option<&[overseer_core::Drawing]> {
        match &self.view.mode {
            Mode::Draw(sketch) => Some(&sketch.shapes),
            Mode::Browse | Mode::Edit(_) => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn pick_another(&mut self, text: &str) {
        if let Mode::Draw(sketch) = &mut self.view.mode {
            sketch.shapes.push(overseer_core::Drawing {
                kind: "text".to_owned(),
                text: text.to_owned(),
                ..overseer_core::Drawing::default()
            });
            sketch.pick(sketch.shapes.len() - 1);
        }
    }

    #[cfg(test)]
    pub(crate) fn unsaved_maps(&self) -> usize {
        self.view.drawings.unsaved.len()
    }

    #[cfg(test)]
    pub(crate) fn showing(atlas: serde_json::Value, picked: Option<&str>, mode: &str) -> Self {
        let atlas: Atlas = serde_json::from_value(atlas).unwrap_or_default();
        let mut view = View {
            fresh: true,
            ..View::default()
        };
        view.settle(&atlas);
        view.selected = picked.map(ToOwned::to_owned);
        if mode == "draw" {
            let mut sketch = view.sketch(&atlas);
            sketch.kind = shapes::KINDS
                .iter()
                .position(|(kind, _)| *kind == "cone")
                .unwrap_or_default();
            sketch.colour = 4;
            sketch.opacity = 0.6;
            sketch.picked = sketch.shapes.iter().position(|s| s.kind == "cone");
            if let Some(cone) = sketch.picked.and_then(|i| sketch.shapes.get_mut(i)) {
                cone.opacity = 0.6;
            }
            view.mode = Mode::Draw(Box::new(sketch));
        }
        if mode == "sandbox" {
            let mut sketch = view.sandbox(&atlas);
            sketch.stamp = Some(SPIKE.to_owned());
            sketch
                .shapes
                .push(sketch.drawing([0.42, 0.38], [0.42, 0.38]));
            sketch.stamp = Some("Viper".to_owned());
            sketch.colour = 6;
            sketch.shapes.push(sketch.drawing([0.62, 0.7], [0.62, 0.7]));
            sketch.settled = sketch.shapes.clone();
            view.mode = Mode::Draw(Box::new(sketch));
        }
        if mode == "erase" {
            let mut sketch = view.sketch(&atlas);
            sketch.kind = shapes::KINDS
                .iter()
                .position(|(kind, _)| *kind == "erase")
                .unwrap_or_default();
            view.mode = Mode::Draw(Box::new(sketch));
        }
        if mode == "text" {
            let mut sketch = view.sketch(&atlas);
            sketch.kind = shapes::KINDS
                .iter()
                .position(|(kind, _)| *kind == "text")
                .unwrap_or_default();
            if let Some(label) = sketch.shapes.iter().position(|s| s.kind == "text") {
                sketch.pick(label);
            }
            view.mode = Mode::Draw(Box::new(sketch));
        }
        if mode == "add" {
            view.mode = Mode::Edit(Box::new(view.draft()));
        }
        if mode == "write" || mode == "any" {
            let agent = if mode == "any" { pick::ANY } else { "Viper" };
            if mode == "any" {
                view.main = Some("Brimstone".to_owned());
            }
            let mut draft = Draft::new(view.map.as_deref().unwrap_or_default(), Some(agent));
            draft.lineup.title = "B Main Snake Bite".to_owned();
            draft.lineup.ability = Some("Snake Bite".to_owned());
            draft.lineup.site = Some("B".to_owned());
            draft.lineup.stand = Some([0.42, 0.70]);
            draft.placing = draft::Place::Land;
            draft.source = "https://www.youtube.com/watch?v=DVfq4OV4veg".to_owned();
            draft.from = "2:31".to_owned();
            draft.to = "2:38".to_owned();
            draft.volume = 60.0;
            draft.measure.of.clone_from(&draft.source);
            draft.measure.length = Some(806.0);
            view.mode = Mode::Edit(Box::new(draft));
        }
        Self {
            load: Load::Have(Box::new(atlas)),
            view,
            kept: Kept::default(),
        }
    }

    fn dropped(&mut self, ui: &Ui) {
        let Mode::Edit(draft) = &mut self.view.mode else {
            return;
        };
        let mut files: Vec<Result<PathBuf, String>> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| Ok(f.path().to_path_buf()))
                .collect()
        });
        files.extend(overseer_native::take_pictures(draft.form));
        if let Some(why) = pictures::add(&mut draft.lineup.images, files) {
            draft.refused = None;
            overseer_ui::fonts::cover(ui.ctx(), &why);
            self.view.said = Some((why, true));
        }
    }

    /// What runs in every frame, whichever screen is up.
    pub(crate) fn tick(&mut self, ctx: &egui::Context, bridge: &Bridge, live: bool) {
        if let Some(at) = self.view.drawings.again {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.view.drawings.again = None;
            } else {
                ctx.request_repaint_after(left);
            }
        }
        if live {
            self.view.unsay(UNCONNECTED);
        } else {
            self.lost();
        }
        if let Some(code) = self.view.copy.take() {
            ctx.copy_text(code);
        }
        if let Some(player) = &mut self.view.player
            && overseer_native::hidden()
        {
            player.wait();
        }
        self.keep_shapes(bridge, live);
    }

    pub(crate) fn leave(&mut self) {
        self.view.viewing = None;
        self.view.player = None;
        // Ends the video process, which gives back what Windows' media
        // engine and its drivers took.
        overseer_native::let_go();
        self.view.names = None;
        self.view.showing = None;
        self.view.turned = 0;
        (self.view.export, self.view.shot) = (None, None);
    }

    fn keep(&mut self, root: &Path) {
        let file = root.join(".overseer").join("lineups.json");
        if let Some(text) = self.kept.write.take()
            && text != self.kept.written
            && file
                .parent()
                .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
            && crate::settings::write_whole(&file, &text)
        {
            self.kept.written = text;
        }
        if std::mem::replace(&mut self.kept.looked, true) {
            return;
        }
        let read = || {
            let raw = std::fs::read(&file).ok()?;
            let sent = serde_json::from_slice(&raw).ok()?;
            Atlas::read(&sent).ok().map(Box::new)
        };
        match &mut self.load {
            Load::Idle => {
                if let Some(atlas) = read() {
                    self.view.settle(&atlas);
                    self.load = Load::Have(atlas);
                }
            }
            Load::Asking {
                kept: kept @ None, ..
            } => {
                *kept = read();
                if let Some(atlas) = kept.as_deref() {
                    self.view.settle(atlas);
                }
            }
            Load::Asking { .. } | Load::Have(_) | Load::Refused(_) => {}
        }
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        (bridge, root): (&Bridge, &Path),
        live: bool,
        (opacity, prefs, look): (f32, Prefs, Look<'_>),
    ) {
        self.take_look(prefs, look);
        self.keep(root);
        self.view.reopen_failed();
        if let Some((shown, at)) = &self.view.viewing {
            self.view.viewing =
                pictures::viewer(ui.ctx(), shown, *at).map(|next| (shown.clone(), next));
        }
        self.dropped(ui);
        if !ui.ctx().text_edit_focused() {
            if !self.fullscreen() {
                self.view.letters(ui);
            }
            self.arrows(ui);
        }
        self.poll(ui, bridge, live);
        self.list_again(ui, bridge, live);
        let atlas = match &self.load {
            Load::Have(atlas)
            | Load::Asking {
                kept: Some(atlas), ..
            } => atlas,
            other => {
                // Nothing draws the video now, and Windows' engine would
                // stay where it was over this.
                self.view.player = None;
                CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(colour::BG))
                    .show(ui, |ui| {
                        ui.multiply_opacity(opacity);
                        waiting(ui, other, live);
                    });
                return;
            }
        };
        let mut asked = None;
        self.view.side_panel(ui).show(ui, |ui| {
            ui.multiply_opacity(opacity);
            asked = side::show(ui, atlas, &mut self.view);
        });
        let mut retry = false;
        // Black like the minimap's own ground, so the map has no edge.
        CentralPanel::default()
            .frame(egui::Frame::NONE.fill(colour::VOID))
            .show(ui, |ui| {
                ui.multiply_opacity(opacity);
                retry = plan::show(ui, atlas, &mut self.view);
            });
        if let Some(on) = self.view.player.as_mut().and_then(|p| p.looped.take()) {
            self.view.prefs.looping = on;
            self.view.new_looping = Some(on);
        }
        let pass = ui.ctx().cumulative_pass_nr();
        if self
            .view
            .player
            .as_ref()
            .is_some_and(|p| p.shown_in != pass)
        {
            self.view.player = None;
        }
        if retry && live {
            self.ask(bridge);
        }
        if let Some(request) = asked {
            self.send(bridge, live, request);
        }
        self.archives(ui, bridge, live);
        self.paste(ui, bridge, live);
        self.export(ui, root);
    }

    fn archives(&mut self, ui: &Ui, bridge: &Bridge, live: bool) {
        if matches!(self.view.found_imports, FoundImports::Browse) {
            self.view.found_imports = FoundImports::None;
            if matches!(self.view.mode, Mode::Browse) {
                let ctx = ui.ctx().clone();
                overseer_native::pick_lineup_zip(move || ctx.request_repaint());
            }
        }
        if let Some(chosen) = overseer_native::take_lineup_zip() {
            self.view.found_imports = FoundImports::None;
            match chosen {
                Ok(path) => {
                    self.view.import_zip = Some(path);
                    self.send(bridge, live, Request::ImportZip);
                }
                Err(why) => self.view.said = Some((why, true)),
            }
        }
        if let Some(chosen) = overseer_native::take_export_zip() {
            match chosen {
                Ok(path) => {
                    self.view.export_zip = Some(path);
                    self.send(bridge, live, Request::ExportZip);
                }
                Err(why) => self.view.said = Some((why, true)),
            }
        }
    }

    fn paste(&mut self, ui: &Ui, bridge: &Bridge, live: bool) {
        let Some(asked_on) = self.view.pasting else {
            return;
        };
        let pasted = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Paste(text) => Some(text.clone()),
                _ => None,
            })
        });
        if let Some(text) = pasted {
            self.view.pasting = None;
            if text.len() > PASTE_MOST {
                self.view.said = Some((
                    "That's far too much text to be a lineup code.".to_owned(),
                    true,
                ));
                return;
            }
            self.view.pasted = Some(text);
            self.send(bridge, live, Request::Paste);
        } else if ui.ctx().cumulative_pass_nr() > asked_on + 3 {
            self.view.pasting = None;
            self.view.said = Some((
                "There's no text on the clipboard. Copy a lineup code first.".to_owned(),
                true,
            ));
        } else {
            ui.ctx().request_repaint();
        }
    }
}

impl View {
    fn letters(&mut self, ui: &Ui) {
        let (names, turn, ruler) = ui.input(|i| {
            (
                crate::controls::tapped(i, egui::Key::T),
                crate::controls::tapped(i, egui::Key::R),
                crate::controls::tapped(i, egui::Key::M),
            )
        });
        if names {
            self.names = Some(!self.naming());
        }
        if turn {
            self.turned = (self.turned + 1) % 4;
        }
        if ruler {
            self.ruler.toggle();
        }
    }

    fn marked(&self, atlas: &Atlas, lineup: &Lineup) -> bool {
        self.redraws.mark_redrawn && from_before(atlas, lineup)
    }

    fn naming(&self) -> bool {
        self.names.unwrap_or(self.names_by_default)
    }

    fn showing(&self) -> Showing {
        self.showing.unwrap_or(self.showing_by_default)
    }

    fn side_panel(&mut self, ui: &Ui) -> Panel {
        let room = ui.available_width();
        let (least, default, most) = if room < NARROW {
            (room * 0.45, room * 0.5, room * 0.55)
        } else {
            (320.0, SIDE, (room * SIDE_SHARE).max(640.0))
        };
        let id = egui::Id::new("lineups-side");
        let side = Panel::right(id)
            .resizable(true)
            .default_size(default)
            .size_range(least..=most)
            .frame(egui::Frame::NONE.fill(colour::BG_RAISED));
        let Some(more) = self.widen.take() else {
            return side;
        };
        let now = egui::PanelState::load(ui.ctx(), id).map_or(default, |s| s.size().x);
        let wanted = (now + more).min(most);
        if wanted <= now + 1.0 {
            return side;
        }
        ui.ctx().data_mut(|d| d.remove::<egui::PanelState>(id));
        side.default_size(wanted)
    }

    fn settle(&mut self, atlas: &Atlas) {
        let known = self
            .map
            .as_ref()
            .is_some_and(|m| atlas.maps.iter().any(|p| &p.name == m));
        // An open form or drawing is for the map it was opened on.
        if !known && matches!(self.mode, Mode::Browse) {
            self.map = atlas.maps.first().map(|p| p.name.clone());
        }
        if self.main.is_none() {
            self.main.clone_from(&atlas.main);
        }
        let waiting = self.cutting.len();
        self.cutting.retain(|id| {
            atlas
                .lineups
                .iter()
                .any(|l| l.id.as_ref() == Some(id) && l.clip.as_ref().is_some_and(uncut))
        });
        // The wait is for the clip being cut now, so each one done starts it over.
        if self.cutting.is_empty() || self.cutting.len() < waiting {
            self.polled = None;
        }
    }

    fn draft(&self) -> Draft {
        Draft::new(
            self.map.as_deref().unwrap_or_default(),
            self.agent.as_deref().or(Some(&self.default_agent)),
        )
    }

    fn sketch(&self, atlas: &Atlas) -> Sketch {
        let shapes = self.shapes(atlas).to_vec();
        Sketch {
            settled: shapes.clone(),
            shapes,
            spread: 60.0,
            opacity: 1.0,
            width: 0.008,
            other_words: true,
            ..Sketch::default()
        }
    }

    fn sandbox(&self, atlas: &Atlas) -> Sketch {
        Sketch {
            shapes: Vec::new(),
            settled: Vec::new(),
            scratch: true,
            ..self.sketch(atlas)
        }
    }

    fn shown<'a>(&self, atlas: &'a Atlas) -> Vec<&'a Lineup> {
        if matches!(&self.mode, Mode::Draw(sketch) if sketch.scratch) {
            return Vec::new();
        }
        let mut shown: Vec<&Lineup> = atlas
            .lineups
            .iter()
            .filter(|l| Some(&l.map) == self.map.as_ref())
            .filter(|l| self.agent.as_ref().is_none_or(|a| &l.agent == a))
            .filter(|l| self.showing().keeps(l.agent == GUNS))
            .filter(|l| matches(l, &self.looking_for))
            .collect();
        shown.sort_by(|a, b| self.order.compare(a, b).then_with(|| a.title.cmp(&b.title)));
        shown
    }
}

fn waiting(ui: &mut Ui, load: &Load, live: bool) {
    ui.add_space(overseer_ui::space::LG);
    view::title(
        ui,
        "Lineups",
        "Your own lineups, map by map. Press Esc to go back.",
    );
    let words = match load {
        Load::Refused(why) => why.clone(),
        Load::Asking { .. } => {
            "Loading the maps. The first time fetches every minimap, which takes a few seconds."
                .to_owned()
        }
        Load::Idle | Load::Have(_) if !live => "Waiting for the backend to connect.".to_owned(),
        Load::Idle | Load::Have(_) => String::new(),
    };
    if !words.is_empty() {
        view::note(ui, &words);
    }
}

fn from_before(atlas: &Atlas, lineup: &Lineup) -> bool {
    let changed = atlas
        .maps
        .iter()
        .find(|m| m.name == lineup.map)
        .and_then(|m| m.changed);
    changed.is_some_and(|at| lineup.saved.is_some_and(|saved| saved < at))
}

#[cfg(test)]
fn offline() -> Bridge {
    Bridge::start(Path::new("."), || {})
}

#[cfg(test)]
mod tests {
    use super::draft::Draft;
    use super::request::Load;
    use super::{Lineups, Mode, offline};
    use overseer_core::{Clip, Lineup};

    #[test]
    fn a_picture_that_is_there_isnt_called_missing() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let said = |file: &str| super::pictures::absent(&folder.join(file).to_string_lossy());
        assert_eq!(said("tests/snapshots/normal.png"), "Can't Be Read");
        assert_eq!(said("Cargo.toml"), "Shows Once Saved");
        assert_eq!(said("gone.png"), "Missing");
    }

    #[test]
    fn a_form_shows_its_own_trouble_and_what_came_after() {
        let words = |refused: &str, said: &str| {
            let mut draft = Draft::new("Ascent", Some("Viper"));
            draft.refused = Some(refused.to_owned());
            let mut view = super::View {
                mode: Mode::Edit(Box::new(draft)),
                said: Some((said.to_owned(), true)),
                ..super::View::default()
            };
            let ctx = egui::Context::default();
            overseer_ui::fonts::install_fonts(&ctx);
            let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::form::footer(ui, &mut view);
            });
            drawn.textures_delta.clear();
            let text = |s: &egui::epaint::ClippedShape| match &s.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            };
            let all: Vec<String> = drawn.shapes.iter().filter_map(text).collect();
            let count = |what: &str| all.iter().filter(|t| *t == what).count();
            (count(refused), count(said))
        };
        assert_eq!(words("A broke.", "Couldn't save B."), (1, 1));
        assert_eq!(words("A broke.", "A broke."), (1, 1));
    }

    #[test]
    fn a_saved_lineup_round_trips_through_the_editor() {
        let saved = Lineup {
            id: Some("brim-1".to_owned()),
            map: "Ascent".to_owned(),
            agent: "Brimstone".to_owned(),
            title: "A Main".to_owned(),
            notes: Some("Jump throw".to_owned()),
            stand: Some([0.6, 0.5]),
            clip: Some(Clip {
                source: Some("https://example.com/v".to_owned()),
                from: Some(70.0),
                to: Some(77.5),
                volume: Some(60),
                file: Some("C:/clip.mp4".to_owned()),
                ..Clip::default()
            }),
            ..Lineup::default()
        };
        let mut draft = Draft::of(&saved);
        assert_eq!((draft.from.as_str(), draft.to.as_str()), ("1:10", "1:17.5"));
        assert_eq!(draft.cut, Some(("C:/clip.mp4".to_owned(), 7.5)));
        assert!(!draft.measure.wanted, "its source is fetched unasked");
        assert!(
            draft.clip().is_null(),
            "an untouched clip is sent to be cut"
        );
        draft.volume = 80.0;
        assert_eq!(draft.clip().get("volume").unwrap(), 80.0);
        draft.notes = "  \n".to_owned();
        assert_eq!(draft.sent().notes, None);
        assert_eq!(draft.sent().clip, None);
        assert!(draft.same_source());
        draft.source.clear();
        assert_eq!(draft.clip(), serde_json::json!({ "source": "" }));
        assert!(Draft::new("Ascent", None).clip().is_null());
        let uncut = Lineup {
            clip: saved.clip.clone().map(|c| Clip { file: None, ..c }),
            ..saved
        };
        assert!(!Draft::of(&uncut).clip().is_null());
    }

    #[test]
    fn the_showing_button_picks_wallbangs_or_lineups() {
        let lineup = |agent: &str, ability: &str| Lineup {
            id: Some(format!("{agent}-{ability}")),
            map: "Ascent".to_owned(),
            agent: agent.to_owned(),
            ability: Some(ability.to_owned()),
            title: ability.to_owned(),
            ..Lineup::default()
        };
        let atlas = overseer_core::Atlas {
            lineups: vec![lineup("Viper", "Snake Bite"), lineup(super::GUNS, "Rifle")],
            ..overseer_core::Atlas::default()
        };
        let mut view = super::View {
            map: Some("Ascent".to_owned()),
            ..super::View::default()
        };
        let titles = |view: &super::View| -> Vec<String> {
            view.shown(&atlas).iter().map(|l| l.title.clone()).collect()
        };
        assert_eq!(titles(&view), ["Rifle", "Snake Bite"]);
        view.showing = Some(view.showing().next());
        assert_eq!(titles(&view), ["Snake Bite"]);
        view.showing = Some(view.showing().next());
        assert_eq!(titles(&view), ["Rifle"]);
        view.showing = None;
        view.showing_by_default = crate::settings::Showing::Wallbangs;
        assert_eq!(titles(&view), ["Rifle"]);

        let mut draft = Draft::new("Ascent", Some(super::GUNS));
        draft.lineup.site = Some("A".to_owned());
        assert_eq!(draft.named(), "A Site Wallbang");
        draft.lineup.ability = Some("Sniper".to_owned());
        assert_eq!(draft.named(), "A Site Sniper Wallbang");
    }

    #[test]
    fn the_last_lineups_show_before_the_backend_answers() {
        let root =
            std::env::temp_dir().join(format!("overseer-kept-lineups-test-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        let mut first = Lineups {
            load: Load::Asking { id: 3, kept: None },
            ..Lineups::default()
        };
        first.answered(
            3,
            Ok(serde_json::json!({ "lineups": [{ "id": "b-1", "map": "Ascent", "agent": "Brimstone", "title": "A Main" }] })),
        );
        first.keep(&root);
        let mut next = Lineups::default();
        next.keep(&root);
        let Load::Have(atlas) = &next.load else {
            panic!("nothing kept from last time");
        };
        assert_eq!(atlas.lineups.len(), 1);
        let mut asking = Lineups {
            load: Load::Asking { id: 4, kept: None },
            ..Lineups::default()
        };
        asking.keep(&root);
        assert!(matches!(asking.load, Load::Asking { kept: Some(_), .. }));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_code_is_copied_whichever_screen_is_up() {
        let mut screen = Lineups::default();
        screen.view.copy = Some("a code".to_owned());
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            screen.tick(ui.ctx(), &offline(), true);
        });
        frame.textures_delta.clear();
        assert!(matches!(
            frame.platform_output.commands.as_slice(),
            [egui::OutputCommand::CopyText(code)] if code == "a code"
        ));
    }

    #[test]
    fn a_volume_between_two_steps_is_left_alone() {
        let mut volume = 33.0;
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::form::loudness(ui, &mut volume);
        });
        frame.textures_delta.clear();
        assert!((volume - 33.0_f32).abs() < f32::EPSILON);
    }

    #[test]
    fn an_open_form_keeps_its_map_through_a_list_without_it() {
        let mut view = super::View {
            map: Some("Ascent".to_owned()),
            ..super::View::default()
        };
        view.mode = Mode::Edit(Box::new(view.draft()));
        view.settle(&overseer_core::Atlas::default());
        assert_eq!(view.map.as_deref(), Some("Ascent"));
        view.mode = Mode::Browse;
        view.settle(&overseer_core::Atlas::default());
        assert_eq!(view.map, None);
    }
}
