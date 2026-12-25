//! The ffmpeg and ffplay processes behind a clip that Windows cannot open.

use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

const AHEAD: usize = 4;

pub(super) type Frame = ([usize; 2], Vec<u8>);

/// An ffmpeg or an ffplay, which ends when nothing holds it any more.
pub(super) struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

/// An ffmpeg decoding `file` from `from` for `length` seconds, or one frame
/// without one, at `fps` and no more than `side` pixels on its longest side.
/// A thread reads its frames off it, and each comes out as a PPM, whose
/// header says how big it is. A `paced` one is read no faster than it plays.
pub(super) fn decode(
    file: &str,
    (from, length, paced): (f64, Option<f64>, bool),
    (side, fps): (usize, f64),
) -> std::io::Result<(Process, Receiver<Frame>)> {
    // A clip still being cut has no file yet, and an ffmpeg started on it
    // would only keep the window redrawing until it gave up.
    if !std::path::Path::new(file).is_file() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let mut command = Command::new(program("ffmpeg"));
    command.args(["-v", "error", "-nostdin"]);
    if paced {
        // One thread still decodes a 1080x1920 clip four times faster than
        // it plays at 1.25x, and spreading it over every core took 20 to 50%
        // more CPU time for the same frames.
        command.args(["-threads", "1"]);
    }
    command.args(["-ss", &format!("{from:.3}"), "-i", file]);
    match length {
        Some(length) => command.args(["-t", &format!("{length:.3}")]),
        None => command.args(["-frames:v", "1"]),
    };
    let fit = format!(
        "fps={fps},scale='min({side},iw)':'min({side},ih)':\
         force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bilinear"
    );
    command.args([
        "-an",
        "-vf",
        &fit,
        "-f",
        "image2pipe",
        "-c:v",
        "ppm",
        "-pix_fmt",
        "rgb24",
        "pipe:1",
    ]);
    let mut process = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(crate::NO_WINDOW | crate::BELOW_NORMAL)
        .spawn()
        .map(Process)?;
    let Some(out) = process.0.stdout.take() else {
        return Err(std::io::Error::other("ffmpeg started without an output"));
    };
    let (sender, frames) = sync_channel(AHEAD);
    drop(std::thread::spawn(move || read_frames(out, &sender)));
    Ok((process, frames))
}

fn read_frames(out: ChildStdout, sender: &SyncSender<Frame>) {
    let mut out = BufReader::new(out);
    while let Some(size) = header(&mut out) {
        let mut pixels = vec![0; size[0] * size[1] * 3];
        if out.read_exact(&mut pixels).is_err() || sender.send((size, pixels)).is_err() {
            return;
        }
    }
}

/// The width and height a PPM's header gives, like `P6\n640 360\n255\n`,
/// reading up to the one blank after it where the pixels start.
fn header(out: &mut impl BufRead) -> Option<[usize; 2]> {
    let mut words: Vec<Vec<u8>> = Vec::new();
    let mut word = Vec::new();
    while words.len() < 4 {
        let mut byte = [0];
        out.read_exact(&mut byte).ok()?;
        if byte[0].is_ascii_whitespace() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        } else {
            word.push(byte[0]);
        }
    }
    let number = |w: &[u8]| std::str::from_utf8(w).ok()?.parse::<usize>().ok();
    match words.as_slice() {
        [magic, w, h, max] if magic == b"P6" && max == b"255" => {
            Some([number(w)?, number(h)?]).filter(|[w, h]| *w > 0 && *h > 0)
        }
        _ => None,
    }
}

/// Plays `file`'s sound from `from` for `length` seconds of the video at
/// `volume` percent and `speed` times as fast, in an ffplay with no window.
pub(super) fn sound(
    file: &str,
    from: f64,
    length: f64,
    volume: f32,
    speed: f32,
) -> std::io::Result<Process> {
    let tempo = if speed < 0.5 {
        format!("atempo=0.5,atempo={:.3}", speed / 0.5)
    } else {
        format!("atempo={speed:.3}")
    };
    Command::new(program("ffplay"))
        .args(["-nodisp", "-autoexit", "-loglevel", "quiet"])
        .args([
            "-ss",
            &format!("{:.3}", from.max(0.0)),
            "-t",
            &format!("{length:.3}"),
        ])
        .args(["-af", &format!("{tempo},volume={:.2}", volume / 100.0)])
        .args(["-i", file])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(crate::NO_WINDOW | crate::BELOW_NORMAL)
        .spawn()
        .map(Process)
}

/// Where `name`, like `ffmpeg`, is: winget's copy when it has one, the same
/// one the backend picks, or else whichever is first on PATH. winget keeps a
/// link to it, or without Developer Mode leaves it in its package folder,
/// where a newer build sits in a newer folder.
fn program(name: &str) -> std::path::PathBuf {
    let exe = format!("{name}.exe");
    let winget = std::env::var_os("LOCALAPPDATA").map(|local| {
        std::path::PathBuf::from(local)
            .join("Microsoft")
            .join("WinGet")
    });
    let Some(winget) = winget else {
        return std::path::PathBuf::from(name);
    };
    let linked = winget.join("Links").join(&exe);
    if linked.is_file() {
        return linked;
    }
    let packages = std::fs::read_dir(winget.join("Packages"))
        .into_iter()
        .flatten()
        .flatten();
    packages
        .flat_map(|package| {
            let builds = std::fs::read_dir(package.path())
                .into_iter()
                .flatten()
                .flatten();
            let nested: Vec<_> = builds.map(|b| b.path().join("bin").join(&exe)).collect();
            std::iter::once(package.path().join(&exe)).chain(nested)
        })
        .filter(|path| path.is_file())
        .max_by_key(|path| path.metadata().and_then(|m| m.modified()).ok())
        .unwrap_or_else(|| std::path::PathBuf::from(name))
}

#[cfg(test)]
mod tests {
    use super::header;

    #[test]
    fn a_frame_header_gives_its_size() {
        let mut read = &b"P6\n360 640\n255\nRGB"[..];
        assert_eq!(header(&mut read), Some([360, 640]));
        assert_eq!(read, b"RGB");
        assert_eq!(header(&mut &b"P5\n2 2\n255\n"[..]), None);
        assert_eq!(header(&mut &b"P6\n0 2\n255\n"[..]), None);
        assert_eq!(header(&mut &b"P6\n2"[..]), None);
    }
}
