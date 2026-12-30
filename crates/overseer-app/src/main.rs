//! The Valorant Overseer window.
//!
//! It opens on the integrated GPU, draws the board the backend sends, and
//! costs nothing while nothing changes. `--probe` prints what it found and
//! exits, so the gate can check those claims. Why this is egui and not a web
//! view is in `crates/README.md`.

// A console program started from the shortcut gets a terminal of its own.
// A script that wants the startup lines still gets them through the handles
// it passes.
#![windows_subsystem = "windows"]

mod app;
mod board;
mod career;
mod controls;
mod header;
mod history;
mod hotkey;
mod instance;
mod lineups;
mod machine;
mod notes;
mod offline;
mod overlay;
mod panel;
mod perf;
mod probe;
mod recap;
mod settings;
mod shot;
mod sort;
mod store;
mod tray;
mod update;
mod view;

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::NativeOptions;
use egui::ViewportBuilder;
use overseer_ui::draw::{self, Draw};

/// Wide enough for the board and the panel, and short enough for a 1080p
/// screen with a task bar.
const INITIAL_SIZE: [f32; 2] = [1280.0, 800.0];
const MINIMUM_SIZE: [f32; 2] = [520.0, 360.0];

/// How many panics a session writes down. A frame that panics every time
/// would otherwise add a backtrace sixty times a second.
const PANICS_KEPT: usize = 20;

/// Writes a panic to `.overseer\window-crash.log`. The window has no
/// console, so a panic otherwise closes it with nothing said anywhere.
fn keep_panics(root: &Path) {
    static SEEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = root.to_path_buf();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if SEEN.fetch_add(1, Ordering::Relaxed) >= PANICS_KEPT {
            return;
        }
        let trace = std::backtrace::Backtrace::force_capture();
        write_down(&root, &format!("{info}\n{trace}"));
        before(info);
    }));
}

pub(crate) fn write_down(root: &Path, what: &str) {
    let when = update::since_epoch().as_secs();
    let entry = format!("{when} v{} {what}\n", env!("CARGO_PKG_VERSION"));
    let folder = root.join(".overseer");
    drop(
        std::fs::create_dir_all(&folder)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(folder.join("window-crash.log"))
            })
            .and_then(|mut file| std::io::Write::write_all(&mut file, entry.as_bytes())),
    );
}

/// The hold on being the only copy. When another one is open its window is
/// shown, or the error says why it can't be.
fn only_copy() -> Result<Option<overseer_native::Signal>, Option<&'static str>> {
    match instance::claim(instance::NAME) {
        instance::Start::First(signal) if !instance::older(instance::PORT) => Ok(Some(signal)),
        instance::Start::Unguarded => Ok(None),
        instance::Start::OutOfReach => Err(Some(
            "Overseer is already open as administrator. Use that window, or close it and open Overseer again.",
        )),
        instance::Start::First(_) | instance::Start::Second => {
            let open = || overseer_native::is_open(TITLE);
            let shows = instance::wait_for(open, std::time::Duration::from_secs(15));
            Err((!shows).then_some("Overseer is already running, but its window isn't up. Give it a minute. If nothing shows, end overseer.exe in Task Manager and open Overseer again."))
        }
    }
}

fn main() {
    let mut args = std::env::args().skip_while(|a| a != "--video").skip(1);
    if let Some(parent) = args.next().and_then(|p| p.parse::<isize>().ok()) {
        std::process::exit(overseer_native::serve(parent));
    }
    let root = install_root();
    keep_panics(&root);
    if std::env::args().any(|a| a == "--probe") {
        probe::report(&root);
        return;
    }
    let signal = match only_copy() {
        Ok(signal) => signal,
        Err(why) => {
            if let Some(why) = why {
                overseer_native::alert(why);
            }
            return;
        }
    };
    let served = serve(&root);

    let mut viewport = ViewportBuilder::default()
        .with_title(TITLE)
        // Windows' text size becomes the window's zoom only once it is made.
        .with_inner_size(INITIAL_SIZE.map(|side| side * overseer_native::text_scale()))
        .with_decorations(false)
        .with_app_id("valorant-overseer");
    if let Some(icon) = overseer_ui::art::logo_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let signal = std::cell::Cell::new(signal);
    let served = std::cell::Cell::new(Some(served));
    let made = std::cell::Cell::new(false);
    let run = |draw: Draw| {
        let mut options = NativeOptions {
            viewport: viewport.clone(),
            renderer: if draw == Draw::OpenGl {
                eframe::Renderer::Glow
            } else {
                eframe::Renderer::Wgpu
            },
            // The integrated adapter, so a laptop with two GPUs leaves the
            // discrete one to VALORANT. Flat shapes, text and one shader that
            // touches each pixel once need nothing more.
            wgpu_options: draw::low_power_wgpu(draw),
            ..NativeOptions::default()
        };

        // Windows shows a window as it maximizes it, so one saved maximized
        // would show blank before its first frame. The app maximizes it once
        // that is drawn.
        options.window_builder = Some(Box::new(|builder| builder.with_maximized(false)));

        eframe::run_native(
            TITLE,
            options,
            Box::new(|cc| {
                made.set(true);
                let given = (signal.take(), served.take().unwrap_or(Ok(None)));
                Ok(Box::new(app::Overseer::new(cc, &root, given).resumed()))
            }),
        )
    };
    if std::env::args().any(|a| a == AGAIN) {
        // The driver that went is often still being swapped for a new one,
        // and until that is done only the software renderer opens.
        let _found = instance::wait_for(overseer_native::any_gpu, STEADY);
    }
    let opened = std::time::Instant::now();
    match first_that_opens(&made, &CLOSED, run) {
        Ended::Closed => {}
        Ended::Crashed(draw, why) => {
            if let Some(why) = why {
                write_down(&root, &format!("the window stopped drawing: {why}"));
            }
            again(opened.elapsed(), draw);
        }
        Ended::NeverOpened(why) => {
            // Another click on the shortcut tries again while the box is up.
            drop(signal.take());
            let why = why.unwrap_or_default();
            write_down(&root, &format!("the window didn't open: {why}"));
            overseer_native::alert(format!("{NO_RENDERER}\n\n{why}").trim_end());
        }
    }
}

/// Whether a close of the window went through.
pub(crate) static CLOSED: AtomicBool = AtomicBool::new(false);

/// How the window ended, with what the renderer said if it said anything.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Closed,
    Crashed(Draw, Option<String>),
    NeverOpened(Option<String>),
}

/// Tries each way of drawing until one makes the window, and runs it.
fn first_that_opens(
    made: &std::cell::Cell<bool>,
    closed: &AtomicBool,
    run: impl Fn(Draw) -> eframe::Result,
) -> Ended {
    let mut said = None;
    for draw in draw::DRAWS {
        if draw == Draw::Software {
            overseer_native::one_core();
        }
        // When the graphics driver goes away under it, which a driver update
        // does, the painter panics, or returns an error through OpenGL.
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(draw)));
        let why = match ran {
            Ok(Ok(())) if made.get() => return Ended::Closed,
            Ok(Ok(())) => return Ended::NeverOpened(said),
            Ok(Err(why)) => Some(why.to_string()),
            Err(_) => None,
        };
        // One frame is still drawn after that, and it can fail too.
        if closed.load(Ordering::Relaxed) {
            return Ended::Closed;
        }
        if made.get() {
            return Ended::Crashed(draw, why);
        }
        said = why.or(said);
    }
    Ended::NeverOpened(said)
}

const TITLE: &str = "Valorant Overseer";

/// Given to the Overseer that takes over from one whose drawing crashed.
const AGAIN: &str = "--again";

const NO_RENDERER: &str = "Overseer couldn't open its window. Update or reinstall your graphics driver, restart your PC, then open Overseer again. .overseer\\window-crash.log says more.";

/// How long a window has to have been up before a crash opens another. One
/// that keeps crashing at the start would otherwise never stop.
const STEADY: std::time::Duration = std::time::Duration::from_secs(60);

/// Opens Overseer again after its drawing crashed, as a new process since
/// nothing of the old driver can be kept, or says that it crashed.
fn again(lasted: std::time::Duration, draw: Draw) {
    let opened = lasted >= STEADY
        && std::env::current_exe().is_ok_and(|exe| {
            let mut next = std::process::Command::new(exe);
            if draw != Draw::Software {
                next.arg(AGAIN);
            }
            overseer_native::launch(&mut next).is_ok()
        });
    if !opened {
        overseer_native::alert(
            "Overseer closed because of a problem with your graphics driver. Open it again, and if it keeps closing, restart your PC. .overseer\\window-crash.log says more.",
        );
    }
}

/// Windows' `CREATE_NO_WINDOW`, for every program the window starts.
pub(crate) const NO_WINDOW: u32 = 0x0800_0000;
/// Windows' `BELOW_NORMAL_PRIORITY_CLASS`, for the backend and the clip
/// programs. The backend fetches whole lobbies' match histories in bursts,
/// and the game should win the CPU when they meet. Everything the backend
/// starts inherits it.
pub(crate) const BELOW_NORMAL: u32 = 0x0000_4000;

/// Windows' own folder. A program that ships with Windows is started by its
/// full path under it, since one asked for by name is looked for beside
/// overseer.exe first.
pub(crate) fn windows() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

pub(crate) fn explorer() -> std::process::Command {
    std::process::Command::new(windows().join("explorer.exe"))
}

/// What opens `folder` in Explorer, quoted by hand because Explorer splits a
/// path at a comma or an equals sign otherwise.
fn folder_window(folder: &Path) -> std::process::Command {
    let mut quoted = std::ffi::OsString::from("\"");
    quoted.push(folder);
    quoted.push("\"");
    let mut command = explorer();
    command.raw_arg(quoted);
    command
}

pub(crate) fn open_folder(folder: &Path) {
    drop(overseer_native::launch(&mut folder_window(folder)));
}

pub(crate) type Served = Result<Option<std::process::Child>, String>;

/// Starts the backend in `root`, or says why it can't run. With no root, as
/// in a test, it starts nothing.
pub(crate) fn serve(root: &Path) -> Served {
    let python = root.join(".venv").join("Scripts").join("python.exe");
    let launcher = root.join("backend").join("run.py");
    if root.as_os_str().is_empty() {
        return Ok(None);
    }
    if !launcher.is_file() {
        return Err(format!(
            "Its backend isn't in {}. Run the setup again to repair it. Your settings and lineups are kept.",
            root.display()
        ));
    }
    if !python.is_file() {
        return Err(
            "Its Python environment is missing, which happens before Overseer is installed or when an install stops partway. Run install.bat in Overseer's folder to repair it. Your settings and lineups are kept."
                .to_owned(),
        );
    }
    if let Some(why) = broken(root) {
        return Err(why);
    }
    let mut command = std::process::Command::new(python);
    command
        .arg(launcher)
        .args(["--prod", "--parent"])
        .arg(std::process::id().to_string())
        .current_dir(root)
        // Left set by another program, either of these points this Python at
        // that program's files, and with the first it doesn't start at all.
        .env_remove("PYTHONHOME")
        .env_remove("PYTHONPATH")
        // Printing a name or a path with a letter outside this PC's code
        // page raises, which a player's name does on most PCs.
        .env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(NO_WINDOW | BELOW_NORMAL);
    // It inherits this process's cores, which are down to one when the
    // window is drawn in software.
    overseer_native::on_every_core(|| command.spawn())
        .map(Some)
        .map_err(|why| format!("Overseer's backend didn't start: {why}."))
}

/// Why the install in `root` can't run, when the Python its environment was
/// made from is gone. Updating or removing Python does that, and the
/// environment's own python.exe then exits as soon as it starts.
fn broken(root: &Path) -> Option<String> {
    let settings = std::fs::read_to_string(root.join(".venv").join("pyvenv.cfg")).ok()?;
    let home = settings.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "home").then(|| value.trim().to_owned())
    })?;
    let home = Path::new(&home);
    (!home.join("python.exe").is_file()).then(|| {
        let name = home.file_name().map_or_else(|| home.display().to_string(), |n| n.to_string_lossy().into_owned());
        format!(
            "Its Python ({name}) is gone, which happens when Python is updated or removed. Run install.bat in Overseer's folder to repair it. Your settings and lineups are kept."
        )
    })
}

fn install_root() -> PathBuf {
    if let Some(from_env) = std::env::var_os("OVERSEER_ROOT") {
        return PathBuf::from(from_env);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| root_of(&exe).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The nearest folder above `exe` that is an install, or a release that was
/// only unzipped and has no `.overseer` yet.
fn root_of(exe: &Path) -> Option<&Path> {
    exe.ancestors()
        .find(|dir| dir.join(".overseer").is_dir() || dir.join("backend").join("run.py").is_file())
        .or_else(|| exe.parent())
}

#[cfg(test)]
mod tests {
    use super::{
        AtomicBool, Draw, Ended, Ordering, broken, first_that_opens, folder_window, root_of, serve,
        write_down,
    };

    #[test]
    fn a_renderer_that_fails_once_the_window_is_up_is_a_crash() {
        let (made, closed) = (std::cell::Cell::new(false), AtomicBool::new(false));
        let failed = || Err(eframe::Error::AppCreation("no driver".into()));
        let ended = first_that_opens(&made, &closed, |draw| {
            made.set(draw == Draw::Gpu);
            failed()
        });
        assert!(matches!(ended, Ended::Crashed(Draw::Gpu, Some(why)) if why.contains("no driver")));

        made.set(false);
        let ended = first_that_opens(&made, &closed, |draw| {
            made.set(draw == Draw::OpenGl);
            if made.get() { Ok(()) } else { failed() }
        });
        assert_eq!(ended, Ended::Closed);

        let ended = first_that_opens(&made, &closed, |_| {
            closed.store(true, Ordering::Relaxed);
            failed()
        });
        assert_eq!(ended, Ended::Closed, "it failed on the way out");
    }

    #[test]
    fn the_nearest_install_is_the_root() {
        let above = std::env::temp_dir().join(format!("overseer-root-{}", std::process::id()));
        let release = above.join("Valorant-Overseer");
        std::fs::create_dir_all(above.join(".overseer")).expect("a test folder");
        std::fs::create_dir_all(release.join("backend")).expect("a test folder");
        std::fs::write(release.join("backend").join("run.py"), "").expect("a test file");
        assert_eq!(root_of(&release.join("overseer.exe")), Some(&*release));
        assert_eq!(root_of(&above.join("overseer.exe")), Some(&*above));

        write_down(&release, "it crashed");
        let log = release.join(".overseer").join("window-crash.log");
        assert!(std::fs::read_to_string(log).is_ok_and(|text| text.contains("it crashed")));
        drop(std::fs::remove_dir_all(&above));
    }

    #[test]
    fn a_folder_with_a_comma_is_one_argument() {
        let command = folder_window(std::path::Path::new(r"D:\Games,Tools\Overseer"));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, [r#""D:\Games,Tools\Overseer""#]);
    }

    #[test]
    fn a_release_that_was_only_unzipped_says_so() {
        assert!(serve(std::path::Path::new("")).is_ok_and(|child| child.is_none()));
        let root = std::env::temp_dir().join(format!("overseer-unzipped-{}", std::process::id()));
        std::fs::create_dir_all(root.join("backend")).expect("a test folder");
        assert!(serve(&root).is_err_and(|why| why.contains("Its backend isn't in")));
        std::fs::write(root.join("backend").join("run.py"), "").expect("a test file");
        assert!(serve(&root).is_err_and(|why| why.contains("Run install.bat")));
        drop(std::fs::remove_dir_all(&root));
    }

    /// An environment whose Python is gone is caught before it is started,
    /// and one whose Python is there, or no environment at all, is let be.
    #[test]
    fn a_venv_whose_python_is_gone_is_caught() {
        let root =
            std::env::temp_dir().join(format!("overseer-broken-test-{}", std::process::id()));
        let venv = root.join(".venv");
        let python = root.join("python");
        std::fs::create_dir_all(&venv).expect("a test folder");
        std::fs::create_dir_all(&python).expect("a test folder");
        drop(std::fs::remove_file(venv.join("pyvenv.cfg")));
        assert_eq!(broken(&root), None, "no environment, nothing to say");
        let gone = root.join("Python312");
        let made = |home: &std::path::Path| {
            std::fs::write(
                venv.join("pyvenv.cfg"),
                format!(
                    "home = {}
version = 3.12.10
",
                    home.display()
                ),
            )
            .expect("a test file");
        };
        made(&gone);
        assert!(broken(&root).is_some_and(|why| why.contains("(Python312)")));
        std::fs::write(python.join("python.exe"), b"").expect("a test file");
        made(&python);
        assert_eq!(broken(&root), None);
        drop(std::fs::remove_dir_all(&root));
    }
}
