//! The files that could not be read at launch, and the fonts for what is in them.

use std::path::Path;

use super::{Overseer, leaving};
use crate::notes::{self, About};
use crate::settings;

pub(super) struct Files {
    /// When to next try the files that couldn't be read, and how long the
    /// wait before that was.
    retry: (f64, f64),
    /// The files that couldn't be read, and what became of each.
    pub(super) trouble: Vec<(String, String)>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            retry: (0.0, 0.5),
            trouble: Vec::new(),
        }
    }
}

impl Overseer {
    /// Tries the files that couldn't be read at launch.
    pub(super) fn read_held(&mut self, ctx: &egui::Context) {
        let settings = settings::load_again(&self.root, &self.settings);
        let mut read = settings.is_some();
        if let Some(settings) = settings {
            if let Some(listener) = self.listener() {
                listener.choose(settings.overlay.key);
            }
            self.settings = settings;
            self.retag();
            if self.link.live() {
                self.tell_games_read();
            }
        }
        read |= notes::read_again(&self.root, About::Players, &mut self.notes);
        read |= notes::read_again(&self.root, About::Games, &mut self.history.notes);
        read |= self.resume_again();
        if read {
            cover_kept(ctx, &self.root);
            self.save_all(ctx);
        }
    }

    /// Tries them now and then, and says which still have trouble.
    pub(super) fn read_again(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let (at, waited) = self.files.retry;
        if settings::kept_off() && now >= at {
            // Longer each time, as each one can copy and write a whole file.
            let wait = (waited * 2.0).min(60.0);
            self.files.retry = (now + wait, wait);
            self.read_held(ctx);
        }
        if settings::kept_off() {
            let left = (self.files.retry.0 - now).max(0.0);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        self.files.trouble = settings::trouble();
    }
}

/// Loads the fonts for what was written down in earlier sessions, which
/// shows before the backend has sent anything.
pub(super) fn cover_kept(ctx: &egui::Context, root: &Path) {
    let ours = root.join(".overseer");
    for file in [
        ours.join("notes.json"),
        ours.join("game-notes.json"),
        ours.join("lineups.json"),
        ours.join(leaving::UNFINISHED),
        root.join("backend").join("data").join("you.json"),
    ] {
        if let Ok(text) = std::fs::read_to_string(file) {
            overseer_ui::fonts::cover(ctx, &text);
        }
    }
}
