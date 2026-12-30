//! A video played inside the window. Windows' own media engine plays it in a
//! child window, decoded by the low-power GPU and composited by Windows, so
//! playing costs a few percent of a core and the window only redraws to move
//! the timeline. Where that engine can't open the file, ffmpeg decodes it to
//! raw frames on a thread of its own and the window shows each one when its
//! time comes, while ffplay plays the sound with no window of its own. The
//! bar under the video has play and pause, a timeline to skim along, the
//! volume, the speed and full screen.

mod bar;
mod ffmpeg;
pub(super) mod icons;
mod mp4;
mod strip;

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use egui::{
    Color32, ColorImage, CursorIcon, Id, Key, Rect, Sense, TextureHandle, TextureOptions, Ui, pos2,
    vec2,
};
use overseer_ui::colour;

use crate::controls;
use ffmpeg::{Frame, Process, decode, sound};
use icons::{cross, mark};
use strip::Strip;

/// The most pixels a frame has on its longest side, which is 1080p either
/// way up. Each keeps the video's own shape, so a short is as tall as a wide
/// video is wide. Frames are made the size they are drawn up to this.
const LONGEST_SIDE: usize = 1920;
/// The steps the frame size goes up in, so resizing the panel doesn't
/// restart ffmpeg on every frame of the drag.
const SIDE_STEP: f32 = 240.0;
const FPS: f64 = 30.0;
pub(crate) const SIZES: [(f32, &str); 4] = [
    (0.5, "Small"),
    (0.63, "Medium"),
    (0.8, "Large"),
    (0.95, "Largest"),
];
pub(crate) const SPEEDS: [f32; 7] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
const LINGER: f64 = 2.0;

const STRIP: f32 = 46.0;
/// How often the timeline moves while Windows' engine plays, in seconds. Each
/// move redraws the whole window, so it happens a few times a second and not
/// every frame.
const TICK: f64 = 0.25;
const REST: f64 = 0.6;
const SHORTEST: f32 = 180.0;
/// The room kept either side of a full screen video Windows' engine plays,
/// for the X beside its top right corner.
const CLOSE_ASIDE: f32 = 40.0;
const SKIP: f64 = 5.0;
/// A clip lower than this has its controls under it, since there is no room
/// for them on it.
const FLAT: f32 = 1.5 * STRIP;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Prefs {
    pub(crate) speed: f32,
    pub(crate) volume: f32,
    pub(crate) autoplay: bool,
    pub(crate) looping: bool,
    pub(crate) size: f32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            speed: 1.25,
            volume: 0.0,
            autoplay: true,
            looping: true,
            size: 0.63,
        }
    }
}

pub(crate) fn speed_name(speed: f32) -> String {
    if (speed - 1.0).abs() < f32::EPSILON {
        "Normal".to_owned()
    } else {
        format!("{speed}x")
    }
}

pub(crate) struct Player {
    file: String,
    header: Option<[u32; 2]>,
    texture: Option<TextureHandle>,
    run: Option<Run>,
    /// The next pass of a looping part, started in its last second so its
    /// first frame is waiting when the part ends. Otherwise the picture
    /// freezes while a new ffmpeg seeks back.
    ahead: Option<Run>,
    rest: Option<f64>,
    /// Set once it has played to the end and stopped, so the next play starts
    /// over even where the file ends a little before its part does.
    finished: bool,

    sound: Option<Process>,
    next_still: Option<f64>,
    at: f64,
    span: (f64, f64),
    till: f64,
    gain: f32,
    /// The loudest the volume bar goes: 100, or while a clip is being cut
    /// the 200 its volume slider goes to.
    top: f32,
    followed: Option<f32>,
    resound: Option<f64>,
    prefs: Prefs,
    muted: bool,
    big: bool,
    side: usize,
    first: Option<f64>,
    scrub: Option<(bool, f64)>,
    strip: Option<Strip>,
    pub(super) shown_in: u64,
    /// What plays it. While Windows' engine does, nothing above starts an
    /// ffmpeg.
    engine: Engine,
    pub(super) looped: Option<bool>,
    spot: Option<(Rect, Rect, egui::LayerId)>,
}

enum Engine {
    Wanted,
    /// Windows' media engine, open. `held` is set while it was playing
    /// when it went out of sight or under a menu, so it plays on when it
    /// is back.
    Native {
        video: overseer_native::Video,
        held: bool,
        /// Set from Play until a pause or the end. The video process can say
        /// that a clip ended before it hears of a pause.
        going: bool,
    },
    /// ffmpeg plays it. `held` is set while its run is stopped because
    /// nothing shows it, for the same reason.
    Failed {
        held: bool,
    },
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player")
            .field("file", &self.file)
            .field("at", &self.at)
            .field("playing", &self.playing())
            .finish_non_exhaustive()
    }
}

struct Run {
    _process: Process,
    frames: Receiver<Frame>,
    from: f64,
    /// When the first frame went on screen, on egui's clock, while playing.
    /// A still has none.
    clock: Option<Clock>,
    taken: u32,
}

#[derive(Debug, Clone, Copy)]
struct Clock {
    started: Option<f64>,
    /// When it was last looked at.
    seen: f64,
    speed: f32,
}

impl Clock {
    /// Leaves out a long gap between two looks, which the PC slept through.
    fn look(&mut self, now: f64) {
        let gap = now - std::mem::replace(&mut self.seen, now);
        if let Some(started) = &mut self.started
            && gap > ASLEEP
        {
            *started += gap;
        }
    }
}

/// How long a clip that plays can go without a frame, in seconds, before the
/// PC must have slept.
const ASLEEP: f64 = 2.0;

pub(super) fn of<'slot>(
    slot: &'slot mut Option<Player>,
    file: &str,
    at: f64,
    prefs: Prefs,
) -> &'slot mut Player {
    if slot.as_ref().is_none_or(|p| p.file != file) {
        let mut fresh = Player::new(file, prefs);
        fresh.first = Some(at);
        *slot = Some(fresh);
    }
    let player = slot.get_or_insert_with(|| Player::new(file, prefs));
    (player.prefs.looping, player.prefs.size) = (prefs.looping, prefs.size);
    player
}

/// How long the volume sits still before it is heard, in seconds, rather than
/// one ffplay for each step.
const SETTLED: f64 = 0.25;

impl Player {
    fn new(file: &str, prefs: Prefs) -> Self {
        Self {
            file: file.to_owned(),
            header: mp4::picture_size(file),
            texture: None,
            run: None,
            ahead: None,
            rest: None,
            finished: false,

            sound: None,
            next_still: None,
            at: 0.0,
            span: (0.0, 0.0),
            till: 0.0,
            gain: 100.0,
            prefs: Prefs {
                volume: prefs.volume.clamp(0.0, 100.0),
                ..prefs
            },
            muted: false,
            top: 100.0,
            followed: None,
            resound: None,
            big: false,
            side: 720,
            first: None,
            scrub: None,
            strip: None,
            shown_in: 0,
            engine: Engine::Wanted,
            looped: None,
            spot: None,
        }
    }

    const fn video(&self) -> Option<&overseer_native::Video> {
        match &self.engine {
            Engine::Native { video, .. } => Some(video),
            _ => None,
        }
    }

    /// Opens Windows' engine the first time it is wanted, falling back to
    /// ffmpeg for good when it can't open the file or later can't play it.
    /// A clip that was playing plays on, and one that wasn't shows the
    /// frame it was on.
    fn open_native(&mut self, ctx: &egui::Context) {
        // Windows' engine stops at 100 percent, and ffplay doesn't.
        let loud = !self.muted && self.gain * self.prefs.volume > 100.0 * 100.0;
        if self.video().is_some_and(|video| loud || video.failed()) {
            let unseen = self.video().is_some_and(|video| !video.seen());
            if self.playing() {
                self.prefs.autoplay = true;
                if unseen {
                    self.at = self.span.0;
                }
            } else {
                self.first = Some(self.at);
            }
            self.rest = None;
            self.engine = Engine::Failed { held: false };
        }
        if !matches!(self.engine, Engine::Wanted) {
            return;
        }
        if loud {
            self.engine = Engine::Failed { held: false };
            return;
        }
        let ctx = ctx.clone();
        match overseer_native::Video::open(&self.file, move || ctx.request_repaint()) {
            Ok(video) => {
                self.engine = Engine::Native {
                    video,
                    held: false,
                    going: false,
                };
                self.sound();
            }
            Err(_) => self.engine = Engine::Failed { held: false },
        }
    }

    fn coming(&self) -> bool {
        self.video().is_some_and(|video| !video.on_screen())
    }

    const fn away(&self) -> bool {
        matches!(self.engine, Engine::Failed { held: true })
    }

    fn playing(&self) -> bool {
        self.away()
            || self.rest.is_some()
            || self.run.as_ref().is_some_and(|r| r.clock.is_some())
            || matches!(&self.engine, Engine::Native { video, held, .. } if *held || video.playing())
    }

    pub(super) fn prepare(&mut self, part: (f64, f64)) {
        // Windows' engine seeks fast enough to need none.
        if self.video().is_none() {
            Strip::prepare(&mut self.strip, &self.file, part);
        }
    }

    pub(super) fn preview(&mut self, ctx: &egui::Context, at: f64) {
        if self.video().is_some() {
            if self.playing() {
                self.stop();
            }
            (self.at, self.finished) = (at, false);
            if let Some(video) = self.video() {
                video.scrub(at);
            }
            return;
        }
        let image = self.strip.as_ref().and_then(|strip| strip.frame(at));
        let Some(image) = image else {
            // The one on screen, or on its way, isn't asked for again.
            if self.playing() || (self.at - at).abs() > f64::EPSILON {
                self.still(at);
            }
            return;
        };
        self.stop();
        (self.at, self.finished) = (at, false);
        self.put(ctx, image);
    }

    fn put(&mut self, ctx: &egui::Context, image: ColorImage) {
        match &mut self.texture {
            Some(texture) => texture.set(image, TextureOptions::LINEAR),
            None => {
                self.texture =
                    Some(ctx.load_texture("lineup-video", image, TextureOptions::LINEAR));
            }
        }
    }

    /// Puts the volume bar where the clip's own volume slider is, from 0 to
    /// 200, while a clip is being cut, and moves it whenever the slider
    /// moves. Dragging the bar changes only what plays, not what is saved.
    pub(super) fn follow(&mut self, volume: f32, now: f64) {
        self.top = 200.0;
        if self.followed == Some(volume) {
            return;
        }
        self.followed = Some(volume);
        (self.prefs.volume, self.muted) = (volume, false);
        if self.playing() {
            self.resound = Some(now + SETTLED);
        }
    }

    pub(super) const fn big(&self) -> bool {
        self.big
    }

    pub(super) const fn shrink(&mut self) {
        self.big = false;
    }

    pub(super) fn playhead(&self) -> Option<f64> {
        self.playing().then_some(self.at)
    }

    /// Shows the frame at `at`, stopping anything playing. While another
    /// still is being made this one waits for it, so dragging a handle runs
    /// one ffmpeg at a time and not one a frame.
    pub(super) fn still(&mut self, at: f64) {
        self.finished = false;
        if self.playing() {
            self.stop();
        }
        self.at = at;
        if let Some(video) = self.video() {
            video.seek(at);
            return;
        }
        if self.run.is_some() {
            self.next_still = Some(at);
            return;
        }
        self.start(at, None);
    }

    fn play(&mut self, from: f64, to: f64) {
        self.stop();
        self.finished = false;
        self.till = to;
        self.at = from;
        if let Engine::Native { video, going, .. } = &mut self.engine {
            video.set_rate(f64::from(self.prefs.speed));
            video.seek(from);
            video.play();
            *going = true;
        } else {
            self.start(from, Some(to - from));
        }
        self.sound();
    }

    /// Pauses it, or plays its part on from where it was paused, or from the
    /// start when it was outside the part or had got to the end.
    fn toggle(&mut self) {
        if self.playing() {
            self.stop();
            return;
        }
        let (from, to) = self.span;
        let on = !self.finished && (from..to - 1.0 / FPS).contains(&self.at);
        self.play(if on { self.at } else { from }, to);
    }

    /// Makes its frames the size of `rect` on screen, a step above it at
    /// most, rather than 1080p for a clip a few hundred pixels wide. The
    /// frame on screen is made again at the new size from where it is.
    fn fit(&mut self, rect: Rect, pixels_per_point: f32) {
        if self.video().is_some() {
            // Windows' engine scales the picture itself.
            return;
        }
        let longest = rect.width().max(rect.height()) * pixels_per_point;
        // Frames of two sizes differ a little in shape, and so does the box,
        // so at the edge of a step each size would ask for the other.
        let side = self.side as f32;
        if longest <= side && longest > side - SIDE_STEP - 8.0 {
            return;
        }
        let steps = (longest / SIDE_STEP).ceil().max(1.0) as usize;
        let side = (steps * SIDE_STEP as usize).min(LONGEST_SIDE);
        if side == self.side {
            return;
        }
        self.side = side;
        if self.run.is_some() || self.texture.is_some() {
            let finished = self.finished;
            self.seek(self.at);
            self.finished |= finished && !self.playing();
        }
    }

    /// `at` kept inside the part, and short of its end so there is something
    /// left to play.
    fn inside(&self, at: f64) -> f64 {
        let (from, to) = self.span;
        at.min(to - 2.0 / FPS).max(from)
    }

    fn seek(&mut self, at: f64) {
        let (_, to) = self.span;
        let inside = self.inside(at);
        if self.playing() {
            self.play(inside, to);
        } else {
            self.still(inside);
            // Play starts over from there, since nothing is left to play.
            self.finished = at > inside;
        }
    }

    fn sound(&mut self) {
        self.sound = None;
        let volume = if self.muted {
            0.0
        } else {
            self.gain * self.prefs.volume / 100.0
        };
        if let Some(video) = self.video() {
            video.set_volume(f64::from(volume) / 100.0);
            return;
        }
        if self.heard() && volume > 0.0 {
            let length = self.till - self.at;
            self.sound = sound(&self.file, self.at, length, volume, self.prefs.speed).ok();
        }
    }

    /// Whether it plays where it can be seen, which is when it makes a sound.
    fn heard(&self) -> bool {
        self.playing() && !self.away()
    }

    fn stop(&mut self) {
        (self.run, self.ahead, self.rest) = (None, None, None);
        if let Engine::Failed { held } = &mut self.engine {
            *held = false;
        }
        (self.sound, self.next_still) = (None, None);
        if let Engine::Native { video, held, going } = &mut self.engine {
            video.pause();
            (*held, *going) = (false, false);
        }
    }

    /// Holds what is playing until it can be seen again.
    pub(super) fn wait(&mut self) {
        if let Engine::Native { video, held, .. } = &mut self.engine {
            if video.playing() {
                video.pause();
                *held = true;
            }
        } else if self.playing() && !self.away() {
            self.stop();
            self.engine = Engine::Failed { held: true };
        }
    }

    fn start(&mut self, from: f64, length: Option<f64>) {
        self.run = self.spawn(from, length);
    }

    fn spawn(&self, from: f64, length: Option<f64>) -> Option<Run> {
        let from = from.max(0.0);
        let speed = self.prefs.speed;
        decode(
            &self.file,
            (from, length, length.is_some()),
            (self.side, FPS),
        )
        .ok()
        .map(|(process, frames)| Run {
            _process: process,
            frames,
            from,
            clock: length.map(|_| Clock {
                started: None,
                seen: 0.0,
                speed,
            }),
            taken: 0,
        })
    }

    fn advance(&mut self, ctx: &egui::Context) {
        if let Some(until) = self.rest {
            let now = ctx.input(|i| i.time);
            if now < until {
                ctx.request_repaint_after(Duration::from_secs_f64(until - now));
                return;
            }
            self.rest = None;
            let (from, to) = self.span;
            match self.ahead.take() {
                Some(ahead) => {
                    (self.run, self.at, self.till) = (Some(ahead), from, to);
                    self.sound();
                }
                None => self.play(from, to),
            }
        }
        let Some(run) = &mut self.run else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if let Some(clock) = &mut run.clock {
            clock.look(now);
        }
        let mut newest = None;
        let mut ended = false;
        loop {
            if let Some(Clock {
                started: Some(started),
                speed,
                ..
            }) = run.clock
                && f64::from(run.taken) > (now - started) * FPS * f64::from(speed)
            {
                break;
            }
            match run.frames.try_recv() {
                Ok(frame) => {
                    if let Some(clock) = &mut run.clock {
                        clock.started.get_or_insert(now);
                    }
                    run.taken = run.taken.saturating_add(1);
                    newest = Some(frame);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ended = true;
                    break;
                }
            }
        }
        // Only a run that showed something starts over, or a file ffmpeg
        // can't read would start a new ffmpeg every frame.
        // One started part way through may have had nothing left to show.
        let played = run.clock.is_some() && (run.taken > 0 || run.from > self.span.0);
        if let Some((size, pixels)) = newest {
            // A newer still that waits for this one is already where it is.
            if self.next_still.is_none() {
                self.at = run.from + f64::from(run.taken.saturating_sub(1)) / FPS;
            }
            self.put(ctx, ColorImage::from_rgb(size, &pixels));
        }
        let (from, to) = self.span;
        if played && self.prefs.looping && self.ahead.is_none() && to - self.at < 1.0 {
            self.ahead = self.spawn(from, Some(to - from));
        }
        if ended {
            let next = self.next_still.take();
            let ahead = self.ahead.take();
            self.stop();
            if let Some(next) = next {
                self.start(next, None);
            } else if played && self.prefs.looping {
                self.ahead = ahead;
                self.rest = Some(ctx.input(|i| i.time) + REST);
                ctx.request_repaint_after(Duration::from_secs_f64(REST));
            } else {
                self.finished |= played;
            }
        } else {
            ctx.request_repaint_after(Duration::from_secs_f64(1.0 / FPS));
        }
    }

    /// Follows Windows' engine: where it has got to, and a loop held on its
    /// last frame for [`REST`] before it starts over, as the ffmpeg one does.
    /// A part of a longer video, as the trimming form plays, stops at its
    /// end rather than at the end of the file.
    fn advance_native(&mut self, ctx: &egui::Context) {
        let Engine::Native { video, going, .. } = &mut self.engine else {
            return;
        };
        let now = ctx.input(|i| i.time);
        let (from, _) = self.span;
        if let Some(until) = self.rest {
            if now < until {
                ctx.request_repaint_after(Duration::from_secs_f64(until - now));
                return;
            }
            self.rest = None;
            video.seek(from);
            video.play();
        }
        // Its clock runs before the first frame is up.
        let past = self.till > from
            && video.on_screen()
            && video.playing()
            && video.time() >= self.till - 1.0 / FPS;
        let ended = video.take_ended();
        if ended || past {
            video.pause();
            if self.prefs.looping && *going {
                self.rest = Some(now + REST);
                ctx.request_repaint_after(Duration::from_secs_f64(REST));
                return;
            }
            *going = false;
            if ended {
                video.seek((video.time() - 1.0 / FPS).max(from));
            }
            self.finished = true;
        }
        self.at = video.time();
        if video.playing() {
            let wait = if self.till > from {
                let left = (self.till - self.at) / f64::from(self.prefs.speed);
                TICK.min(left).max(0.005)
            } else {
                TICK
            };
            ctx.request_repaint_after(Duration::from_secs_f64(wait));
        }
    }

    fn aspect(&self) -> f32 {
        self.shape().unwrap_or(16.0 / 9.0)
    }

    pub(super) fn shape(&self) -> Option<f32> {
        let said = self.video().map_or_else(
            || self.texture.as_ref().map(TextureHandle::size),
            |video| video.size().map(|s| s.map(|v| v as usize)),
        );
        let [w, h] = said.or_else(|| self.header.map(|s| s.map(|v| v as usize)))?;
        Some(w as f32 / h.max(1) as f32)
    }

    /// The frame on screen, on black, filling `rect`. The first frame of a
    /// video fades up out of the black, because snapping on is harsh.
    /// Windows' engine takes a moment to come up, and a black box flashing
    /// first looks broken, so until it is up the box is the panel's plain
    /// inset.
    fn picture(&mut self, painter: &egui::Painter, rect: Rect) {
        let ground = if self.coming() {
            colour::BG_INSET
        } else {
            Color32::BLACK
        };
        painter.rect_filled(rect, 0, ground);
        self.spot = Some((rect, painter.clip_rect(), painter.layer_id()));
        if self.video().is_some() {
            // Windows' engine draws over this, once it is placed.
            return;
        }
        if let Some(texture) = &self.texture {
            let id = Id::new(("lineup-video-in", &self.file));
            let shown = overseer_ui::motion::enter(painter.ctx(), id, 0.0);
            let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(
                texture.id(),
                rect,
                full,
                Color32::WHITE.gamma_multiply(shown),
            );
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, span: (f64, f64), gain: f32, room: f32) {
        (self.span, self.gain) = (span, gain);
        self.open_native(ui.ctx());
        if self.video().is_some() {
            self.advance_native(ui.ctx());
        } else {
            self.advance(ui.ctx());
        }
        self.shown_in = ui.ctx().cumulative_pass_nr();
        if let Some(at) = self.resound {
            if ui.input(|i| i.time) >= at {
                self.resound = None;
                self.sound();
            } else {
                ui.ctx().request_repaint();
            }
        }
        self.keys(ui);
        let aspect = self.aspect();
        let wide = ui.available_width();
        let cap = self
            .prefs
            .size
            .mul_add(ui.ctx().content_rect().height(), -room)
            .max(SHORTEST);
        let high = (wide / aspect).min(cap);
        let below = under(high);
        let (row, _) = ui.allocate_exact_size(vec2(wide, high + below), Sense::hover());
        let middle = row.center() - vec2(0.0, below / 2.0);
        let rect = Rect::from_center_size(middle, vec2(high * aspect, high));
        if !self.big {
            self.fit(rect, ui.ctx().pixels_per_point());
        }
        let first = self.first.take();
        if std::mem::take(&mut self.prefs.autoplay) {
            self.toggle();
        } else if let Some(at) = first {
            let finished = self.finished;
            self.still(at);
            self.finished = finished;
        }
        if self.big {
            if ui.is_rect_visible(rect) {
                self.picture(ui.painter(), rect);
            }
            self.fullscreen(ui.ctx());
        } else {
            self.screen(ui, rect, "panel");
        }
        self.keep_in_sight(ui.ctx());
        if self.run.is_some() {
            // One just started has no frame yet, and nothing else says when.
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(1.0 / FPS));
        }
    }

    /// Pauses what plays while it can't be seen, and plays it on after.
    fn keep_in_sight(&mut self, ctx: &egui::Context) {
        let spot = self.spot.take();
        // Minimized, or behind a full screen game on its monitor, counts as
        // out of sight too. Nothing says when it is back, so it looks again.
        let hidden = overseer_native::hidden();
        let covered = covered(ctx);
        let in_sight = spot.is_some_and(|(rect, seen, _)| rect.intersect(seen).is_positive());
        if let Engine::Native { video, held, .. } = &mut self.engine {
            let shown = spot
                .filter(|_| !hidden && !covered)
                .and_then(|(rect, seen, layer)| placed(ctx, rect, seen, layer));
            if shown.is_none() && video.playing() {
                video.pause();
                *held = true;
            } else if shown.is_some() && std::mem::take(held) {
                video.play();
            }
            // Hidden under a menu, it looks again shortly, since egui only
            // knows a menu has gone a frame after it has.
            if in_sight && shown.is_none() {
                let wait = if hidden { 1000 } else { 250 };
                ctx.request_repaint_after(Duration::from_millis(wait));
            }
            video.place(shown);
            return;
        }

        if !in_sight || hidden || covered {
            self.wait();
            if self.away() {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        } else if self.away() {
            self.play(self.inside(self.at), self.till);
        }
    }

    /// Space plays or pauses, F goes full screen and back, and the arrows
    /// skip [`SKIP`] seconds, while no text box has the keyboard and nothing
    /// else is open over it.
    fn keys(&mut self, ui: &Ui) {
        if covered(ui.ctx()) || ui.ctx().text_edit_focused() {
            return;
        }
        // Space presses the button that has the keyboard, when one does, and
        // the arrows move on from it.
        let free = ui.memory(|m| m.focused().is_none());
        let (space, f, left, right) = ui.input(|i| {
            (
                free && controls::tapped(i, Key::Space),
                controls::tapped(i, Key::F) && !i.modifiers.command,
                free && i.key_pressed(Key::ArrowLeft),
                free && i.key_pressed(Key::ArrowRight),
            )
        });
        if space {
            self.toggle();
        }
        if f {
            self.big = !self.big;
        }
        if left || right {
            let skip = if right { SKIP } else { -SKIP };
            self.seek(self.at + skip);
        }
    }

    fn fullscreen(&mut self, ctx: &egui::Context) {
        let aspect = self.aspect();
        let native = self.video().is_some();
        // Nothing can be drawn over Windows' engine, so its X goes beside
        // the video, and the video keeps clear of the sides for it.
        let aside = if native { CLOSE_ASIDE } else { 0.0 };
        let room = ctx.content_rect().shrink2(vec2(40.0 + aside, 40.0));
        let high = room.height().min(room.width() / aspect);
        let below = under(high);
        let mut close = false;
        let shown = egui::Modal::new(Id::new(BIG))
            .frame(egui::Frame::NONE)
            .backdrop_color(Color32::from_black_alpha(215))
            .show(ctx, |ui| {
                let whole = vec2(high * aspect, high + below);
                let (whole, _) = ui.allocate_exact_size(whole, Sense::hover());
                let rect = whole.with_max_y(whole.bottom() - below);
                self.fit(rect, ctx.pixels_per_point());
                self.screen(ui, rect, "big");
                let corner = if native {
                    vec2(CLOSE_ASIDE / 2.0 + 4.0, 17.0)
                } else {
                    vec2(-26.0, 26.0)
                };
                let spot = Rect::from_center_size(rect.right_top() + corner, vec2(34.0, 34.0));
                let x = ui
                    .interact(spot, ui.id().with("lineup-video-close"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                x.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close the clip")
                });
                cross(ui.painter(), spot, x.hovered());
                close = x.clicked();
            });
        if close || shown.should_close() {
            self.big = false;
        }
    }

    /// The video in `rect` with its controls over the bottom of it. They show
    /// while the pointer is over it, and while it is paused they stay for
    /// [`LINGER`] after the pointer leaves or the pause starts. A click on
    /// the video plays or pauses it. Nothing can be drawn over Windows'
    /// engine, so while the controls show, its window is cut short by their
    /// height and the video keeps its size.
    fn screen(&mut self, ui: &Ui, rect: Rect, salt: &str) {
        let id = ui.id().with(("lineup-video", salt));
        let video = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        video.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Play or pause the clip")
        });
        let menu = egui::Popup::is_id_open(ui.ctx(), id.with("speed"));
        let below = under(rect.height());
        let flat = below > 0.0;
        let dragged = self.scrub.is_some() || ui.ctx().is_being_dragged(id.with("volume"));
        let busy = ui.rect_contains_pointer(rect) || dragged || menu;
        let lingers = self.lingers(ui.ctx(), id, busy);
        let near = flat || busy || lingers;
        let fade = ui.ctx().animate_bool(id.with("fade"), near);
        if ui.is_rect_visible(rect) {
            self.picture(ui.painter(), rect);
            if fade > 0.0
                && !flat
                && self.video().is_some()
                && let Some((_, seen, _)) = &mut self.spot
            {
                seen.max.y = seen.max.y.min(rect.bottom() - STRIP);
            }
            if !self.playing() && self.video().is_none() {
                mark(ui.painter(), rect.center(), video.hovered());
            }
        }
        if video.clicked() {
            self.toggle();
        }
        // Scrolled until only the controls' own strip is in sight.
        let strip = self
            .spot
            .is_some_and(|(rect, seen, _)| rect.intersect(seen).height() < 1.0);
        // The menu hides the video under it, and has to outlast that.
        if fade > 0.0 && (menu || flat || strip || !self.coming()) {
            let whole = rect.with_max_y(rect.bottom() + below);
            self.controls(ui, whole, id, fade);
        }
    }

    fn lingers(&self, ctx: &egui::Context, id: Id, busy: bool) -> bool {
        let active = busy || self.playing();
        let now = ctx.input(|i| i.time);
        let key = id.with("linger");
        let (mut since, was) = ctx
            .data(|d| d.get_temp::<(f64, bool)>(key))
            .unwrap_or((now, active));
        if active || was {
            since = now;
        }
        ctx.data_mut(|d| d.insert_temp(key, (since, active)));
        let left = LINGER - (now - since);
        let on = !active && left > 0.0;
        if on {
            ctx.request_repaint_after(Duration::from_secs_f64(left));
        }
        on
    }
}

/// The clip's own full screen.
const BIG: &str = "lineup-video-big";

/// Whether something that darkens the window, like a picture, is open over
/// the clip.
fn covered(ctx: &egui::Context) -> bool {
    ctx.memory(egui::Memory::top_modal_layer)
        .is_some_and(|top| top.id != Id::new(BIG))
}

/// Where Windows' engine puts the video for `rect` on screen, in the window's
/// pixels, with the part of it inside `seen` that can be seen. Overlapping
/// menus and tooltips are punched out of its window region so they draw cleanly
/// on top without hiding or pausing the clip; the video only hides when it is
/// scrolled out of sight or completely covered.
fn placed(
    ctx: &egui::Context,
    rect: Rect,
    seen: Rect,
    layer: egui::LayerId,
) -> Option<overseer_native::Placement> {
    let seen = rect.intersect(seen);
    if seen.width() < 1.0 || seen.height() < 1.0 {
        return None;
    }
    let scale = ctx.pixels_per_point();
    let pixels =
        |r: Rect| [r.left(), r.top(), r.right(), r.bottom()].map(|v| (v * scale).round() as i32);
    // Cutouts expand outward to whole physical pixels so a popup border on
    // fractional DPI scaling never shows a 1px sliver of video.
    let cutout_pixels = |r: Rect| {
        [
            (r.left() * scale).floor() as i32,
            (r.top() * scale).floor() as i32,
            (r.right() * scale).ceil() as i32,
            (r.bottom() * scale).ceil() as i32,
        ]
    };
    // Every shown area, clickable or not, since a tooltip takes no clicks.
    // Within one order egui doesn't say which is on top, so another area
    // there counts as over it.
    let mut cutouts = Vec::new();
    let covered = ctx.memory(|memory| {
        for other in memory.areas().visible_layer_ids() {
            if other == layer || other.order < layer.order {
                continue;
            }
            let Some(area) = memory.area_rect(other.id) else {
                continue;
            };
            let hit = area.intersect(seen);
            if !hit.is_positive() {
                continue;
            }
            if area.contains_rect(seen) {
                return true;
            }
            cutouts.push(cutout_pixels(hit));
        }
        false
    });
    if covered {
        return None;
    }
    Some(overseer_native::Placement {
        frame: pixels(rect),
        seen: pixels(seen),
        cutouts,
    })
}

/// How much room the controls take under a clip `high` points tall.
fn under(high: f32) -> f32 {
    if high < FLAT { STRIP } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::placed;

    fn paused(at: f64) -> super::Player {
        let mut player = super::Player::new("no such file", super::Prefs::default());
        player.engine = super::Engine::Failed { held: false };
        (player.span, player.at) = ((0.0, 20.0), at);
        player
    }

    #[test]
    fn a_skip_to_the_end_starts_over_and_two_skips_add_up() {
        let mut player = paused(2.0);
        player.seek(player.at + 5.0);
        player.seek(player.at + 5.0);
        assert!((player.at - 12.0).abs() < 1e-9 && !player.finished);
        player.seek(player.at + 50.0);
        assert!(player.finished && player.at < 20.0);
        player.seek(player.at - 5.0);
        assert!(!player.finished);
    }

    #[test]
    fn what_plays_out_of_sight_waits_without_a_sound() {
        let mut player = paused(2.0);
        player.wait();
        assert!(!player.away(), "a paused one stays paused");
        player.rest = Some(1.0);
        player.wait();
        assert!(player.away() && player.playing() && player.rest.is_none());
        assert!(!player.heard());
        player.stop();
        assert!(!player.playing());
    }

    #[test]
    fn a_loud_clip_plays_on_once_it_is_back_in_sight() {
        let mut player = paused(2.0);
        (player.top, player.prefs.volume) = (200.0, 150.0);
        player.engine = super::Engine::Wanted;
        player.open_native(&egui::Context::default());
        assert!(player.video().is_none());
        player.rest = Some(1.0);
        player.wait();
        player.open_native(&egui::Context::default());
        assert!(player.away());
    }

    #[test]
    fn a_picture_covers_a_clip_and_its_own_full_screen_does_not() {
        for (name, over) in [("lineup-picture", true), (super::BIG, false)] {
            let ctx = egui::Context::default();
            for _ in 0..2 {
                let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let _open = egui::Modal::new(egui::Id::new(name))
                        .show(ui.ctx(), |ui| ui.allocate_space(egui::vec2(9.0, 9.0)));
                });
                drawn.textures_delta.clear();
            }
            assert_eq!(super::covered(&ctx), over, "{name}");
        }
    }

    #[test]
    fn the_controls_linger_each_time_the_pointer_leaves() {
        let ctx = egui::Context::default();
        let player = paused(2.0);
        let at = |time: f64, busy: bool| {
            let mut on = false;
            let input = egui::RawInput {
                time: Some(time),
                ..egui::RawInput::default()
            };
            let mut drawn = ctx.run_ui(input, |ui| {
                on = player.lingers(ui.ctx(), egui::Id::new("clip"), busy);
            });
            drawn.textures_delta.clear();
            on
        };
        let _over = at(0.0, true);
        assert!(at(1.0, false) && !at(4.0, false));
        let _over = at(9.0, true);
        assert!(at(20.0, false), "it was over it until now");
        assert!(!at(23.0, false));
    }

    #[test]
    fn a_clip_at_the_edge_of_a_size_keeps_it() {
        let mut player = paused(2.0);
        let mut fits = |wide: f32| {
            player.fit(
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(wide, 540.0)),
                1.0,
            );
            player.side
        };
        assert_eq!(fits(960.0), 960);
        assert_eq!((fits(960.9), fits(959.5), fits(960.9)), (1200, 1200, 1200));
        assert_eq!(fits(940.0), 960);
    }

    #[test]
    fn a_sleep_isnt_time_played() {
        let mut clock = super::Clock {
            started: Some(10.0),
            seen: 12.0,
            speed: 1.0,
        };
        clock.look(12.5);
        assert_eq!(clock.started, Some(10.0));
        clock.look(612.5);
        assert_eq!(clock.started, Some(610.0));
    }

    #[test]
    fn a_strip_is_only_made_for_a_short_stretch() {
        let mut player = paused(0.0);
        player.prepare((0.0, 3600.0));
        assert!(player.strip.is_none());
        player.prepare((0.0, 60.0));
        assert!(player.strip.is_some());
    }

    /// Windows' engine puts the video where egui drew its box, in the
    /// window's pixels and cut to the part that can be seen, punches out
    /// partially overlapping menus or tooltips so the clip keeps playing, and
    /// hides it when scrolled away or completely covered.
    #[test]
    fn the_engines_video_follows_its_box_and_gives_way() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(110.0, 220.0));
        let seen = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(500.0, 100.0));
        let frame = |menu: Option<(egui::Pos2, egui::Vec2)>| {
            let mut out = None;
            let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                if let Some((at, size)) = menu {
                    let _menu = egui::Area::new(egui::Id::new("menu"))
                        .order(egui::Order::Tooltip)
                        .interactable(false)
                        .fixed_pos(at)
                        .show(ui.ctx(), |ui| {
                            ui.allocate_exact_size(size, egui::Sense::click())
                        });
                }
                out = placed(ui.ctx(), rect, seen, ui.layer_id());
            });
            drawn.textures_delta.clear();
            out
        };
        assert_eq!(
            frame(None),
            Some(overseer_native::Placement {
                frame: [10, 20, 110, 220],
                seen: [10, 20, 110, 100],
                cutouts: Vec::new(),
            })
        );
        let partial = Some((egui::pos2(40.0, 40.0), egui::vec2(40.0, 40.0)));
        let _first = frame(partial);
        let with_menu = frame(partial).expect("a partial menu cuts out without hiding the clip");
        assert_eq!(with_menu.cutouts, vec![[40, 40, 80, 80]]);
        let full = Some((egui::pos2(0.0, 0.0), egui::vec2(200.0, 200.0)));
        let _cover = frame(full);
        assert_eq!(frame(full), None);
        let _closed = frame(None);
        assert_eq!(
            frame(None).map(|p| p.cutouts),
            Some(Vec::new()),
            "cutouts clear once the menu has gone"
        );
        let away = egui::Rect::from_min_max(egui::pos2(0.0, 300.0), egui::pos2(500.0, 400.0));
        let gone = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert_eq!(placed(ui.ctx(), rect, away, ui.layer_id()), None);
        });
        drop(gone);
    }
}
