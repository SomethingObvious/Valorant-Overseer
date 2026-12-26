//! Runs the installer on a thread and passes its output back line by line,
//! because fetching Python takes a minute and a window that stops painting
//! that long gets force quit.

use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::Builder;

use crate::payload;
use crate::plan::{REGIONS, install_args, survey};

#[derive(Debug, Clone)]
pub(crate) enum Line {
    Said(String),
    Done(bool),
}

#[derive(Debug)]
pub(crate) struct Running {
    lines: Receiver<Line>,
    /// The installer's process, or 0 while there is none.
    script: Arc<AtomicU32>,
}

impl Running {
    pub(crate) fn drain(&self) -> Vec<Line> {
        self.lines.try_iter().collect()
    }

    /// Ends the installer with everything it started, such as winget, and says
    /// whether there was one. Setup's own unpacking is quick and isn't stopped.
    pub(crate) fn stop(&self) -> bool {
        let id = self.script.load(Ordering::SeqCst);
        id != 0
            && Command::new(payload::shipped("taskkill.exe"))
                .args(["/PID", &id.to_string(), "/T", "/F"])
                .creation_flags(payload::NO_WINDOW)
                .output()
                .is_ok_and(|done| done.status.success())
    }

    #[cfg(test)]
    pub(crate) fn idle() -> (Self, Sender<Line>) {
        let (tx, lines) = channel();
        let script = Arc::default();
        (Self { lines, script }, tx)
    }

    #[cfg(test)]
    fn next_within(&self, timeout: std::time::Duration) -> Option<Line> {
        self.lines.recv_timeout(timeout).ok()
    }
}

pub(crate) fn start<W>(root: &Path, region: &str, carried: Option<&Path>, wake: W) -> Running
where
    W: Fn() + Clone + Send + 'static,
{
    let (tx, lines) = channel();
    let process = Arc::new(AtomicU32::new(0));
    let running = Arc::clone(&process);
    let script = root.join("scripts").join("install.ps1");
    let args = install_args(&script, region);
    let root = root.to_path_buf();
    let carried = carried.map(Path::to_path_buf);
    // Kept back, because a thread that never starts takes its sender with it.
    let (tx_back, wake_back) = (tx.clone(), wake.clone());
    let spawned = Builder::new()
        .name("overseer-install".to_owned())
        .spawn(move || {
            if let Some(exe) = carried {
                if let Err(why) = payload::unpack(&exe, &root) {
                    fail(&tx, &wake, &format!("  x {why}"));
                    return;
                }
                drop(tx.send(Line::Said(format!(
                    "  + Unpacked the app into {}",
                    root.display()
                ))));
                wake();
            }
            watch(&args, &root, &running, &tx, &wake);
        });
    if let Err(e) = spawned {
        fail(
            &tx_back,
            &wake_back,
            &format!("Couldn't start the installer: {e}"),
        );
    }
    Running {
        lines,
        script: process,
    }
}

fn watch<W>(args: &[String], root: &Path, running: &AtomicU32, tx: &Sender<Line>, wake: &W)
where
    W: Fn() + Clone + Send,
{
    // Setup has no console of its own, so without this Windows opens one,
    // and closing it would stop the install halfway.
    let child = Command::new(payload::shipped(payload::POWERSHELL))
        .args(args)
        .current_dir(root)
        .creation_flags(payload::NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            fail(tx, wake, &format!("Couldn't start the installer: {e}"));
            return;
        }
    };
    running.store(child.id(), Ordering::SeqCst);
    // Stdout and stderr are read at the same time, because the installer
    // blocks as soon as it fills a pipe that nobody is reading. pip and
    // PowerShell itself say what went wrong on stderr.
    std::thread::scope(|s| {
        if let Some(err) = child.stderr.take() {
            let (err_tx, err_wake) = (tx.clone(), wake.clone());
            let reader = Builder::new().spawn_scoped(s, move || pass(err, &err_tx, &err_wake));
            if let Err(e) = reader {
                drop(tx.send(Line::Said(format!(
                    "Couldn't read the installer's errors: {e}"
                ))));
            }
        }
        if let Some(out) = child.stdout.take() {
            pass(out, tx, wake);
        }
    });
    let ok = child.wait().is_ok_and(|status| status.success());
    // While `child` is held, Windows gives its number to no other process.
    running.store(0, Ordering::SeqCst);
    drop(tx.send(Line::Done(ok)));
    wake();
}

fn pass(pipe: impl Read, tx: &Sender<Line>, wake: &impl Fn()) {
    // Bytes rather than `lines()`, which gives up at the first line that isn't
    // UTF-8 and loses the rest. Windows PowerShell writes in the console's
    // code page, so an accent in the user's folder name is enough.
    for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
        let text = String::from_utf8_lossy(&line);
        let text = text.strip_suffix('\r').unwrap_or(&text);
        drop(tx.send(Line::Said(text.to_owned())));
        wake();
    }
}

fn fail(tx: &Sender<Line>, wake: &impl Fn(), why: &str) {
    drop(tx.send(Line::Said(why.to_owned())));
    drop(tx.send(Line::Done(false)));
    wake();
}

/// Installs without a window. A region nobody asked for is the one already
/// set, or else na.
pub(crate) fn silent(
    root: &Path,
    asked: Option<usize>,
    carried: Option<&Path>,
) -> Result<(), String> {
    let survey = survey(root, carried.is_some());
    if let Some(stop) = survey.findings.iter().find(|f| f.blocking) {
        return Err(format!("{}: {}", stop.what, stop.detail));
    }
    let region = asked
        .or(survey.region)
        .and_then(|at| REGIONS.get(at))
        .map_or("na", |r| r.0);
    if let Some(exe) = carried {
        payload::unpack(exe, root)?;
    }
    let script = root.join("scripts").join("install.ps1");
    let args = install_args(&script, region);
    let ran = Command::new(payload::shipped(payload::POWERSHELL))
        .args(&args)
        .current_dir(root)
        .creation_flags(payload::NO_WINDOW)
        .status()
        .map_err(|e| format!("Couldn't start the installer: {e}"))?;
    if ran.success() {
        return Ok(());
    }
    let log = root.join(".overseer").join("install.log");
    Err(format!("The install failed. {} says why.", log.display()))
}

/// Shows `message` in a Windows message box, for when setup has no window.
pub(crate) fn tell(message: &str) {
    let script = "Add-Type -AssemblyName System.Windows.Forms; \
        $null = [System.Windows.Forms.MessageBox]::Show($env:OVERSEER_SAYS, 'Valorant Overseer Setup', 'OK', 'Error')";
    drop(
        Command::new(payload::shipped(payload::POWERSHELL))
            .args(["-NoProfile", "-Command", script])
            .env("OVERSEER_SAYS", message)
            // PowerShell 7's, which Windows PowerShell can't load Add-Type from.
            .env_remove("PSModulePath")
            .creation_flags(payload::NO_WINDOW)
            .status(),
    );
}

/// Where a silent install says why it stopped. It isn't in the install folder,
/// which can be the thing that setup can't write to.
pub(crate) fn log_file() -> PathBuf {
    // Where eframe keeps the place of setup's window, which the uninstaller deletes.
    std::env::var_os("APPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("Valorant Overseer setup")
        .join("setup.log")
}

pub(crate) fn write_down(log: &Path, why: &str) {
    if let Some(folder) = log.parent() {
        drop(std::fs::create_dir_all(folder));
    }
    drop(std::fs::write(log, format!("{why}\r\n")));
}

pub(crate) fn open(root: &Path) -> std::io::Result<()> {
    Command::new(root.join("overseer.exe"))
        .current_dir(root)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use super::{Line, Running, silent, start, write_down};

    fn finish(running: &Running, patience: Duration) -> (Vec<String>, Option<bool>) {
        let mut said = Vec::new();
        while let Some(line) = running.next_within(patience) {
            match line {
                Line::Said(text) => said.push(text),
                Line::Done(ok) => return (said, Some(ok)),
            }
        }
        (said, None)
    }

    #[test]
    fn a_missing_installer_still_finishes() {
        let running = start(Path::new("Z:/nowhere"), "na", None, || {});
        let (_, done) = finish(&running, Duration::from_secs(5));
        assert_eq!(done, Some(false), "the installer never reported an ending");
    }

    #[test]
    fn stopping_the_installer_ends_what_it_started_too() {
        let root = std::env::temp_dir().join(format!("overseer-setup-stop-{}", std::process::id()));
        let scripts = root.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(
            scripts.join("install.ps1"),
            "[Console]::Out.WriteLine('started')\nping.exe -n 60 127.0.0.1\n",
        )
        .unwrap();
        let running = start(&root, "na", None, || {});
        // ping keeps the pipe open, so an ending means that it went as well.
        let first = running.next_within(Duration::from_secs(30));
        let said = matches!(first, Some(Line::Said(text)) if text == "started");
        let stopped = running.stop();
        let (_, done) = finish(&running, Duration::from_secs(10));
        let again = running.stop();
        drop(std::fs::remove_dir_all(&root));
        assert!(said && stopped);
        assert_eq!(done, Some(false));
        assert!(!again, "there was nothing left to stop");
    }

    #[test]
    fn a_silent_refusal_is_written_down() {
        let log =
            std::env::temp_dir().join(format!("overseer-setup-test-{}.log", std::process::id()));
        write_down(&log, "This folder: The drive is full.");
        let kept = std::fs::read_to_string(&log).unwrap();
        drop(std::fs::remove_file(&log));
        assert_eq!(kept, "This folder: The drive is full.\r\n");
    }

    #[test]
    fn a_silent_install_stops_where_the_wizard_would() {
        let refused = silent(Path::new("Z:/nowhere"), Some(0), None);
        assert!(refused.is_err_and(|why| why.contains("install.ps1")));
    }

    /// 100 KB on stderr while stdout is still open, starting with a byte
    /// that isn't UTF-8. Reading one pipe at a time leaves both sides waiting
    /// on each other.
    #[test]
    fn a_noisy_stderr_does_not_stall_the_installer() {
        let root =
            std::env::temp_dir().join(format!("overseer-setup-noisy-{}", std::process::id()));
        let scripts = root.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(
            scripts.join("install.ps1"),
            "[Console]::Out.WriteLine('  + before')\n\
             $b = [byte[]](@(0x82, 10) + @(120) * 100000 + @(10))\n\
             [Console]::OpenStandardError().Write($b, 0, $b.Length)\n\
             [Console]::Out.WriteLine('  + after')\n",
        )
        .unwrap();

        let running = start(&root, "na", None, || {});
        let (said, done) = finish(&running, Duration::from_secs(30));
        drop(std::fs::remove_dir_all(&root));

        let sizes: Vec<usize> = said.iter().map(String::len).collect();
        assert_eq!(done, Some(true), "stalled after lines of {sizes:?} bytes");
        let (out, err): (Vec<&String>, Vec<&String>) =
            said.iter().partition(|line| line.starts_with("  + "));
        assert_eq!(out, ["  + before", "  + after"]);
        let wall = "x".repeat(100_000);
        assert!(
            err == ["\u{FFFD}", wall.as_str()],
            "stderr came through as lines of {sizes:?} bytes"
        );
    }
}
