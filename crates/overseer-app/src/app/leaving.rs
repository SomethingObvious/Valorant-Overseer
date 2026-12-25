//! What is saved while the window is open and as it closes.

use std::time::Duration;

use super::Overseer;
use crate::lineups::Unfinished;
use crate::notes::{self, About};
use crate::settings;

/// How long after a refused close another one goes through, in seconds.
/// Setup asks again after eight, and that isn't the player's answer.
const LEAVING: f64 = 6.0;
/// How long the words are up before a close answers them, which is longer
/// than a double click or the wait before a held key repeats.
const READ: f64 = 1.2;
/// How long after the last key or click what it changed is saved.
const SETTLED: f64 = 1.0;
/// How long until a save that failed is tried again.
const AGAIN: f64 = 5.0;

/// Has what was unfinished in Lineups, for the next launch.
pub(super) const UNFINISHED: &str = "unfinished.json";

/// How the footer's words about a failed save start, and how they end when a
/// close was refused for it.
const UNSAVED: &str = "Couldn't save your ";
const ANYWAY: &str = "Close again to leave without them";

#[derive(Debug, Default)]
pub(super) struct Leaving {
    /// When to save next, once whatever is being typed stops.
    due: Option<f64>,
    focused: bool,
    /// What was on its way in Lineups in the last frame.
    sent: crate::lineups::OnItsWay,
}

/// The words for what couldn't be saved.
fn unsaved(mut lost: Vec<&str>) -> String {
    lost.dedup();
    let what = match lost.as_slice() {
        [one, two] => format!("{one} and {two}"),
        [others @ .., end] if !others.is_empty() => format!("{}, and {end}", others.join(", ")),
        _ => lost.concat(),
    };
    format!("{UNSAVED}{what}")
}

/// Whether this close is for the Uninstall button, or answers the refusal of
/// one that was.
fn uninstalling(ctx: &egui::Context) -> bool {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.remove_temp::<f64>(egui::Id::new(crate::view::UNINSTALL)))
        .is_some_and(|at| now - at < LEAVING)
}

impl Overseer {
    /// Saves the notes, the settings, and whatever is unfinished in Lineups,
    /// and gives back what isn't on disk, with its file.
    pub(super) fn keep_all(&self) -> Vec<(&'static str, std::path::PathBuf)> {
        // A test has no folder.
        if self.root.as_os_str().is_empty() {
            return Vec::new();
        }
        let [players, games] = [About::Players, About::Games].map(|a| notes::path(&self.root, a));
        let app = settings::path(&self.root);
        let drafts = self.unfinished_file();
        let unfinished = self.lineups.unfinished();
        [
            (settings::write(&players, &self.notes), "notes", players),
            (settings::write(&games, &self.history.notes), "notes", games),
            (settings::write(&app, &self.settings), "settings", app),
            (
                settings::write(&drafts, &unfinished),
                "lineup drafts",
                drafts,
            ),
        ]
        .into_iter()
        .filter_map(|(kept, name, file)| (!kept).then_some((name, file)))
        .collect()
    }

    fn unfinished_file(&self) -> std::path::PathBuf {
        self.root.join(".overseer").join(UNFINISHED)
    }

    /// Opens what the last window had unfinished.
    pub(crate) fn resumed(mut self) -> Self {
        let left: Unfinished = settings::read_or_set_aside(&self.unfinished_file());
        if self.lineups.take_back(left) {
            self.flip_lineups();
        }
        self
    }

    /// Reads that file later when it couldn't be at launch, and says whether
    /// it did. The form shows once Lineups is open.
    pub(super) fn resume_again(&mut self) -> bool {
        let read = settings::read_again::<Unfinished>(&self.unfinished_file());
        read.is_some_and(|(used, left)| {
            // A broken file is used before it can be repaired.
            let [used, now] = [&used, &left].map(serde_json::to_value);
            if used.ok() != now.ok() {
                self.lineups.take_back(left);
            }
            true
        })
    }

    /// Saves everything, and says what couldn't be until it is. A file that is
    /// being kept off has a notice of its own, with the reason.
    pub(super) fn save_all(&mut self, ctx: &egui::Context) {
        self.leaving.due = None;
        let lost = self.keep_all();
        if lost.is_empty() {
            self.said.take_if(|(words, ..)| words.starts_with(UNSAVED));
            return;
        }
        let now = ctx.input(|i| i.time);
        self.leaving.due = Some(now + AGAIN);
        ctx.request_repaint_after(Duration::from_secs_f64(AGAIN));
        let asking = self
            .said
            .as_ref()
            .is_some_and(|(words, at, _)| words.ends_with(ANYWAY) && now - at < LEAVING);
        let untold: Vec<_> = lost
            .into_iter()
            .filter_map(|(name, file)| settings::may_write(&file).then_some(name))
            .collect();
        if !asking && !untold.is_empty() {
            let words = format!("{}. The drive is full or a file is in use", unsaved(untold));
            self.said = Some((words, now, AGAIN + 1.0));
        }
    }

    /// Notes that something was typed or clicked, to save it once that stops.
    pub(super) fn touched(&mut self, ctx: &egui::Context) {
        let touched = ctx.input(|i| {
            i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Cut
                        | egui::Event::Ime(_)
                        | egui::Event::Key { .. }
                        | egui::Event::PointerButton { .. }
                )
            })
        });
        if touched {
            self.leaving.due = Some(ctx.input(|i| i.time) + SETTLED);
        }
    }

    /// Saves soon after a change, and at once as the window loses the focus
    /// or a lineup is sent, is answered, or takes a picture in.
    /// Windows can shut down without asking a window to close.
    pub(super) fn save_soon(&mut self, ctx: &egui::Context) {
        let (now, focused) =
            ctx.input(|i| (i.time, i.viewport().focused.unwrap_or(self.leaving.focused)));
        let went = std::mem::replace(&mut self.leaving.focused, focused) && !focused;
        let sent = self.lineups.on_its_way();
        let was = std::mem::replace(&mut self.leaving.sent, sent);
        if was.request != sent.request {
            self.leaving.due = Some(now + SETTLED);
        }
        let moved = (was.lineup, was.pictures) != (sent.lineup, sent.pictures);
        if went || moved || self.leaving.due.is_some_and(|at| now >= at) {
            self.save_all(ctx);
        } else if let Some(at) = self.leaving.due {
            ctx.request_repaint_after(Duration::from_secs_f64(at - now));
        }
    }

    /// Saves everything and lets the window close. It is refused only when
    /// something couldn't be saved, and then once.
    pub(super) fn closing(&mut self, ctx: &egui::Context) {
        let (now, ours, overlays) = ctx.input(|i| {
            let mut others = i.raw.viewports.iter();
            let overlays =
                others.any(|(id, about)| *id != egui::ViewportId::ROOT && about.close_requested());
            (i.time, i.viewport().close_requested(), overlays)
        });
        if !ours {
            // Windows gives setup whichever window is on top.
            if overlays {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        // One held open at launch may be free by now.
        if settings::kept_off() {
            self.read_held(ctx);
        }
        let lost: Vec<_> = self.keep_all().into_iter().map(|(name, _)| name).collect();
        let safe = lost.is_empty();
        let words = format!("{}. {ANYWAY}", unsaved(lost));
        // Only a close that comes while the words are up answers them.
        let asked = self
            .said
            .as_ref()
            .filter(|(said, at, _)| *said == words && now - at < LEAVING)
            .map(|(_, at, _)| *at);
        if !safe && asked.is_none_or(|at| now - at < READ) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // It would cover the words.
            self.lineups.leave_fullscreen();
            self.said = Some((words, asked.unwrap_or(now), LEAVING));
            self.leaving.due = Some(now + LEAVING);
            Self::reveal(ctx, true);
            return;
        }
        if uninstalling(ctx) && !crate::view::open_uninstaller(&self.root) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.say(ctx, "Windows didn't open the uninstaller");
            return;
        }
        crate::CLOSED.store(true, std::sync::atomic::Ordering::Relaxed);
        self.lineups.leave();
        self.door = None;
    }
}

/// A crash in the drawing drops the window without asking it to close.
impl Drop for Overseer {
    fn drop(&mut self) {
        let _lost = self.keep_all();
    }
}

#[cfg(test)]
mod tests {
    use super::{uninstalling, unsaved};

    #[test]
    fn only_a_close_soon_after_the_button_uninstalls() {
        let ctx = egui::Context::default();
        let pressed = |at: f64| {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(crate::view::UNINSTALL), at));
        };
        assert!(!uninstalling(&ctx));
        pressed(-5.0);
        assert!(uninstalling(&ctx));
        assert!(!uninstalling(&ctx), "asked once");
        pressed(-60.0);
        assert!(!uninstalling(&ctx), "a later close is only a close");
    }

    fn window(root: &std::path::Path) -> super::Overseer {
        let settings = crate::settings::Settings::default();
        let mut app = super::super::testing(&overseer_core::Board::default(), 0, &settings);
        root.clone_into(&mut app.root);
        app
    }

    fn tick(
        app: &mut super::Overseer,
        ctx: &egui::Context,
        about: Vec<(egui::ViewportId, egui::ViewportInfo)>,
    ) -> Vec<egui::ViewportCommand> {
        let input = egui::RawInput {
            viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo::default()))
                .chain(about)
                .collect(),
            ..egui::RawInput::default()
        };
        let mut done = ctx.run_logic(&input, |ctx| {
            app.save_soon(ctx);
            app.closing(ctx);
        });
        done.viewport_commands
            .remove(&egui::ViewportId::ROOT)
            .unwrap_or_default()
    }

    fn close(id: egui::ViewportId) -> (egui::ViewportId, egui::ViewportInfo) {
        let about = egui::ViewportInfo {
            events: vec![egui::ViewportEvent::Close],
            ..egui::ViewportInfo::default()
        };
        (id, about)
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("overseer-{name}-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".overseer")).unwrap();
        root
    }

    #[test]
    fn a_close_keeps_an_open_form_and_goes() {
        let root = folder("goes");
        let ctx = egui::Context::default();
        let mut app = window(&root);
        assert!(app.lineups.take_back(form()));
        let done = tick(&mut app, &ctx, vec![close(egui::ViewportId::ROOT)]);
        assert!(done.is_empty(), "nothing stops it");
        drop(app);

        let mut app = window(&root).resumed();
        assert_eq!(app.screen, super::super::Screen::Lineups);
        assert!(app.lineups.unfinished().any());
        // Saved or cancelled since, so it isn't there the next time.
        app.lineups = crate::lineups::Lineups::default();
        drop(app);
        assert!(!window(&root).resumed().lineups.unfinished().any());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_form_sent_to_be_saved_is_kept_at_once() {
        let ctx = egui::Context::default();
        let mut app = window(std::path::Path::new(""));
        app.leaving.due = Some(100.0);
        tick(&mut app, &ctx, Vec::new());
        assert!(app.leaving.due.is_some(), "still being typed");
        app.leaving.sent.request = Some(1);
        tick(&mut app, &ctx, Vec::new());
        assert!(app.leaving.due.is_some(), "a drawing waits");
        app.leaving.sent.lineup = true;
        tick(&mut app, &ctx, Vec::new());
        assert_eq!(app.leaving.due, None);
    }

    #[test]
    fn a_close_sent_to_the_overlay_closes_overseer() {
        let ctx = egui::Context::default();
        let mut app = window(std::path::Path::new(""));
        let overlay = egui::ViewportId::from_hash_of("overlay");
        let asked = tick(&mut app, &ctx, vec![close(overlay)]);
        assert_eq!(asked, [egui::ViewportCommand::Close]);
    }

    #[test]
    fn a_close_that_would_lose_something_is_refused_once() {
        let root = folder("refuse");
        // Nothing can be written over a folder.
        std::fs::create_dir(root.join(".overseer").join("unfinished.json.new")).unwrap();
        let ctx = egui::Context::default();
        let mut app = window(&root);
        assert!(app.lineups.take_back(form()));
        app.lineups.view_picture();
        let refused = tick(&mut app, &ctx, vec![close(egui::ViewportId::ROOT)]);
        assert!(refused.contains(&egui::ViewportCommand::CancelClose));
        assert!(!app.lineups.fullscreen(), "it would cover the words");
        let said = |app: &super::Overseer| app.said.clone().unwrap_or_default().0;
        assert!(said(&app).contains("lineup drafts"), "{}", said(&app));

        assert!(app.leaving.due.is_some(), "it is tried again");
        let asked = said(&app);
        app.leaving.due = Some(0.0);
        tick(&mut app, &ctx, Vec::new());
        assert_eq!(said(&app), asked, "a retry that fails leaves it up");

        let mut again = |words: &str, ago: f64| {
            app.said = Some((words.to_owned(), -ago, super::LEAVING));
            tick(&mut app, &ctx, vec![close(egui::ViewportId::ROOT)]).is_empty()
        };
        assert!(!again(&asked, 0.5), "a double click");
        assert!(!again(&asked, 8.0), "setup asks again after 8 seconds");
        assert!(!again("Something else", 1.3), "the question wasn't up");
        assert!(again(&asked, 1.3), "the second one goes");
        drop(app);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_save_that_failed_is_tried_again_and_said() {
        let root = folder("again");
        let blocked = root.join(".overseer").join("notes.json.new");
        std::fs::create_dir(&blocked).unwrap();
        let ctx = egui::Context::default();
        let mut app = window(&root);
        app.notes.set("p1", note());
        app.leaving.due = Some(0.0);
        tick(&mut app, &ctx, Vec::new());
        assert!(app.leaving.due.is_some_and(|at| at > 0.0));
        assert!(app.said.is_some());
        std::fs::remove_dir(&blocked).unwrap();
        app.leaving.due = Some(0.0);
        tick(&mut app, &ctx, Vec::new());
        assert!(crate::notes::load(&root, super::About::Players).has("p1"));
        assert_eq!(app.leaving.due, None);
        assert_eq!(app.said, None, "it is saved now");
        drop(app);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_draft_from_a_broken_file_comes_back_once() {
        let root = folder("draft-broken");
        let file = root.join(".overseer").join("unfinished.json");
        let text = serde_json::to_string(&form()).unwrap();
        std::fs::write(&file, text.replacen('{', r#"{"drawings": 5, "#, 1)).unwrap();
        let mut options = std::fs::OpenOptions::new();
        std::os::windows::fs::OpenOptionsExt::share_mode(options.read(true), 1);
        let reader = options.open(&file).unwrap();
        let mut app = window(&root).resumed();
        assert!(app.lineups.unfinished().any());
        drop(reader);
        app.resume_again();
        assert!(app.keep_all().is_empty());
        let kept = std::fs::read_to_string(&file).unwrap();
        assert_eq!(kept.matches("Hall").count(), 1);
        drop(app);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_draft_held_open_at_launch_comes_back_beside_a_new_one() {
        let root = folder("draft-held");
        let file = root.join(".overseer").join("unfinished.json");
        std::fs::write(&file, serde_json::to_string(&form()).unwrap()).unwrap();
        let mut options = std::fs::OpenOptions::new();
        std::os::windows::fs::OpenOptionsExt::share_mode(options.read(true), 0);
        let scanner = options.open(&file).unwrap();
        let mut app = window(&root).resumed();
        assert!(!app.lineups.unfinished().any());
        assert!(app.lineups.take_back(form()));
        let lost = app.keep_all();
        assert_eq!(lost, [("lineup drafts", file.clone())], "and not over it");
        assert!(!app.resume_again());

        // It has a notice of its own, and notes.json hasn't.
        let ctx = egui::Context::default();
        app.save_all(&ctx);
        assert_eq!(app.said, None);
        let blocked = root.join(".overseer").join("notes.json.new");
        std::fs::create_dir(&blocked).unwrap();
        app.notes.set("p1", note());
        app.save_all(&ctx);
        let words = app.said.take().unwrap_or_default().0;
        assert!(words.contains("your notes. "), "{words}");
        std::fs::remove_dir(&blocked).unwrap();

        drop(scanner);
        let done = tick(&mut app, &ctx, vec![close(egui::ViewportId::ROOT)]);
        assert!(done.is_empty(), "a close reads it first");
        assert!(app.keep_all().is_empty());
        let both = std::fs::read_to_string(&file).unwrap();
        assert_eq!(both.matches("Hall").count(), 2);
        drop(app);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_note_is_saved_as_the_window_loses_the_focus() {
        let root = std::env::temp_dir().join(format!("overseer-focus-{}", std::process::id()));
        let ctx = egui::Context::default();
        let mut app = window(&root);
        let focused = |on| {
            let about = egui::ViewportInfo {
                focused: Some(on),
                ..egui::ViewportInfo::default()
            };
            vec![(egui::ViewportId::ROOT, about)]
        };
        tick(&mut app, &ctx, focused(true));
        app.notes.set("p1", note());
        let there = || crate::notes::load(&root, super::About::Players).has("p1");
        tick(&mut app, &ctx, focused(true));
        assert!(!there());
        tick(&mut app, &ctx, focused(false));
        assert!(there());
        drop(app);
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn form() -> super::Unfinished {
        serde_json::from_str(r#"{"forms": [{"lineup": {"map": "Ascent", "title": "Hall"}}]}"#)
            .unwrap()
    }

    fn note() -> crate::notes::Note {
        crate::notes::Note {
            text: "good calls".to_owned(),
            ..crate::notes::Note::default()
        }
    }

    #[test]
    fn everything_that_was_not_saved_is_named() {
        assert_eq!(unsaved(vec!["notes"]), "Couldn't save your notes");
        assert_eq!(
            unsaved(vec!["notes", "settings"]),
            "Couldn't save your notes and settings"
        );
        assert_eq!(
            unsaved(vec!["notes", "settings", "lineup drafts"]),
            "Couldn't save your notes, settings, and lineup drafts"
        );
    }
}
