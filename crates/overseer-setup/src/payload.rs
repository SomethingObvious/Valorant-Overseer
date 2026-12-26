//! The app carried inside the setup exe. A release build appends the release
//! zip to `overseer-setup.exe`, then the zip's length and [`MAGIC`], so one
//! file is the whole download. Windows' own tar unpacks it, which keeps a zip
//! reader out of this crate.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The last eight bytes of a setup that carries the app. `build-release.ps1`
/// writes the same eight.
const MAGIC: &[u8; 8] = b"OVSETUP1";

const TAIL: u64 = 16;

/// Windows' `CREATE_NO_WINDOW`.
pub(crate) const NO_WINDOW: u32 = 0x0800_0000;

pub(crate) const POWERSHELL: &str = r"WindowsPowerShell\v1.0\powershell.exe";

/// A program that ships with Windows, by its full path under System32. Asked
/// for by name alone, a file of that name beside setup is started in its
/// place, and setup runs from wherever it was downloaded to.
pub(crate) fn shipped(tool: &str) -> PathBuf {
    let tool = Path::new(tool);
    std::env::var_os("SystemRoot").map_or_else(
        || {
            tool.file_name()
                .map_or_else(|| tool.to_path_buf(), PathBuf::from)
        },
        |windows| PathBuf::from(windows).join("System32").join(tool),
    )
}

pub(crate) fn carried(exe: &Path) -> Option<(u64, u64)> {
    let mut file = File::open(exe).ok()?;
    let at = file.metadata().ok()?.len().checked_sub(TAIL)?;
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut tail = [0_u8; 16];
    file.read_exact(&mut tail).ok()?;
    let (len, magic) = tail.split_first_chunk::<8>()?;
    if magic != MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(*len);
    Some((at.checked_sub(len)?, len))
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("OVERSEER_ROOT")
        .map(PathBuf::from)
        .or_else(own_folder)
}

/// Where setup puts the app unless `OVERSEER_ROOT` names another folder.
fn own_folder() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("Programs")
            .join("Valorant Overseer"),
    )
}

/// Why the app can't go into `root`, whose files of the same names it replaces.
pub(crate) fn taken(root: &Path) -> Option<&'static str> {
    if root.join(".git").exists() {
        return Some(
            "It's a copy of the source, and this setup would overwrite it. Set OVERSEER_ROOT to install somewhere else.",
        );
    }
    let empty = std::fs::read_dir(root).map_or(true, |mut files| files.next().is_none());
    if empty || root.join(".overseer").is_dir() || own_folder().is_some_and(|own| own == root) {
        return None;
    }
    Some(
        "It has files in it that aren't Overseer's, and this setup could overwrite them. Set OVERSEER_ROOT to an empty or a new folder.",
    )
}

pub(crate) fn unpack(exe: &Path, root: &Path) -> Result<(), String> {
    let (at, len) = carried(exe).ok_or("This setup doesn't have the app inside it.")?;
    if let Some(why) = taken(root) {
        return Err(format!("Can't install into {}. {why}", root.display()));
    }
    let _held = hold(root)?;
    // A new backend doesn't speak to an older one's helper, so an update under
    // it would leave the player without a match on screen until Riot is closed.
    if let Some(why) = close("Close-OfflineHelper", root).filter(|why| !why.is_empty()) {
        return Err(why);
    }
    roomy(free_space(root), len)?;
    put_in_place(exe, (at, len), root)
}

/// Makes the folder and holds the lock that `install.ps1` takes, so that two
/// setups never unpack over each other. The window looks at it before it starts
/// a stopped backend again. The `.overseer` that it is in tells [`taken`] that
/// a retry is welcome.
fn hold(root: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt as _;
    let data = root.join(".overseer");
    std::fs::create_dir_all(&data).map_err(|e| format!("Couldn't make {}: {e}", data.display()))?;
    let lock = |name: &str| {
        File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(data.join(name))
            .map_err(|e| {
                if e.raw_os_error() == Some(32) {
                    "Another Overseer setup is still running. Wait for it to finish, then try again."
                        .to_owned()
                } else {
                    format!("Couldn't lock {}: {e}", data.display())
                }
            })
    };
    let held = lock("install.lock")?;
    // install.ps1 changes to this one for its last step, which can take minutes.
    drop(lock("clip-tools.lock")?);
    Ok(held)
}

fn put_in_place(exe: &Path, (at, len): (u64, u64), root: &Path) -> Result<(), String> {
    // The zip goes into the folder itself and tar starts there, so tar is
    // given no path. It can't open one with a letter outside this PC's code
    // page, and a user name in another script puts one in every path here.
    let zip = root.join(ZIP);
    let done = copy_out(exe, at, len, &zip).and_then(|()| {
        close_apps(root)?;
        replaceable(root)?;
        extract(ZIP, root)
    });
    drop(std::fs::remove_file(&zip));
    done
}

/// The zip's name while it unpacks. It is the same every time, so that the next
/// setup writes over one left behind and the uninstaller knows it.
const ZIP: &str = "overseer-setup-unpacking.zip";

/// What `install.ps1` wants free, in bytes. It checks once the old version has
/// been replaced already, which is too late to stop at.
const FREE: u64 = 2 << 30;

/// Stops when unpacking a zip of `len` bytes could leave less than [`FREE`]. A
/// drive that won't say how much it has free is let through.
fn roomy(free: Option<u64>, len: u64) -> Result<(), String> {
    // The zip itself and the files in it, which take under three times its size.
    let needed = FREE.saturating_add(len.saturating_mul(4));
    if free.is_none_or(|free| free >= needed) {
        return Ok(());
    }
    Err(format!(
        "The drive needs {} MB free to install Overseer. Free up some space and try again.",
        needed.div_ceil(1 << 20)
    ))
}

fn free_space(root: &Path) -> Option<u64> {
    // By the folder and not by its drive letter, since a link can lead to another drive.
    let script = "Add-Type -Namespace Overseer -Name Disk -MemberDefinition '[DllImport(\"kernel32.dll\", CharSet = CharSet.Unicode)] public static extern bool GetDiskFreeSpaceExW(string folder, out ulong free, IntPtr total, IntPtr all);'; \
        $free = [uint64]0; \
        if ([Overseer.Disk]::GetDiskFreeSpaceExW($env:OVERSEER_AT, [ref]$free, [IntPtr]::Zero, [IntPtr]::Zero)) { $free }";
    ask(script, root)?.parse().ok()
}

/// What a script says about `root`, which it has as `OVERSEER_AT`.
fn ask(script: &str, root: &Path) -> Option<String> {
    // Without the backslash that OVERSEER_ROOT can end in.
    let at: PathBuf = root.components().collect();
    let out = Command::new(shipped(POWERSHELL))
        .args(["-NoProfile", "-Command", script])
        .env("OVERSEER_AT", at)
        .env("OVERSEER_SELF", std::process::id().to_string())
        // PowerShell 7's, which Windows PowerShell can't load the modules in.
        .env_remove("PSModulePath")
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn copy_out(exe: &Path, at: u64, len: u64, zip: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| {
        let folder = zip.parent().unwrap_or(zip).display();
        format!("Couldn't copy the app into {folder}: {e}")
    };
    let mut file = File::open(exe).map_err(failed)?;
    file.seek(SeekFrom::Start(at)).map_err(failed)?;
    let mut out = File::create(zip).map_err(failed)?;
    let copied = std::io::copy(&mut file.take(len), &mut out).map_err(failed)?;
    if copied == len {
        Ok(())
    } else {
        Err("This setup is cut short. Download it again.".to_owned())
    }
}

/// The programs a release puts in `root`.
const EXES: [&str; 2] = ["overseer.exe", "overseer-setup.exe"];

/// How long an antivirus scan of an exe that has just closed may hold it.
const SCAN: std::time::Duration = std::time::Duration::from_secs(2);

/// Stops before tar does when Windows won't let one of the [`EXES`] be
/// replaced. tar carries on past a locked file, which leaves an old window
/// beside a new backend, and the two don't connect.
fn replaceable(root: &Path) -> Result<(), String> {
    let started = std::time::Instant::now();
    for name in EXES {
        let refused = loop {
            match File::options().write(true).open(root.join(name)) {
                // Another program has it open.
                Err(e) if e.raw_os_error() == Some(32) && started.elapsed() < SCAN => {
                    std::thread::park_timeout(std::time::Duration::from_millis(100));
                }
                tried => break tried.err(),
            }
        };
        let Some(e) = refused.filter(|e| e.kind() != std::io::ErrorKind::NotFound) else {
            continue;
        };
        let at = root.display();
        return Err(if e.raw_os_error() == Some(5) {
            format!(
                "Windows won't let setup replace {name} in {at}. Check that the file isn't read-only and that your antivirus isn't blocking it, then try again. ({e})"
            )
        } else {
            format!(
                "{name} in {at} is still open, so it can't be replaced. Close it, in Task Manager if it runs as administrator, then try again. ({e})"
            )
        });
    }
    Ok(())
}

/// The part of the scripts that closes what an update can't run beside.
const CLOSE: &str = include_str!("../../../scripts/close.ps1");

/// What a function in [`CLOSE`] says about `root`.
fn close(call: &str, root: &Path) -> Option<String> {
    // From its first word, as the file starts with a byte order mark.
    let script = CLOSE.trim_start_matches(|c: char| !c.is_ascii());
    ask(&format!("{script}\n{call}"), root)
}

/// Closes a window or a setup running from `root`, since Windows won't
/// replace an exe that is running. The installer closes the backend itself
/// later on. Windows hides the path of a program run as administrator, so one
/// of those stays open and [`replaceable`] names it.
fn close_apps(root: &Path) -> Result<(), String> {
    if !EXES.iter().any(|name| root.join(name).is_file()) {
        return Ok(());
    }
    // The folder can be a link, and a window opened from the real one has that in its path.
    let call = "$folders = @($env:OVERSEER_AT) + @((Get-Item -LiteralPath $env:OVERSEER_AT -Force).Target | Where-Object { $_ }); \
        Close-OverseerApp $folders 'overseer', 'overseer-setup' $env:OVERSEER_SELF";
    match close(call, root).as_deref() {
        Some("overseer") => Err("Overseer is still open. Save or close what you're working on, close Overseer, then try again.".to_owned()),
        Some("overseer-setup") => Err("Another Overseer setup is still open. Close it once it's done, then try again.".to_owned()),
        _ => Ok(()),
    }
}

/// Unpacks the zip named `zip` in `root` into `root`, with the tar that ships
/// with Windows 10 and 11.
fn extract(zip: &str, root: &Path) -> Result<(), String> {
    let tar = shipped("tar.exe");
    let out = Command::new(&tar)
        .arg("-xf")
        .arg(zip)
        .current_dir(root)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("Couldn't start {}: {e}", tar.display()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Couldn't unpack the app into {}: {}",
            root.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::process::CommandExt as _;

    use super::{
        FREE, MAGIC, NO_WINDOW, POWERSHELL, ask, carried, close, close_apps, free_space, hold,
        put_in_place, replaceable, roomy, shipped, taken, unpack,
    };

    fn made_up(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("overseer-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_offline_helper_stops_setup_only_while_riot_could_use_it() {
        // Each is what runs at the first look and at the second.
        let pretend = |first: &str, second: &str| {
            let call = format!(
                "$looks = @('{first}', '{second}'); $script:look = 0; \
                function Start-Sleep {{ }}; function Stop-Process($Id) {{ \"ended $Id\" }}; \
                function Get-CimInstance {{ \
                    foreach ($name in $looks[$script:look++] -split ',') {{ \
                        $id = if ($name -eq 'pythonw.exe') {{ 7 }} else {{ 8 }}; \
                        [pscustomobject]@{{ Name = $name; ProcessId = $id; CommandLine = 'offline_launch.py --helper' }} \
                    }} \
                }}; Close-OfflineHelper"
            );
            close(&call, &std::env::temp_dir()).unwrap()
        };
        let busy = "Appear Offline is still running";
        assert_eq!(pretend("explorer.exe", ""), "");
        assert!(pretend("pythonw.exe,RiotClientServices.exe", "").starts_with(busy));
        assert!(pretend("pythonw.exe", "pythonw.exe,VALORANT.exe").starts_with(busy));
        assert!(pretend("pythonw.exe,VALORANT-Win64-Shipping.exe", "").starts_with(busy));
        assert_eq!(pretend("pythonw.exe", "pythonw.exe"), "ended 7");
        for setup in [
            "Valorant-Overseer-Setup.exe",
            "Valorant-Overseer-Setup (1).exe",
        ] {
            let beside = format!("pythonw.exe,{setup}");
            assert_eq!(pretend(&beside, &beside), "ended 7", "{setup}");
        }
    }

    #[test]
    fn a_folder_of_somebody_elses_files_is_refused() {
        let root = made_up("taken");
        assert_eq!(taken(&root), None, "an empty one is fine");
        std::fs::write(root.join("README.md"), "mine").unwrap();
        let refused = taken(&root).is_some();
        let held = hold(&root);
        let again = hold(&root);
        let retried = taken(&root);
        drop(held.unwrap());
        drop(std::fs::remove_dir_all(&root));
        assert!(refused);
        assert!(again.is_err_and(|why| why.contains("still running")));
        assert_eq!(retried, None, "a retry after a failed unpack");
    }

    #[test]
    fn a_setup_that_is_on_its_last_step_is_waited_for() {
        let installer = include_str!("../../../scripts/install.ps1");
        assert!(installer.contains("New-OverseerLock \"clip-tools\""));
        let root = made_up("last-step");
        drop(hold(&root).unwrap());
        let tools = std::fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(root.join(".overseer").join("clip-tools.lock"))
            .unwrap();
        let refused = hold(&root);
        drop(tools);
        let after = hold(&root).is_ok();
        drop(std::fs::remove_dir_all(&root));
        assert!(refused.is_err_and(|why| why.contains("still running")));
        assert!(after);
    }

    /// A window that is never shown, with the title and class of Overseer's.
    /// It notes a close and, when told to stay, refuses it.
    #[test]
    fn a_window_that_is_not_the_first_is_asked_and_never_forced() {
        let root = made_up("window");
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("window.cs");
        let build = format!(
            "Add-Type -Path '{}' -OutputAssembly (Join-Path $env:OVERSEER_AT 'overseer.exe') -OutputType WindowsApplication",
            source.display()
        );
        ask(&build, &root).unwrap();
        let run = |stay: &str| {
            let mut child = Command::new(root.join("overseer.exe"))
                .arg(stay)
                .spawn()
                .unwrap();
            let started = std::time::Instant::now();
            while !root.join("ready").exists() {
                let ended = child.try_wait().unwrap().is_some();
                if ended || started.elapsed() > std::time::Duration::from_secs(30) {
                    drop(child.kill());
                    panic!("the made-up window never got ready");
                }
                std::thread::park_timeout(std::time::Duration::from_millis(50));
            }
            std::fs::remove_file(root.join("ready")).unwrap();
            child
        };
        let mut leaves = run("leave");
        let closed = close_apps(&root);
        let left = leaves.try_wait().unwrap().is_some();
        drop(leaves.kill());
        drop(leaves.wait());
        let asked = root.join("asked").exists();

        let mut stays = run("stay");
        let refused = close_apps(&root);
        let stayed = stays.try_wait().unwrap().is_none();
        drop(stays.kill());
        drop(stays.wait());
        drop(std::fs::remove_dir_all(&root));
        assert_eq!(closed, Ok(()));
        assert!(left && asked, "left {left}, asked {asked}");
        assert!(refused.is_err_and(|why| why.contains("Save or close")));
        assert!(stayed, "it was ended by force");
    }

    #[test]
    fn an_update_needs_room_before_it_touches_anything() {
        assert!(roomy(Some(FREE + 400), 100).is_ok());
        assert!(roomy(Some(FREE + 399), 100).is_err());
        assert!(roomy(None, 100).is_ok(), "a drive that won't say");
        assert!(free_space(&std::env::temp_dir()).is_some());
    }

    #[test]
    fn a_running_copy_is_closed_through_a_link_that_ends_in_a_backslash() {
        let root =
            std::env::temp_dir().join(format!("overseer-setup-running-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&root).unwrap();
        let exe = root.join("overseer.exe");
        std::fs::copy(shipped("ping.exe"), &exe).unwrap();
        let mut running = Command::new(&exe)
            .args(["-n", "60", "127.0.0.1"])
            .creation_flags(NO_WINDOW)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let link = root.with_extension("link");
        drop(std::fs::remove_dir(&link));
        let script = format!(
            "New-Item -ItemType Junction -Path '{}' -Target $env:OVERSEER_AT",
            link.display()
        );
        ask(&script, &root).unwrap();
        let slashed = std::path::PathBuf::from(format!("{}\\", link.display()));
        let asked = close_apps(&slashed);
        let ended = running.try_wait().unwrap().is_some();
        drop(running.kill());
        drop(running.wait());
        drop(std::fs::remove_dir_all(&root));
        drop(std::fs::remove_dir(&link));
        assert_eq!(asked, Ok(()));
        assert!(ended, "it was still running");
    }

    #[test]
    fn a_scan_is_waited_out_and_a_read_only_exe_has_its_own_message() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let root = std::env::temp_dir().join(format!("overseer-setup-scan-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&root).unwrap();
        let exe = root.join("overseer.exe");
        std::fs::write(&exe, "MZ").unwrap();
        let held = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(&exe)
            .unwrap();
        let scan = std::thread::spawn(move || {
            std::thread::park_timeout(std::time::Duration::from_millis(400));
            drop(held);
        });
        let waited = replaceable(&root);
        scan.join().unwrap();

        let before = std::fs::metadata(&exe).unwrap().permissions();
        let mut locked = before.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&exe, locked).unwrap();
        let refused = replaceable(&root);
        std::fs::set_permissions(&exe, before).unwrap();
        drop(std::fs::remove_dir_all(&root));
        assert_eq!(waited, Ok(()));
        assert!(refused.is_err_and(|why| why.contains("read-only")));
    }

    /// Windows' own programs are started by full path, so a file of the same
    /// name beside setup never stands in for one.
    #[test]
    fn windows_programs_come_from_system32() {
        for tool in [POWERSHELL, "tar.exe"] {
            let path = shipped(tool);
            assert!(path.is_absolute() && path.is_file(), "{}", path.display());
        }
    }

    fn setup_with(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("backend")).unwrap();
        std::fs::write(src.join("backend").join(name), text).unwrap();
        let zip = dir.join("app.zip");
        let made = Command::new("tar.exe")
            .arg("-a")
            .arg("-cf")
            .arg(&zip)
            .arg("-C")
            .arg(&src)
            .arg("backend")
            .status()
            .unwrap();
        assert!(made.success(), "tar couldn't make the test zip");
        let zip = std::fs::read(&zip).unwrap();
        let mut exe = b"MZ not really an exe".to_vec();
        exe.extend_from_slice(&zip);
        exe.extend_from_slice(&(zip.len() as u64).to_le_bytes());
        exe.extend_from_slice(MAGIC);
        let path = dir.join("setup.exe");
        std::fs::write(&path, exe).unwrap();
        path
    }

    #[test]
    fn a_carried_app_unpacks_into_its_folder() {
        let dir =
            std::env::temp_dir().join(format!("overseer-setup-payload-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        let exe = setup_with(&dir, "run.py", "print('hi')\n");
        let root = dir
            .join("\u{416}\u{4e2d}\u{d55c}")
            .join("Valorant Overseer");
        std::fs::create_dir_all(root.join("backend")).unwrap();
        std::fs::write(root.join("backend").join(".env"), "RIOT_REGION=eu\n").unwrap();

        assert_eq!(carried(&exe).map(|(at, _)| at), Some(20));
        put_in_place(&exe, carried(&exe).unwrap(), &root).unwrap();
        let unpacked = std::fs::read_to_string(root.join("backend").join("run.py")).unwrap();
        let kept = std::fs::read_to_string(root.join("backend").join(".env")).unwrap();
        drop(std::fs::remove_dir_all(&dir));
        assert_eq!(unpacked, "print('hi')\n");
        assert_eq!(kept, "RIOT_REGION=eu\n", "an upgrade kept the settings");
    }

    #[test]
    fn an_open_exe_stops_the_update_before_anything_is_replaced() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = std::env::temp_dir().join(format!("overseer-setup-open-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        let exe = setup_with(&dir, "run.py", "new\n");
        let root = dir.join("install");
        std::fs::create_dir_all(root.join("backend")).unwrap();
        std::fs::write(root.join("backend").join("run.py"), "old\n").unwrap();
        std::fs::write(root.join("overseer.exe"), "MZ").unwrap();

        // Shared for reading alone, as Windows holds a running exe.
        let held = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(root.join("overseer.exe"))
            .unwrap();
        let refused = put_in_place(&exe, carried(&exe).unwrap(), &root);
        drop(held);
        let backend = std::fs::read_to_string(root.join("backend").join("run.py")).unwrap();
        drop(std::fs::remove_dir_all(&dir));
        assert!(refused.is_err_and(|why| why.starts_with("overseer.exe in ")));
        assert_eq!(backend, "old\n");
    }

    #[test]
    fn a_checkout_is_never_unpacked_over() {
        let dir =
            std::env::temp_dir().join(format!("overseer-setup-checkout-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        let exe = setup_with(&dir, "run.py", "stripped\n");
        let root = dir.join("checkout");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("backend")).unwrap();
        std::fs::write(root.join("backend").join("run.py"), "# the source\n").unwrap();

        let refused = unpack(&exe, &root);
        let source = std::fs::read_to_string(root.join("backend").join("run.py")).unwrap();
        drop(std::fs::remove_dir_all(&dir));
        assert!(refused.is_err());
        assert_eq!(source, "# the source\n");
    }

    #[test]
    fn a_plain_exe_carries_nothing() {
        let dir = std::env::temp_dir().join(format!("overseer-setup-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("plain.exe");
        std::fs::write(&plain, b"MZ and then just code, nothing appended").unwrap();
        let short = dir.join("short.exe");
        std::fs::write(&short, b"MZ").unwrap();
        let lying = dir.join("lying.exe");
        let mut bytes = b"MZ".to_vec();
        bytes.extend_from_slice(&u64::MAX.to_le_bytes());
        bytes.extend_from_slice(MAGIC);
        std::fs::write(&lying, bytes).unwrap();

        let found = [carried(&plain), carried(&short), carried(&lying)];
        drop(std::fs::remove_dir_all(&dir));
        assert_eq!(found, [None, None, None]);
    }
}
