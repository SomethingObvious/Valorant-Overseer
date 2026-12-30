//! The app's side of the video process. Windows' media engine runs in a
//! second copy of the exe started with `--video`, so the memory its drivers
//! take goes back when that process ends, on leaving Lineups. A [`Video`]
//! tells it what to do and keeps what it last said.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::Placement;

/// Windows' `CREATE_NO_WINDOW` and `BELOW_NORMAL_PRIORITY_CLASS`, so the
/// game gets the CPU before the video process does.
const FLAGS: u32 = 0x0800_0000 | 0x0000_4000;

static PROCESS: Mutex<Option<Process>> = Mutex::new(None);

static NEXT: AtomicU32 = AtomicU32::new(1);

struct Process {
    child: Child,
    /// Sends it one order a line, through a thread of its own so a busy
    /// process never holds up the app's window.
    say: Sender<String>,
    clips: Clips,
}

type Clips = Arc<Mutex<HashMap<u32, Arc<Slot>>>>;

struct Slot {
    heard: Mutex<Heard>,
    wake: Box<dyn Fn() + Send + Sync>,
    on_screen: AtomicBool,
    /// Whether it was ever up.
    seen: AtomicBool,
}

#[derive(Debug)]
struct Heard {
    time: f64,
    since: Instant,
    playing: bool,
    rate: f64,
    size: Option<[u32; 2]>,
    ended: bool,
    failed: bool,
}

/// The most a clip's clock runs on after the last report, which comes every
/// 100 to 150 ms while it plays. A longer silence is the PC asleep.
const RUNS_ON: f64 = 0.3;

impl Heard {
    fn new() -> Self {
        Self {
            time: 0.0,
            since: Instant::now(),
            playing: false,
            rate: 1.0,
            size: None,
            ended: false,
            failed: false,
        }
    }

    fn now(&self) -> f64 {
        if self.playing {
            self.since
                .elapsed()
                .as_secs_f64()
                .min(RUNS_ON)
                .mul_add(self.rate, self.time)
        } else {
            self.time
        }
    }

    fn at(&mut self, time: f64) {
        (self.time, self.since) = (time, Instant::now());
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A clip played by Windows' media engine, in the video process, in a child
/// of the app's window. Dropping it stops the clip and removes the window.
pub struct Video {
    id: u32,
    slot: Arc<Slot>,
    say: Sender<String>,
    clips: Clips,
    placed: Option<Placement>,
    told: bool,
}

impl std::fmt::Debug for Video {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Video")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Video {
    /// Opens `file`, paused at its first frame and hidden until placed,
    /// starting the video process if it isn't running. `wake` is called, from
    /// another thread, whenever there is news about the clip.
    ///
    /// # Errors
    ///
    /// Why it couldn't: no window was set, or the video process wouldn't
    /// start. A clip the process can't play says so later, through
    /// [`Video::failed`].
    pub fn open(file: &str, wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let parent = crate::window::window();
        if parent.is_invalid() {
            return Err("there is no window to play the video in".to_owned());
        }
        let (say, clips) = running(parent.0 as isize)?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::new(Slot {
            heard: Mutex::new(Heard::new()),
            wake: Box::new(wake),
            on_screen: AtomicBool::new(false),
            seen: AtomicBool::new(false),
        });
        lock(&clips).insert(id, Arc::clone(&slot));
        let video = Self {
            id,
            slot,
            say,
            clips,
            placed: None,
            told: false,
        };
        video.order(&format!("open\t{file}"));
        Ok(video)
    }

    fn order(&self, what: &str) {
        let (kind, rest) = what.split_once('\t').unwrap_or((what, ""));
        let line = if rest.is_empty() {
            format!("{kind}\t{}", self.id)
        } else {
            format!("{kind}\t{}\t{rest}", self.id)
        };
        drop(self.say.send(line));
    }

    fn heard(&self) -> MutexGuard<'_, Heard> {
        lock(&self.slot.heard)
    }

    /// Plays on from where it is.
    pub fn play(&self) {
        self.order("play");
        let mut heard = self.heard();
        let now = heard.now();
        heard.at(now);
        (heard.playing, heard.ended) = (true, false);
    }

    /// Stops where it is, keeping that frame on screen.
    pub fn pause(&self) {
        self.order("pause");
        let mut heard = self.heard();
        let now = heard.now();
        heard.at(now);
        heard.playing = false;
    }

    /// Whether it is playing.
    #[must_use]
    pub fn playing(&self) -> bool {
        self.heard().playing
    }

    /// Where it has got to, in seconds.
    #[must_use]
    pub fn time(&self) -> f64 {
        self.heard().now()
    }

    /// Goes to `at` seconds, playing on from there if it was playing.
    pub fn seek(&self, at: f64) {
        self.order(&format!("seek\t{at:.3}"));
        self.heard().at(at.max(0.0));
    }

    /// Goes to `at` as [`Video::seek`] does, unless the last seek is still
    /// going, so following a dragged handle doesn't queue a seek a frame.
    pub fn scrub(&self, at: f64) {
        self.order(&format!("scrub\t{at:.3}"));
        self.heard().at(at.max(0.0));
    }

    /// Plays `rate` times as fast as recorded, the sound kept at its pitch.
    pub fn set_rate(&self, rate: f64) {
        self.order(&format!("rate\t{rate}"));
        let mut heard = self.heard();
        let now = heard.now();
        heard.at(now);
        heard.rate = rate;
    }

    /// How loud, from 0 for silent to 1 for as recorded.
    pub fn set_volume(&self, share: f64) {
        self.order(&format!("volume\t{}", share.clamp(0.0, 1.0)));
    }

    /// The video's width and height, once the engine has read them.
    #[must_use]
    pub fn size(&self) -> Option<[u32; 2]> {
        self.heard().size
    }

    /// Whether it played to the end since this was last asked.
    #[must_use]
    pub fn take_ended(&self) -> bool {
        std::mem::take(&mut self.heard().ended)
    }

    /// Whether the video is up on screen, as the video process last said.
    /// Until it is, whatever the app drew under it shows.
    #[must_use]
    pub fn on_screen(&self) -> bool {
        self.slot.on_screen.load(Ordering::Relaxed)
    }

    /// Whether any of its picture was ever up on screen. Its size can be known
    /// and its clock can run before that.
    #[must_use]
    pub fn seen(&self) -> bool {
        self.slot.seen.load(Ordering::Relaxed)
    }

    /// Whether the engine couldn't read or play the file, or the video
    /// process has gone.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.heard().failed
    }

    /// Puts the video at `shown`'s frame in the window's client area, showing
    /// only the part inside `seen` minus any overlapping `cutouts`, or hides
    /// it. The video process waits for a frame before it shows the window.
    pub fn place(&mut self, shown: Option<Placement>) {
        if self.told && self.placed == shown {
            return;
        }
        let line = shown.as_ref().map(|place| {
            let mut order = format!(
                "place\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                place.frame[0],
                place.frame[1],
                place.frame[2],
                place.frame[3],
                place.seen[0],
                place.seen[1],
                place.seen[2],
                place.seen[3],
            );
            for [l, t, r, b] in &place.cutouts {
                let _written = write!(order, "\t{l}\t{t}\t{r}\t{b}");
            }
            order
        });
        (self.placed, self.told) = (shown, true);
        match line {
            Some(order) => self.order(&order),
            None => self.order("hide"),
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        self.order("close");
        lock(&self.clips).remove(&self.id);
    }
}

fn running(parent: isize) -> Result<(Sender<String>, Clips), String> {
    let mut process = lock(&PROCESS);
    if process
        .as_mut()
        .is_none_or(|p| !matches!(p.child.try_wait(), Ok(None)))
    {
        *process = Some(start(parent)?);
    }
    let found = process
        .as_ref()
        .map(|p| (p.say.clone(), Arc::clone(&p.clips)));
    drop(process);
    found.ok_or_else(|| "the video process didn't start".to_owned())
}

fn start(parent: isize) -> Result<Process, String> {
    let exe = std::env::current_exe().map_err(|e| format!("can't find Overseer's exe: {e}"))?;
    let mut child = Command::new(exe)
        .args(["--video", &parent.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(FLAGS)
        .spawn()
        .map_err(|e| format!("the video process didn't start: {e}"))?;
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        drop(child.kill());
        return Err("the video process has no input or output".to_owned());
    };
    let (say, orders) = channel::<String>();
    drop(std::thread::spawn(move || {
        for line in orders {
            if writeln!(input, "{line}")
                .and_then(|()| input.flush())
                .is_err()
            {
                break;
            }
        }
    }));
    let clips: Clips = Arc::default();
    let heard = Arc::clone(&clips);
    drop(std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            hear(&heard, &line);
        }
        // Gone, so every clip it had fails and the app falls back to ffmpeg.
        for slot in lock(&heard).values() {
            lock(&slot.heard).failed = true;
            (slot.wake)();
        }
    }));
    Ok(Process { child, say, clips })
}

fn hear(clips: &Clips, line: &str) {
    let mut parts = line.split('\t');
    let (Some(kind), Some(id)) = (
        parts.next(),
        parts.next().and_then(|i| i.parse::<u32>().ok()),
    ) else {
        return;
    };
    let Some(slot) = lock(clips).get(&id).cloned() else {
        return;
    };
    let rest: Vec<&str> = parts.collect();
    let mut heard = lock(&slot.heard);
    let news = match (kind, rest.as_slice()) {
        ("state", [time, playing]) => {
            if let Ok(time) = time.parse() {
                heard.at(time);
            }
            // The app may have drawn its last frame before this came.
            let was = std::mem::replace(&mut heard.playing, *playing == "1");
            was != heard.playing
        }
        ("size", [wide, tall]) => {
            heard.size = wide.parse().ok().zip(tall.parse().ok()).map(Into::into);
            true
        }
        ("ended", []) => {
            (heard.ended, heard.playing) = (true, false);
            true
        }
        ("failed", []) => {
            heard.failed = true;
            true
        }
        ("shown", [on]) => {
            slot.on_screen.store(*on == "1", Ordering::Relaxed);
            slot.seen.fetch_or(*on == "1", Ordering::Relaxed);
            true
        }
        _ => false,
    };
    drop(heard);
    if news {
        (slot.wake)();
    }
}

/// Ends the video process, giving back everything Windows' media engine and
/// its drivers took, since Windows frees all a process held when it ends. The
/// next clip starts it again, which takes a moment.
pub fn let_go() {
    let process = lock(&PROCESS).take();
    if let Some(mut process) = process {
        drop(process.child.kill());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{Clips, Heard, Slot, hear, lock};

    #[test]
    fn a_clip_doesnt_play_through_a_sleep() {
        let mut heard = Heard::new();
        (heard.time, heard.playing) = (2.0, true);
        if let Some(then) = heard.since.checked_sub(std::time::Duration::from_secs(60)) {
            heard.since = then;
        }
        assert!(heard.now() < 2.5, "{heard:?}");
    }

    #[test]
    fn what_the_video_process_says_is_kept() {
        let clips: Clips = Arc::default();
        let woken = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&woken);
        let slot = Arc::new(Slot {
            heard: Mutex::new(Heard::new()),
            wake: Box::new(move || {
                counted.fetch_add(1, Ordering::Relaxed);
            }),
            on_screen: AtomicBool::new(false),
            seen: AtomicBool::new(false),
        });
        lock(&clips).insert(7, Arc::clone(&slot));
        hear(&clips, "size	7	1080	1920");
        hear(&clips, "state	7	2.500	1");
        hear(&clips, "state	7	2.600	1");
        hear(&clips, "state	8	9.000	0");
        hear(&clips, "not a line");
        let heard = lock(&slot.heard);
        assert_eq!(heard.size, Some([1080, 1920]));
        assert!(heard.playing && heard.now() >= 2.5, "{heard:?}");
        drop(heard);
        hear(&clips, "ended	7");
        let heard = lock(&slot.heard);
        assert!(heard.ended && !heard.playing, "{heard:?}");
        drop(heard);
        assert_eq!(woken.load(Ordering::Relaxed), 3);
        hear(&clips, "shown	7	1");
        assert!(slot.on_screen.load(Ordering::Relaxed));
        hear(&clips, "shown	7	0");
        assert!(!slot.on_screen.load(Ordering::Relaxed));
    }

    #[test]
    fn a_clip_is_seen_once_it_was_up_and_not_once_its_size_is_known() {
        let clips: Clips = Arc::default();
        let slot = Arc::new(Slot {
            heard: Mutex::new(Heard::new()),
            wake: Box::new(|| {}),
            on_screen: AtomicBool::new(false),
            seen: AtomicBool::new(false),
        });
        lock(&clips).insert(7, Arc::clone(&slot));
        let (say, _orders) = std::sync::mpsc::channel();
        let video = super::Video {
            id: 7,
            slot,
            say,
            clips: Arc::clone(&clips),
            placed: None,
            told: false,
        };
        hear(&clips, "size	7	1080	1920");
        hear(&clips, "state	7	1.100	1");
        assert!(!video.seen(), "its picture was never up");
        hear(&clips, "shown	7	1");
        hear(&clips, "shown	7	0");
        assert!(video.seen(), "being hidden doesn't undo it");
    }
}
