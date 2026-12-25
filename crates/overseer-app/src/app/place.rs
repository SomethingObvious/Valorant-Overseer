//! Where the window is, how small it goes, and its edges.

use serde::{Deserialize, Serialize};

use super::Overseer;

pub(super) const WINDOW_KEY: &str = "window";

/// How far in from the window's edge a press resizes it. A window without
/// Windows' frame has no grab area outside its edge, so this one is wide. The
/// right edge is where the scroll bars are, and keeps it narrow for them.
const EDGE: f32 = 8.0;

const EDGE_RIGHT: f32 = 5.0;

#[derive(Debug, Default)]
pub(super) struct Place {
    pub(super) zoom: f32,
    /// The least size that was last set, in pixels.
    least: egui::Vec2,
    /// Where to restore the window to, when it is to be maximized once the
    /// first frame is drawn.
    pub(super) maximize: Option<overseer_native::Area>,
}

/// The window's place as eframe saves it, whose own type keeps its fields to
/// itself.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Spot {
    inner_position_pixels: Option<egui::Pos2>,
    pub(super) outer_position_pixels: Option<egui::Pos2>,
    fullscreen: bool,
    pub(super) maximized: bool,
    pub(super) inner_size_points: Option<egui::Vec2>,
}

impl Spot {
    /// The place to save for a minimized or maximized window, which is where
    /// it goes when it's restored. eframe saves where it is now, and that is
    /// nothing at -32000 or the whole screen.
    pub(super) fn restored(
        [left, top, right, bottom]: overseer_native::Area,
        dense: f32,
        maximized: bool,
    ) -> Self {
        let at = egui::pos2(left as f32, top as f32);
        Self {
            inner_position_pixels: Some(at),
            outer_position_pixels: Some(at),
            fullscreen: false,
            maximized,
            inner_size_points: Some(
                egui::vec2((right - left) as f32, (bottom - top) as f32) / dense,
            ),
        }
    }
}

pub(super) fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// The edge or corner under the pointer, where a press resizes the window.
/// The window draws its own frame, so Windows gives it no border to drag.
pub(super) fn edge(ctx: &egui::Context) -> Option<egui::ResizeDirection> {
    use egui::ResizeDirection as To;
    if maximized(ctx) {
        return None;
    }
    let (rect, at) = ctx.input(|i| (i.viewport_rect(), i.pointer.hover_pos()));
    let at = at?;
    let (west, east) = (at.x < rect.left() + EDGE, at.x > rect.right() - EDGE_RIGHT);
    let (north, south) = (at.y < rect.top() + EDGE, at.y > rect.bottom() - EDGE);
    Some(match (north, south, west, east) {
        (true, _, true, _) => To::NorthWest,
        (true, _, _, true) => To::NorthEast,
        (_, true, true, _) => To::SouthWest,
        (_, true, _, true) => To::SouthEast,
        (true, ..) => To::North,
        (_, true, ..) => To::South,
        (_, _, true, _) => To::West,
        (_, _, _, true) => To::East,
        _ => return None,
    })
}

pub(super) const fn resize_cursor(to: egui::ResizeDirection) -> egui::CursorIcon {
    use egui::{CursorIcon, ResizeDirection as To};
    match to {
        To::North | To::South => CursorIcon::ResizeVertical,
        To::East | To::West => CursorIcon::ResizeHorizontal,
        To::NorthWest | To::SouthEast => CursorIcon::ResizeNwSe,
        To::NorthEast | To::SouthWest => CursorIcon::ResizeNeSw,
    }
}

impl Overseer {
    /// Sets the least size the window has whenever its scale or its monitor
    /// changes. Windows would hold it to one that there is no room for.
    pub(super) fn hold_least(&mut self, ctx: &egui::Context) {
        // winit sizes the window again with it, which can restore a maximized
        // one, and a minimized one has no size.
        let kept = |i: &egui::InputState| {
            let about = i.viewport();
            about.maximized == Some(true) || about.minimized == Some(true)
        };
        if ctx.input(kept) {
            return;
        }
        let dense = ctx.pixels_per_point();
        let room = overseer_native::room().unwrap_or([f32::MAX; 2]);
        let [[wide, tall], [across, down]] = [crate::MINIMUM_SIZE, room];
        let least = egui::vec2(wide.min(across / dense), tall.min(down / dense));
        // Windows keeps it in pixels.
        if (least * dense - self.place.least).length() < 1.0 {
            return;
        }
        self.place.least = least * dense;
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(least));
    }
}

#[cfg(test)]
mod tests {
    use super::Spot;
    use crate::app::in_match;

    #[test]
    fn the_least_size_waits_for_a_window_that_can_be_sized() {
        let mut app = in_match();
        let ctx = egui::Context::default();
        let mut sent = |maximized: bool, minimized: bool| {
            let about = egui::ViewportInfo {
                maximized: Some(maximized),
                minimized: Some(minimized),
                ..egui::ViewportInfo::default()
            };
            let input = egui::RawInput {
                viewports: std::iter::once((egui::ViewportId::ROOT, about)).collect(),
                ..egui::RawInput::default()
            };
            let done = ctx.run_logic(&input, |ctx| app.hold_least(ctx));
            !done.viewport_commands.is_empty()
        };
        assert!(!sent(true, false));
        assert!(!sent(false, true));
        assert!(sent(false, false));
        assert!(!sent(false, false), "it is set now");
    }

    #[derive(Debug, Default)]
    struct Disk(std::collections::HashMap<String, String>);

    impl eframe::Storage for Disk {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }

        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn a_restored_place_is_saved_the_way_eframe_reads_it() {
        use eframe::Storage as _;
        let mut disk = Disk::default();
        let spot = Spot::restored([-1600, 100, 320, 1300], 1.5, true);
        eframe::set_value(&mut disk, super::WINDOW_KEY, &spot);
        let written = disk.get_string(super::WINDOW_KEY).unwrap();
        assert_eq!(
            written,
            "(inner_position_pixels:Some((x:-1600.0,y:100.0)),outer_position_pixels:Some((x:-1600.0,y:100.0)),fullscreen:false,maximized:true,inner_size_points:Some((x:1280.0,y:800.0)))"
        );
        assert_eq!(
            eframe::get_value::<Spot>(&disk, super::WINDOW_KEY),
            Some(spot)
        );
    }
}
