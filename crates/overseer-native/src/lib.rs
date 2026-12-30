//! What Overseer needs from Windows itself. A process of its own plays lineup
//! clips with Windows' media engine in a child of the app's window. The rest
//! keeps the overlay from taking the focus, hears the keys and mouse buttons
//! pressed while the game is in front, and says whether the window can be
//! seen and what the PC has. Clips play natively because decoding with ffmpeg
//! and drawing each frame with egui takes most of a core and redraws the
//! whole window for every frame.
//!
//! This is the one crate in the workspace that calls C APIs, which is why it
//! alone allows `unsafe`. Everything here runs on the thread that owns the
//! app's window, apart from [`Video`]'s events, which only set flags, and
//! [`listen`], which reads on a thread of its own.

mod buttons;
mod helper;
mod machine;
mod once;
mod pick;
mod port;
mod remote;
mod video;
mod window;

pub use buttons::{Buttons, Held, Press, listen, question_key};
pub use helper::serve;
pub use machine::{
    animations, any_gpu, graphics_card, launch, local_day, memory, on_every_core, one_core,
    step_back, text_scale,
};
pub use once::{Claim, Signal, claim};
pub use pick::{
    pick_lineup_zip, pick_pictures, save_lineup_zip, take_export_zip, take_lineup_zip,
    take_pictures,
};
pub use port::listeners;
pub use remote::{Video, let_go};
pub use window::{
    Screen, alert, come_forward, fill, fit, game_screen, hidden, hold_at, is_open, maximize,
    never_activate, normal_place, put_back, room, set_window, unminimize,
};

/// A box in the window's client area, in physical pixels: left, top, right
/// and bottom.
pub type Area = [i32; 4];

/// Where a clip sits in the window's client area, in physical pixels.
///
/// Holds the full frame, the visible box, and any overlapping menus or
/// tooltips subtracted from the window region so egui draws cleanly on top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// The video's full box in the client area.
    pub frame: Area,
    /// The part of [`Placement::frame`] currently in sight.
    pub seen: Area,
    /// Overlapping egui areas subtracted from [`Placement::seen`].
    pub cutouts: Vec<Area>,
}
