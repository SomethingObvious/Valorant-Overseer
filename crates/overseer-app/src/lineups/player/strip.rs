//! Small frames decoded ahead of a drag.

use std::sync::{Arc, Mutex};

use egui::ColorImage;

use super::ffmpeg::{Frame, Process, decode};

const SIDE: usize = 360;
/// The most frames one scrub strip keeps, about 50 MB at its size.
const MOST: f64 = 240.0;
/// The longest stretch a scrub strip is made of, in seconds. Its frames are
/// too far apart to follow a handle past this.
const LONGEST: f64 = 120.0;

/// Small frames of a stretch of the video, decoded ahead on a thread of their
/// own, so dragging a trim handle or the timeline shows the frame under it at
/// once. Each full size frame is its own ffmpeg seeking and decoding, which
/// takes a fifth of a second or more.
pub(super) struct Strip {
    from: f64,
    to: f64,
    fps: f64,
    frames: Arc<Mutex<Vec<Frame>>>,
    _process: Option<Process>,
}

impl Strip {
    /// Puts a strip of `file` from `from` to `to` in `slot`, unless the one
    /// there will do or the stretch is too long for one.
    pub(super) fn prepare(slot: &mut Option<Self>, file: &str, (from, to): (f64, f64)) {
        if to <= from || to - from > LONGEST {
            return;
        }
        let fps = (MOST / (to - from)).min(10.0);
        // One made for a far longer stretch is too coarse for this one.
        if slot
            .as_ref()
            .is_some_and(|s| s.from <= from + 0.05 && s.to >= to - 0.05 && s.fps >= fps / 2.0)
        {
            return;
        }
        // The old ffmpeg ends before the new one starts.
        *slot = None;
        let frames = Arc::new(Mutex::new(Vec::new()));
        let process = decode(file, (from, Some(to - from), false), (SIDE, fps))
            .ok()
            .map(|(process, made)| {
                let kept = Arc::clone(&frames);
                drop(std::thread::spawn(move || {
                    for frame in made {
                        let Ok(mut list) = kept.lock() else {
                            return;
                        };
                        list.push(frame);
                    }
                }));
                process
            });
        *slot = Some(Self {
            from,
            to,
            fps,
            frames,
            _process: process,
        });
    }

    /// The frame at `at`, once it is decoded.
    pub(super) fn frame(&self, at: f64) -> Option<ColorImage> {
        let index = ((at - self.from) * self.fps).round();
        if at < self.from || at > self.to || index < 0.0 {
            return None;
        }
        self.frames
            .lock()
            .ok()?
            .get(index as usize)
            .map(|(size, pixels)| ColorImage::from_rgb(*size, pixels))
    }
}
