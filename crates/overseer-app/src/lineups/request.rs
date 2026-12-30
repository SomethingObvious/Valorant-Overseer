//! What is asked of the backend about lineups, and what its answers change.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::Ui;
use overseer_core::{Atlas, Bridge, Drawing, Lineup};
use serde::Deserialize;

use super::clip::uncut;
use super::draft::{Draft, Measure, in_a_message};
use super::{FoundArchive, FoundImports, Lineups, Mode, View};

/// How long a drawing that couldn't be saved, or a first list that didn't
/// come, waits before it is asked for again.
const AGAIN: Duration = Duration::from_secs(5);
const UNREFRESHED: &str = "Couldn't refresh the lineups.";
pub(super) const UNCONNECTED: &str = "Overseer isn't connected to its backend.";

#[derive(Debug, Default)]
pub(super) enum Load {
    #[default]
    Idle,
    Asking {
        id: u64,
        kept: Option<Box<Atlas>>,
    },
    Have(Box<Atlas>),
    Refused(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Job {
    Save,
    Delete,
    Drawing,
    Share,
    Import,
    FindImport,
    ExportZip,
    Confirm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Request {
    Save,
    Delete,
    Measure,
    Watch,
    Share,
    ShareMap,
    Paste,
    FindImport,
    ImportZip,
    ExportZip,
    Confirm,
}

impl Lineups {
    pub(super) fn atlas(&self) -> Option<&Atlas> {
        match &self.load {
            Load::Have(atlas)
            | Load::Asking {
                kept: Some(atlas), ..
            } => Some(atlas),
            _ => None,
        }
    }

    pub(super) fn ask(&mut self, bridge: &Bridge) {
        self.view.landed.clear();
        self.view.list_again = None;
        let kept = match std::mem::take(&mut self.load) {
            Load::Have(atlas) => Some(atlas),
            Load::Asking { kept, .. } => kept,
            Load::Idle | Load::Refused(_) => None,
        };
        let id = bridge.ask("lineups", serde_json::json!({}));
        self.load = Load::Asking { id, kept };
    }

    pub(crate) fn waiting_on(&self, id: u64) -> bool {
        matches!(self.load, Load::Asking { id: waiting, .. } if waiting == id)
            || self.view.pending.is_some_and(|(waiting, _)| waiting == id)
            || [&self.view.measuring, &self.view.watching]
                .into_iter()
                .flatten()
                .any(|(waiting, _)| *waiting == id)
    }

    pub(crate) fn answered(&mut self, id: u64, result: Result<serde_json::Value, String>) {
        if let Load::Asking { id: waiting, .. } = self.load
            && waiting == id
        {
            let read = result.and_then(|value| {
                let atlas = Atlas::read(&value).map_err(|_| {
                    "The lineups came back in a shape this version can't read. Updating Overseer usually fixes this.".to_owned()
                })?;
                self.kept.write = Some(value.to_string());
                Ok(atlas)
            });
            if read.is_err() && !self.view.fresh {
                self.view.list_again = Some(Instant::now() + AGAIN);
            }
            if let (Err(why), Load::Asking { kept: Some(_), .. }) = (&read, &self.load) {
                self.view.said = Some((format!("{UNREFRESHED} {why}"), true));
                if let Load::Asking {
                    kept: Some(atlas), ..
                } = std::mem::take(&mut self.load)
                {
                    self.load = Load::Have(atlas);
                }
                self.view.landed.clear();
                return;
            }
            self.load = match read {
                Ok(mut atlas) => {
                    for (job, value) in std::mem::take(&mut self.view.landed) {
                        land(&mut atlas, job, &value);
                    }
                    self.view.fresh = true;
                    self.view.unsay(UNREFRESHED);
                    self.view.settle(&atlas);
                    // The backend goes on with these when it starts.
                    self.view.wait_for(atlas.lineups.iter());
                    Load::Have(Box::new(atlas))
                }
                Err(why) => Load::Refused(why),
            };
            return;
        }
        if let Some((_, source)) = self.view.measuring.take_if(|(waiting, _)| *waiting == id) {
            self.view.measured(&source, result);
            return;
        }
        if let Some((_, source)) = self.view.watching.take_if(|(waiting, _)| *waiting == id) {
            self.view.watched(&source, result);
            return;
        }
        let Some((waiting, job)) = self.view.pending else {
            return;
        };
        if waiting != id {
            return;
        }
        self.view.pending = None;
        let saving = self.view.saving.take();
        let drawing = self.view.drawings.out.take();
        match result {
            Err(why) => {
                self.view.deleting = None;
                if let Some((map, _)) = &drawing {
                    self.view.drawings.again = Some(Instant::now() + AGAIN);
                    self.view.drawings.refused = Some((map.clone(), why.clone()));
                }
                self.view.drawings.unsent(drawing);
                self.view.said = Some((self.view.reopen(saving, why), true));
            }
            Ok(value) => self.done(job, &value),
        }
    }

    pub(crate) fn reconnected(&mut self, bridge: &Bridge) {
        self.lost();
        self.ask(bridge);
    }

    /// Drops questions the socket lost, going back to what was showing. A
    /// lineup being saved goes back in its form, and a drawing is sent again.
    pub(super) fn lost(&mut self) {
        if let Load::Asking { kept, .. } = &mut self.load {
            let restored = kept.take().map_or(Load::Idle, Load::Have);
            self.load = restored;
        }
        let lost = self.view.measuring.take().is_some() | self.view.watching.take().is_some();
        if lost && let Mode::Edit(draft) = &mut self.view.mode {
            draft.measure.resume();
        }
        self.view.deleting = None;
        if let Some((_, job)) = self.view.pending.take() {
            let saving = self.view.saving.take();
            let drawing = self.view.drawings.out.take();
            self.view.drawings.unsent(drawing);
            if job != Job::Drawing {
                let why = "The backend stopped before it answered. Try again.".to_owned();
                self.view.said = Some((self.view.reopen(saving, why), true));
            }
        }
    }

    fn done(&mut self, job: Job, value: &serde_json::Value) {
        let view = &mut self.view;
        let added = if job == Job::Import {
            added(value)
        } else {
            Vec::new()
        };
        let saved = matches!(job, Job::Save | Job::Confirm)
            .then(|| Lineup::deserialize(value).ok())
            .flatten();
        let later = view.wait_for(added.iter().chain(&saved));
        if later {
            view.polled = None;
        }
        match job {
            Job::Save => {
                let title = saved.as_ref().map_or("the lineup", |l| l.title.as_str());
                let title = in_a_message(title);
                let later = if later {
                    " Its clip plays once it's cut."
                } else {
                    ""
                };
                view.said = Some((format!("Saved {title}.{later}"), false));
            }
            Job::Delete => {
                let gone = view.deleting.take();
                if view.selected == gone {
                    view.selected = None;
                }
                view.said = Some(("Deleted.".to_owned(), false));
            }
            Job::Share | Job::Import => {
                let said = value.get("said").and_then(serde_json::Value::as_str);
                view.said = said.map(|s| (s.to_owned(), false));
                let text = |key| value.get(key).and_then(serde_json::Value::as_str);
                if job == Job::Share {
                    view.copy = text("code").map(ToOwned::to_owned);
                } else if let Some(map) = text("map")
                    && matches!(view.mode, Mode::Browse)
                {
                    view.map = Some(map.to_owned());
                    view.selected = None;
                }
            }
            Job::Drawing => {
                let map = value.get("map").and_then(serde_json::Value::as_str);
                if let Some((_, why)) = view.drawings.refused.take_if(|(of, _)| map == Some(of)) {
                    view.unsay(&why);
                }
            }
            Job::FindImport => finish_find_import(view, value),
            Job::ExportZip => {
                let said = value.get("said").and_then(serde_json::Value::as_str);
                view.said = said.map(|s| (s.to_owned(), false));
                if let Some(folder) = value.get("folder").and_then(serde_json::Value::as_str) {
                    view.saved_to = Some(PathBuf::from(folder));
                }
            }
            Job::Confirm => {}
        }
        match &mut self.load {
            Load::Have(atlas) => land(atlas, job, value),
            Load::Asking { kept, .. } => {
                if let Some(atlas) = kept {
                    land(atlas, job, value);
                }
                self.view.landed.push((job, value.clone()));
            }
            Load::Idle | Load::Refused(_) => {}
        }
    }

    pub(super) fn poll(&mut self, ui: &Ui, bridge: &Bridge, live: bool) {
        if self.view.cutting.is_empty() || !live {
            return;
        }
        let now = ui.input(|i| i.time);
        let (mut began, last) = *self.view.polled.get_or_insert((now, now));
        let asking = matches!(self.load, Load::Asking { .. });
        // Nothing asked while this screen was away, so that time isn't waiting.
        if now - last > AWAY {
            began = now;
        }
        if now - began > POLL_FOR && !asking {
            self.view.cutting.clear();
            self.view.polled = None;
            return;
        }
        if now - last >= POLL && !asking {
            self.view.polled = Some((began, now));
            self.ask(bridge);
        }
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(POLL));
    }

    /// Asks again for the first list since launch after it failed, since
    /// nothing can be edited or drawn until it comes.
    pub(super) fn list_again(&mut self, ui: &Ui, bridge: &Bridge, live: bool) {
        let Some(at) = self.view.list_again.filter(|_| live) else {
            return;
        };
        let left = at.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.ask(bridge);
        } else {
            ui.ctx().request_repaint_after(left);
        }
    }

    pub(super) fn send(&mut self, bridge: &Bridge, live: bool, request: Request) {
        let view = &mut self.view;
        if let (Mode::Edit(draft), Request::Save) = (&mut view.mode, request) {
            draft.refused = None;
            draft.give_id();
        }
        if !live {
            view.said = Some((UNCONNECTED.to_owned(), true));
            return;
        }
        if let (Mode::Edit(draft), Request::Measure) = (&mut view.mode, request) {
            let source = draft.source.trim().to_owned();
            draft.measure = Measure {
                of: source.clone(),
                asking: true,
                ..Measure::default()
            };
            let id = bridge.ask("lineup_probe", serde_json::json!({ "source": &source }));
            view.measuring = Some((id, source));
            return;
        }
        if let (Mode::Edit(draft), Request::Watch) = (&mut view.mode, request) {
            draft.measure.fetching = true;
            let source = draft.measure.of.clone();
            let id = bridge.ask("lineup_watch", serde_json::json!({ "source": &source }));
            view.watching = Some((id, source));
            return;
        }
        if view.pending.is_some() {
            view.said = Some((
                "Overseer is still on the last one. Try again once it's done.".to_owned(),
                true,
            ));
            return;
        }
        let Some((name, params, job)) = job_payload(view, request) else {
            return;
        };
        if matches!(job, Job::Save | Job::Delete) {
            // Ends the player's ffmpeg, which has the clip open, before the
            // backend replaces or deletes it.
            view.player = None;
        }
        if job == Job::Delete {
            view.deleting.clone_from(&view.selected);
        }
        view.pending = Some((bridge.ask(name, params), job));
        view.said = match job {
            Job::Import => Some(("Importing lineups.".to_owned(), false)),
            Job::FindImport => Some(("Looking for new lineup zips.".to_owned(), false)),
            Job::ExportZip => Some(("Exporting all lineups.".to_owned(), false)),
            _ => None,
        };
        view.confirm = None;
        if job == Job::Save
            && let Mode::Edit(draft) = std::mem::take(&mut view.mode)
        {
            view.said = Some((format!("Saving {}.", draft.called()), false));
            view.saving = Some(draft);
        }
    }
}

fn finish_find_import(view: &mut View, value: &serde_json::Value) {
    let found: Vec<FoundArchive> = value
        .get("candidates")
        .and_then(|list| serde_json::from_value(list.clone()).ok())
        .unwrap_or_default();
    view.said = None;
    view.found_imports = if found.is_empty() {
        FoundImports::Browse
    } else {
        FoundImports::List(found)
    };
}

fn job_payload(
    view: &mut View,
    request: Request,
) -> Option<(&'static str, serde_json::Value, Job)> {
    let map = view.map.clone().unwrap_or_default();
    let picked = serde_json::json!({ "map": map, "id": view.selected });
    let out = match (&view.mode, request) {
        (Mode::Edit(draft), Request::Save) => (
            "lineup_save",
            serde_json::json!({
                "lineup": draft.sent(),
                "clip": draft.clip(),
                "small": view.slow,
            }),
            Job::Save,
        ),
        (_, Request::Delete) => ("lineup_delete", picked, Job::Delete),
        (_, Request::Confirm) => ("lineup_confirm", picked, Job::Confirm),
        (_, Request::Share) => (
            "lineup_export",
            serde_json::json!({ "ids": [view.selected] }),
            Job::Share,
        ),
        (_, Request::ShareMap) => (
            "lineup_export",
            serde_json::json!({ "map": map }),
            Job::Share,
        ),
        (_, Request::Paste) => (
            "lineup_import",
            serde_json::json!({ "code": view.pasted.take(), "small": view.slow }),
            Job::Import,
        ),
        (_, Request::FindImport) => ("lineup_find_import", serde_json::json!({}), Job::FindImport),
        (_, Request::ImportZip) => (
            "lineup_import_zip",
            serde_json::json!({
                "path": view.import_zip.take().map(|p| p.to_string_lossy().into_owned()),
                "small": view.slow,
            }),
            Job::Import,
        ),
        (_, Request::ExportZip) => (
            "lineup_export_zip",
            serde_json::json!({
                "path": view.export_zip.take().map(|p| p.to_string_lossy().into_owned()),
            }),
            Job::ExportZip,
        ),
        _ => return None,
    };
    Some(out)
}

const POLL: f64 = 2.0;
const POLL_FOR: f64 = 900.0;
const AWAY: f64 = 60.0;

impl View {
    fn wait_for<'a>(&mut self, lineups: impl Iterator<Item = &'a Lineup>) -> bool {
        let mut waiting = false;
        for id in lineups
            .filter(|l| l.clip.as_ref().is_some_and(uncut))
            .filter_map(|l| l.id.as_ref())
        {
            waiting = true;
            if !self.cutting.contains(id) {
                self.cutting.push(id.clone());
                self.polled = None;
            }
        }
        waiting
    }

    /// Takes a red message back once what it says is over, if it still shows.
    pub(super) fn unsay(&mut self, start: &str) {
        self.said
            .take_if(|(text, failed)| *failed && text.starts_with(start));
    }

    /// Brings a refused lineup's form back, once any other one is closed, and
    /// returns what to say about it now.
    fn reopen(&mut self, saving: Option<Box<Draft>>, why: String) -> String {
        let Some(mut draft) = saving else {
            return why;
        };
        draft.refused = Some(why.clone());
        draft.opened = draft.in_doubt();
        if matches!(self.mode, Mode::Browse) {
            self.put_back(draft);
            why
        } else {
            let said = format!("Couldn't save {}. {why}", draft.called());
            self.failed.push(*draft);
            said
        }
    }

    fn put_back(&mut self, mut draft: Box<Draft>) {
        draft.measure.resume();
        self.map = Some(draft.lineup.map.clone());
        self.mode = Mode::Edit(draft);
    }

    pub(super) fn reopen_failed(&mut self) {
        if matches!(self.mode, Mode::Browse) && !self.failed.is_empty() {
            let draft = self.failed.remove(0);
            // The form says why itself.
            self.unsay(&format!("Couldn't save {}.", draft.called()));
            self.put_back(Box::new(draft));
        }
    }

    /// The open form's measure, when it is still for `source`.
    fn measure_of(&mut self, source: &str) -> Option<&mut Measure> {
        match &mut self.mode {
            Mode::Edit(draft) if draft.measure.of == source => Some(&mut draft.measure),
            _ => None,
        }
    }

    fn measured(&mut self, source: &str, result: Result<serde_json::Value, String>) {
        let Some(measure) = self.measure_of(source) else {
            return;
        };
        measure.asking = false;
        match result {
            Ok(value) => {
                measure.length = value
                    .get("length")
                    .and_then(serde_json::Value::as_f64)
                    .filter(|l| *l > 0.0);
            }
            Err(why) => measure.failed = Some(why),
        }
    }

    fn watched(&mut self, source: &str, result: Result<serde_json::Value, String>) {
        let Some(measure) = self.measure_of(source) else {
            return;
        };
        measure.fetching = false;
        match result {
            Ok(value) => {
                measure.file = value
                    .get("file")
                    .and_then(serde_json::Value::as_str)
                    .map(ToOwned::to_owned);
            }
            Err(why) => measure.failed = Some(why),
        }
    }
}

fn added(value: &serde_json::Value) -> Vec<Lineup> {
    value
        .get("added")
        .and_then(|a| serde_json::from_value(a.clone()).ok())
        .unwrap_or_default()
}

/// Puts what the backend answered to `job` into a list.
fn land(atlas: &mut Atlas, job: Job, value: &serde_json::Value) {
    match job {
        Job::Save | Job::Confirm => {
            if let Ok(saved) = Lineup::deserialize(value) {
                replace(&mut atlas.lineups, saved);
            }
        }
        Job::Delete => {
            let gone = value.get("deleted").and_then(serde_json::Value::as_str);
            atlas.lineups.retain(|l| l.id.as_deref() != gone);
        }
        Job::Drawing => {
            let map = value.get("map").and_then(serde_json::Value::as_str);
            let kept = value
                .get("shapes")
                .and_then(|s| serde_json::from_value::<Vec<Drawing>>(s.clone()).ok());
            if let (Some(map), Some(kept)) = (map, kept) {
                atlas.unread.remove(map);
                atlas.drawings.insert(map.to_owned(), kept);
            }
        }
        Job::Import => {
            for lineup in added(value) {
                replace(&mut atlas.lineups, lineup);
            }
            if let Some(drawn) = value.get("drawings").and_then(serde_json::Value::as_object) {
                for (map, raw_shapes) in drawn {
                    if let Ok(shapes) = serde_json::from_value::<Vec<Drawing>>(raw_shapes.clone()) {
                        atlas.unread.remove(map);
                        atlas.drawings.insert(map.clone(), shapes);
                    }
                }
            }
        }
        Job::Share | Job::FindImport | Job::ExportZip => {}
    }
}

fn replace(lineups: &mut Vec<Lineup>, lineup: Lineup) {
    lineups.retain(|l| l.id != lineup.id);
    lineups.push(lineup);
}

#[cfg(test)]
mod tests {
    use super::Load;
    use crate::lineups::draft::Draft;
    use crate::lineups::{Lineups, Mode, offline};
    use overseer_core::{Clip, Lineup};

    #[test]
    fn a_save_lands_in_the_list_or_says_why_not() {
        let mut screen = Lineups {
            load: Load::Have(Box::default()),
            ..Lineups::default()
        };
        screen.view.mode = Mode::Edit(Box::new(Draft::new("Ascent", None)));
        screen.view.pending = Some((7, super::Job::Save));
        screen.answered(7, Err("A lineup needs a title and an agent.".to_owned()));
        assert!(matches!(screen.view.mode, Mode::Edit(_)));
        assert!(screen.view.said.as_ref().unwrap().1);

        if let Mode::Edit(draft) = std::mem::take(&mut screen.view.mode) {
            screen.view.saving = Some(draft);
        }
        screen.view.pending = Some((8, super::Job::Save));
        screen.answered(
            8,
            Ok(serde_json::json!({ "id": "b-1", "map": "Ascent", "agent": "Brimstone", "title": "A Main" })),
        );
        let Load::Have(atlas) = &screen.load else {
            panic!("the atlas went away");
        };
        assert_eq!(atlas.lineups.len(), 1);
        assert_eq!(screen.view.selected, None, "the list, with nothing picked");
        assert!(matches!(screen.view.mode, Mode::Browse));

        screen.view.mode = Mode::Browse;
        screen.view.saving = Some(Box::new(Draft::new("Ascent", Some("Viper"))));
        screen.view.pending = Some((9, super::Job::Save));
        screen.answered(9, Err("yt-dlp couldn't download that video.".to_owned()));
        assert!(matches!(screen.view.mode, Mode::Edit(_)));
    }

    #[test]
    fn a_failed_refresh_keeps_the_lineups_on_screen() {
        let mut screen = Lineups {
            load: Load::Asking {
                id: 30,
                kept: Some(Box::default()),
            },
            ..Lineups::default()
        };
        screen.answered(30, Err("The backend went away.".to_owned()));
        assert!(
            matches!(screen.load, Load::Have(_)),
            "the lineups went away"
        );
        assert!(
            screen.view.said.as_ref().is_some_and(|s| s.1),
            "it didn't say so"
        );

        screen.load = Load::Asking { id: 31, kept: None };
        screen.answered(31, Err("The backend went away.".to_owned()));
        assert!(matches!(screen.load, Load::Refused(_)));
    }

    #[test]
    fn a_save_that_lands_while_the_list_reloads_still_shows() {
        let mut screen = Lineups {
            load: Load::Asking { id: 20, kept: None },
            ..Lineups::default()
        };
        screen.view.said = Some(("Saving A Main.".to_owned(), false));
        screen.view.pending = Some((21, super::Job::Save));
        screen.answered(
            21,
            Ok(serde_json::json!({ "id": "b-1", "map": "Ascent", "agent": "Brimstone", "title": "A Main" })),
        );
        assert_eq!(
            screen.view.said.as_ref().map(|s| s.0.as_str()),
            Some("Saved A Main.")
        );
        screen.answered(20, Ok(serde_json::json!({ "lineups": [] })));
        let Load::Have(atlas) = &screen.load else {
            panic!("the list didn't come back");
        };
        assert_eq!(atlas.lineups.len(), 1, "the saved lineup is missing");
    }

    fn have(screen: &Lineups) -> &overseer_core::Atlas {
        let Load::Have(atlas) = &screen.load else {
            panic!("the list didn't come back");
        };
        atlas
    }

    #[test]
    fn what_lands_while_the_list_reloads_stays() {
        let old = serde_json::json!({
            "lineups": [{ "id": "a", "map": "Ascent", "agent": "Viper", "title": "Old" }],
        });
        let kept: overseer_core::Atlas = serde_json::from_value(old.clone()).unwrap();
        let mut screen = Lineups {
            load: Load::Asking {
                id: 1,
                kept: Some(Box::new(kept)),
            },
            ..Lineups::default()
        };
        screen.view.selected = Some("other".to_owned());
        screen.view.deleting = Some("a".to_owned());
        for (id, job, value) in [
            (2, super::Job::Delete, serde_json::json!({ "deleted": "a" })),
            (
                3,
                super::Job::Drawing,
                serde_json::json!({ "map": "Ascent", "shapes": [{ "kind": "rect" }] }),
            ),
            (
                4,
                super::Job::Import,
                serde_json::json!({ "said": "Added.", "added": [{ "id": "c", "map": "Bind", "agent": "Sova", "title": "New" }] }),
            ),
        ] {
            screen.view.pending = Some((id, job));
            screen.answered(id, Ok(value));
        }
        screen.answered(1, Ok(old));
        let ids: Vec<_> = have(&screen)
            .lineups
            .iter()
            .map(|l| l.id.as_deref())
            .collect();
        assert_eq!(ids, [Some("c")]);
        assert_eq!(
            have(&screen).drawings.get("Ascent").map(Vec::len),
            Some(1),
            "the drawing is missing"
        );
        assert!(screen.view.fresh);
    }

    #[test]
    fn a_save_that_lands_before_the_reload_fails_still_shows() {
        let mut screen = Lineups {
            load: Load::Asking {
                id: 1,
                kept: Some(Box::default()),
            },
            ..Lineups::default()
        };
        screen.view.pending = Some((2, super::Job::Save));
        screen.answered(
            2,
            Ok(serde_json::json!({ "id": "b-1", "map": "Ascent", "agent": "Brimstone", "title": "A Main" })),
        );
        screen.answered(1, Err("The backend went away.".to_owned()));
        assert_eq!(have(&screen).lineups.len(), 1);
        assert!(!screen.view.fresh);
    }

    #[test]
    fn deleting_one_keeps_another_that_was_picked_since() {
        let mut screen = Lineups {
            load: Load::Have(Box::default()),
            ..Lineups::default()
        };
        screen.view.deleting = Some("a".to_owned());
        screen.view.selected = Some("b".to_owned());
        screen.view.pending = Some((1, super::Job::Delete));
        screen.answered(1, Ok(serde_json::json!({ "deleted": "a" })));
        assert_eq!(screen.view.selected.as_deref(), Some("b"));
    }

    #[test]
    fn a_refused_save_comes_back_on_its_own_map_with_its_reason() {
        let mut screen = Lineups {
            load: Load::Have(Box::default()),
            ..Lineups::default()
        };
        screen.view.map = Some("Bind".to_owned());
        let mut refused = Draft::new("Ascent", Some("Viper"));
        refused.measure.asking = true;
        screen.view.saving = Some(Box::new(refused));
        screen.view.pending = Some((1, super::Job::Save));
        screen.answered(1, Err("The disk is full.".to_owned()));
        assert_eq!(screen.view.map.as_deref(), Some("Ascent"));
        let Mode::Edit(draft) = &screen.view.mode else {
            panic!("the form didn't come back");
        };
        assert_eq!(draft.refused.as_deref(), Some("The disk is full."));
        assert!(draft.measure.wanted, "it waits for an answer that is lost");

        let mut second = Draft::new("Haven", Some("Sova"));
        second.lineup.title = "Hall".to_owned();
        screen.view.saving = Some(Box::new(second));
        screen.view.pending = Some((2, super::Job::Save));
        screen.answered(2, Err("The disk is full.".to_owned()));
        assert_eq!(
            screen.view.said.as_ref().map(|s| s.0.as_str()),
            Some("Couldn't save Hall. The disk is full.")
        );
        assert!(screen.unfinished().any());
        screen.view.mode = Mode::Browse;
        screen.view.reopen_failed();
        assert_eq!(screen.view.map.as_deref(), Some("Haven"));
        assert!(screen.view.said.is_none(), "the form says it too");
    }

    #[test]
    fn a_form_comes_back_as_soon_as_the_backend_is_gone() {
        let mut screen = Lineups {
            load: Load::Have(Box::default()),
            ..Lineups::default()
        };
        screen.view.saving = Some(Box::new(Draft::new("Ascent", Some("Viper"))));
        screen.view.pending = Some((1, super::Job::Save));
        screen.tick(&egui::Context::default(), &offline(), false);
        assert!(matches!(screen.view.mode, Mode::Edit(_)));
        assert!(screen.view.saving.is_none() && screen.view.pending.is_none());

        let Mode::Edit(draft) = &mut screen.view.mode else {
            panic!("the form didn't come back");
        };
        draft.measure.length = Some(3600.0);
        draft.measure.fetching = true;
        screen.view.said = None;
        screen.view.watching = Some((2, String::new()));
        screen.view.drawings.out = Some(("Bind".to_owned(), Vec::new()));
        screen.view.pending = Some((3, super::Job::Drawing));
        screen.tick(&egui::Context::default(), &offline(), false);
        assert!(screen.view.drawings.unsaved.contains_key("Bind"));
        assert_eq!(screen.view.said, None, "a drawing is sent again by itself");
        let Mode::Edit(draft) = &screen.view.mode else {
            panic!("the form closed");
        };
        assert_eq!(draft.measure.length, Some(3600.0), "the trim bar went");
        assert!(!draft.measure.fetching, "nothing asks for the copy again");
    }

    #[test]
    fn a_first_list_that_failed_is_asked_for_again() {
        let mut screen = Lineups {
            load: Load::Asking {
                id: 1,
                kept: Some(Box::default()),
            },
            ..Lineups::default()
        };
        screen.answered(1, Err("A file is locked.".to_owned()));
        assert!(screen.view.list_again.is_some());

        screen.load = Load::Asking { id: 2, kept: None };
        screen.answered(
            2,
            Ok(serde_json::json!({ "lineups": [
                { "id": "a", "clip": { "source": "https://localhost/v" } },
                { "id": "b", "clip": { "source": "https://localhost/v", "failed": "Gone." } },
                { "id": "c", "clip": { "source": "https://localhost/v", "file": "C:/c.mp4" } },
            ] })),
        );
        assert_eq!(screen.view.cutting, ["a"], "waits for the clips being cut");
        assert_eq!(screen.view.said, None, "the refresh worked");

        screen.view.said = Some((super::UNCONNECTED.to_owned(), true));
        screen.tick(&egui::Context::default(), &offline(), true);
        assert_eq!(screen.view.said, None, "it is connected");
    }

    #[test]
    fn a_drawing_that_is_kept_in_the_end_takes_its_message_back() {
        let mut screen = Lineups {
            load: Load::Have(Box::default()),
            ..Lineups::default()
        };
        let answer = |screen: &mut Lineups, result| {
            screen.view.drawings.out = Some(("Ascent".to_owned(), Vec::new()));
            screen.view.pending = Some((1, super::Job::Drawing));
            screen.answered(1, result);
        };
        answer(&mut screen, Err("The disk is full.".to_owned()));
        assert!(screen.view.said.is_some());
        answer(
            &mut screen,
            Ok(serde_json::json!({ "map": "Ascent", "shapes": [] })),
        );
        assert_eq!(screen.view.said, None);
    }

    #[test]
    fn after_a_lost_answer_the_clip_is_always_sent() {
        let came_back = |draft: Draft| {
            let mut view = crate::lineups::View::default();
            view.reopen(Some(Box::new(draft)), "The backend stopped.".to_owned());
            let Mode::Edit(draft) = view.mode else {
                panic!("the form didn't come back");
            };
            draft
        };
        let fresh = Draft::new("Ascent", Some("Viper"));
        assert!(fresh.clip().is_null());
        let none = serde_json::json!({ "source": "" });
        assert_eq!(came_back(fresh).clip(), none);

        let saved = Lineup {
            id: Some("a".to_owned()),
            clip: Some(Clip {
                source: Some("https://localhost/v".to_owned()),
                from: Some(70.0),
                to: Some(77.0),
                file: Some("a.mp4".to_owned()),
                ..Clip::default()
            }),
            ..Lineup::default()
        };
        let mut draft = Draft::of(&saved);
        assert!(draft.clip().is_null() && !draft.cuts() && !draft.started());
        "1:20".clone_into(&mut draft.to);
        assert!(draft.cuts());
        "1:17".clone_into(&mut draft.to);
        let sent = came_back(draft);
        assert_eq!(sent.clip(), sent.typed_clip(), "1:20 may be what was kept");
        assert!(sent.same_source(), "its old clip still plays");
        assert!(sent.cuts() && !sent.cuts_anew(&saved));
        assert!(sent.started());
    }

    #[test]
    fn an_answer_for_an_old_link_is_left_out() {
        let mut screen = Lineups::default();
        let mut draft = Draft::new("Ascent", None);
        draft.measure.of = "new".to_owned();
        draft.measure.asking = true;
        screen.view.mode = Mode::Edit(Box::new(draft));
        screen.view.measuring = Some((1, "old".to_owned()));
        screen.view.watching = Some((2, "old".to_owned()));
        screen.answered(1, Err("No video there.".to_owned()));
        screen.answered(2, Ok(serde_json::json!({ "file": "C:/old.mp4" })));
        let Mode::Edit(draft) = &screen.view.mode else {
            panic!("the form should still be open");
        };
        assert!(draft.measure.asking);
        assert_eq!((&draft.measure.failed, &draft.measure.file), (&None, &None));
    }

    #[test]
    fn a_refused_drawing_waits_before_it_is_sent_again() {
        let mut screen = Lineups {
            load: Load::Have(Box::default()),
            ..Lineups::default()
        };
        screen.view.drawings.out = Some(("Ascent".to_owned(), Vec::new()));
        screen.view.pending = Some((1, super::Job::Drawing));
        screen.answered(1, Err("The disk is full.".to_owned()));
        assert!(screen.view.drawings.again.is_some());
        assert!(screen.unfinished().any(), "the drawing was let go of");
    }

    #[test]
    fn archive_find_and_import_update_the_screen() {
        let mut screen = Lineups {
            load: Load::Have(Box::default()),
            ..Lineups::default()
        };
        screen.view.pending = Some((1, super::Job::FindImport));
        screen.answered(1, Ok(serde_json::json!({ "candidates": [] })));
        assert!(matches!(
            screen.view.found_imports,
            super::FoundImports::Browse
        ));

        screen.view.found_imports = super::FoundImports::None;
        screen.view.pending = Some((2, super::Job::FindImport));
        screen.answered(
            2,
            Ok(serde_json::json!({
                "candidates": [{
                    "path": "C:/Downloads/friend.zip",
                    "name": "friend.zip",
                    "where": "Downloads",
                    "newLineups": 2,
                    "newMedia": 0,
                    "newDrawings": 1,
                    "maps": ["Ascent"]
                }]
            })),
        );
        assert!(matches!(
            &screen.view.found_imports,
            super::FoundImports::List(list) if list.len() == 1
        ));

        screen.view.pending = Some((3, super::Job::Import));
        screen.answered(
            3,
            Ok(serde_json::json!({
                "added": [{ "id": "b-1", "map": "Ascent", "agent": "Brimstone", "title": "A Default" }],
                "drawings": {
                    "Ascent": [{ "kind": "circle", "colour": "#FF4655", "a": [0.4, 0.4], "b": [0.5, 0.5] }]
                },
                "said": "Imported 1 lineup from friend.zip."
            })),
        );
        let Load::Have(atlas) = &screen.load else {
            panic!("atlas should stay loaded");
        };
        assert_eq!(atlas.lineups.len(), 1);
        assert_eq!(atlas.drawings.get("Ascent").map(Vec::len), Some(1));
    }
}
