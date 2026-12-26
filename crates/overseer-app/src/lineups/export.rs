//! Saving or copying a picture of the map.

use std::path::Path;
use std::sync::Arc;

use egui::{Rect, Ui};
use overseer_ui::art;

use super::{Lineups, View};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Export {
    Save,
    Copy,
}

impl Lineups {
    pub(super) fn export(&mut self, ui: &Ui, root: &Path) {
        if self.view.export.is_some() && self.view.shot.is_none() {
            self.view.export = None;
            self.view.said = Some((
                "There's no map on screen to take a picture of. Make the window bigger and try again."
                    .to_owned(),
                true,
            ));
        }
        if self.view.export.is_some() {
            let picture = ui.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(Arc::clone(image)),
                    _ => None,
                })
            });
            match picture {
                Some(image) => self.view.exported(ui.ctx(), &image, root),
                None => ui.ctx().request_repaint(),
            }
        }
    }
}

impl View {
    fn exported(&mut self, ctx: &egui::Context, image: &egui::ColorImage, root: &Path) {
        let (Some(export), Some(rect)) = (self.export.take(), self.shot.take()) else {
            return;
        };
        let scale = ctx.pixels_per_point();
        let taken = egui::vec2(image.width() as f32, image.height() as f32) / scale;
        if !Rect::from_min_size(egui::Pos2::ZERO, taken).contains_rect(rect) {
            let why = "The window changed size before the picture was taken. Try again.";
            self.said = Some((why.to_owned(), true));
            return;
        }
        let map = image.region(&rect, Some(scale));
        if export == Export::Copy {
            ctx.copy_image(map);
            self.said = Some(("Copied the map. Paste it anywhere.".to_owned(), false));
            return;
        }
        let folder = root.join("lineups").join("exports");
        let name: String = self
            .map
            .as_deref()
            .unwrap_or("map")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .flat_map(char::to_lowercase)
            .collect();
        let path = (1..10_000)
            .map(|n| folder.join(format!("{name}-{n}.png")))
            .find(|p| !p.exists());
        let saved = path
            .ok_or_else(|| std::io::Error::other("no free file name"))
            .and_then(|path| {
                std::fs::create_dir_all(&folder)?;
                art::save_png(&path, &map)?;
                Ok(path)
            });
        self.said = Some(match saved {
            Ok(path) => {
                self.saved_to = Some(folder);
                (format!("Saved {}.", path.display()), false)
            }
            Err(why) => (format!("Couldn't save the picture: {why}."), true),
        });
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_picture_taken_of_a_smaller_window_isnt_kept() {
        let ctx = egui::Context::default();
        let mut view = crate::lineups::View {
            export: Some(super::Export::Copy),
            shot: Some(egui::Rect::from_min_max(
                egui::pos2(10.0, 10.0),
                egui::pos2(90.0, 90.0),
            )),
            ..crate::lineups::View::default()
        };
        let small = egui::ColorImage::filled([100, 60], egui::Color32::BLACK);
        view.exported(&ctx, &small, std::path::Path::new("."));
        assert!(view.said.is_some_and(|(_, failed)| failed));
    }
}
