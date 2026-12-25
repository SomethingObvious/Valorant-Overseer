//! The overlay's window, kept from taking the focus, and whether the app's
//! own window can be seen at all.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromRect, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    IsZoomed, MB_ICONERROR, MB_TOPMOST, MessageBoxW, SW_RESTORE, SW_SHOWMAXIMIZED,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, ShowWindow, WINDOWPLACEMENT,
    WPF_RESTORETOMAXIMIZED, WS_EX_NOACTIVATE,
};
use windows_core::{PCWSTR, w};

use crate::Area;

static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Tells the crate which window videos play in, by its Win32 handle.
pub fn set_window(hwnd: isize) {
    WINDOW.store(hwnd, Ordering::Relaxed);
}

pub(crate) fn window() -> HWND {
    HWND(WINDOW.load(Ordering::Relaxed) as *mut c_void)
}

/// Stops this process's top-level window titled `title` from taking the focus on a click.
///
/// Otherwise a click makes the overlay the foreground window, which pulls
/// VALORANT out of full screen. Does nothing while there is no such window,
/// and nothing to one that already has the style.
pub fn never_activate(title: &str) {
    let Some(window) = titled(title) else {
        return;
    };
    // SAFETY: a window of this process, found just above.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let wanted = style | isize::try_from(WS_EX_NOACTIVATE.0).unwrap_or_default();
        if style != wanted {
            let _was = SetWindowLongPtrW(window, GWL_EXSTYLE, wanted);
        }
    }
}

/// This process's top-level window titled `title`.
fn titled(title: &str) -> Option<HWND> {
    let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let mut owner = 0;
    // SAFETY: the title is null terminated and outlives the call, and the
    // handle is only asked whose it is.
    unsafe {
        let window = FindWindowW(None, PCWSTR(wide.as_ptr())).ok()?;
        let _thread = GetWindowThreadProcessId(window, Some(&raw mut owner));
        (!window.is_invalid() && owner == std::process::id()).then_some(window)
    }
}

fn move_to(window: HWND, x: i32, y: i32) {
    let only_move = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: a window of this process, moved and nothing else.
    let _moved = unsafe { SetWindowPos(window, None, x, y, 0, 0, only_move) };
}

/// Puts this process's window titled `title` at `x` and `y`, in physical
/// pixels, when it is anywhere else.
///
/// The window toolkit measures a new window's place in the scale of whichever
/// monitor Windows made it on.
pub fn hold_at(title: &str, x: i32, y: i32) {
    let Some(window) = titled(title) else {
        return;
    };
    let mut now = RECT::default();
    // SAFETY: the call fills a local that outlives it.
    let read = unsafe { GetWindowRect(window, &raw mut now) };
    if read.is_ok() && (now.left, now.top) != (x, y) {
        move_to(window, x, y);
    }
}

/// A monitor: its box on the desktop in physical pixels, and how many of
/// them Windows' scaling makes of one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// Where it is among the monitors.
    pub area: Area,
    /// 1 at 100%, 1.5 at 150%.
    pub scale: f32,
}

const fn area(rect: RECT) -> Area {
    [rect.left, rect.top, rect.right, rect.bottom]
}

/// A monitor's box, and the part of it that the taskbar and docked bars
/// leave free.
fn areas(monitor: HMONITOR) -> Option<(Area, Area)> {
    let mut info = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).unwrap_or_default(),
        ..MONITORINFO::default()
    };
    // SAFETY: the call fills a local that outlives it.
    let read = unsafe { GetMonitorInfoW(monitor, &raw mut info) };
    read.as_bool()
        .then(|| (area(info.rcMonitor), area(info.rcWork)))
}

/// `wanted` moved onto `room`, and cut to its size where it is bigger.
fn within([left, top, right, bottom]: Area, room: Area) -> Area {
    let [from, over, to, under] = room;
    let (wide, tall) = (
        (right - left).min(to - from),
        (bottom - top).min(under - over),
    );
    let (x, y) = (
        left.min(to - wide).max(from),
        top.min(under - tall).max(over),
    );
    [x, y, x + wide, y + tall]
}

/// Where a window in `workspace` coordinates is on the screen. Those count
/// from the top left of the free part of its monitor.
const fn on_screen([left, top, right, bottom]: Area, (whole, free): (Area, Area)) -> Area {
    let (x, y) = (free[0] - whole[0], free[1] - whole[1]);
    [left + x, top + y, right + x, bottom + y]
}

fn screen(monitor: HMONITOR) -> Option<Screen> {
    let (whole, _) = areas(monitor)?;
    let (mut across, mut down) = (96, 96);
    // SAFETY: the call fills locals that outlive it.
    let _read =
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut across, &raw mut down) };
    Some(Screen {
        area: whole,
        scale: across as f32 / 96.0,
    })
}

fn ours_on() -> Option<(Area, Area)> {
    // SAFETY: the app's own window.
    areas(unsafe { MonitorFromWindow(window(), MONITOR_DEFAULTTONEAREST) })
}

/// The monitor VALORANT's window is on, or the app's own when the game isn't
/// open.
#[must_use]
pub fn game_screen() -> Option<Screen> {
    // SAFETY: documented calls with a constant class name and handles Windows
    // gave.
    let monitor = unsafe {
        let game = FindWindowW(w!("VALORANTUnrealWindow"), PCWSTR::null())
            .ok()
            .filter(|game| !game.is_invalid())
            .unwrap_or_else(window);
        MonitorFromWindow(game, MONITOR_DEFAULTTONEAREST)
    };
    screen(monitor)
}

/// Where the app's window goes when it is restored, in physical pixels, with
/// its monitor's scale, and whether that is maximized. Nothing when it is
/// neither minimized nor maximized now.
#[must_use]
pub fn normal_place() -> Option<(Area, f32, bool)> {
    let ours = window();
    let mut place = placement();
    // SAFETY: the app's own window, and a local the call fills.
    let (iconic, dpi) = unsafe {
        let iconic = IsIconic(ours).as_bool();
        if !iconic && !IsZoomed(ours).as_bool() {
            return None;
        }
        GetWindowPlacement(ours, &raw mut place).ok()?;
        (iconic, GetDpiForWindow(ours).max(96))
    };
    Some((
        on_screen(area(place.rcNormalPosition), ours_on()?),
        dpi as f32 / 96.0,
        !iconic || place.flags.contains(WPF_RESTORETOMAXIMIZED),
    ))
}

fn placement() -> WINDOWPLACEMENT {
    WINDOWPLACEMENT {
        length: u32::try_from(size_of::<WINDOWPLACEMENT>()).unwrap_or_default(),
        ..WINDOWPLACEMENT::default()
    }
}

/// Moves the app's window back to `left` and `top`, in physical pixels, and
/// gives the place it has there, which is all on the monitor.
///
/// `size` is the window's at a scale of 1. The window toolkit measures the
/// place in the scale of whichever monitor it made the window on. Does
/// nothing once the monitor is gone.
#[must_use]
pub fn put_back([left, top]: [i32; 2], size: [f32; 2]) -> Option<Area> {
    let place = |scale: f32| {
        let [wide, tall] = size.map(|side| (side * scale) as i32);
        [left, top, left + wide, top + tall]
    };
    let monitor = |[left, top, right, bottom]: Area| {
        let wanted = RECT {
            left,
            top,
            right,
            bottom,
        };
        // SAFETY: a local that outlives the call.
        screen(unsafe { MonitorFromRect(&raw const wanted, MONITOR_DEFAULTTONULL) })
    };
    // How big it was depends on the monitor, so the first answer gives the
    // scale to ask again with.
    let there = monitor(place(monitor(place(1.0))?.scale))?;
    let back = within(place(there.scale), there.area);
    move_to(window(), back[0], back[1]);
    Some(back)
}

/// The room beside the taskbar on the monitor the app's window is on.
#[must_use]
pub fn room() -> Option<[f32; 2]> {
    let (_, [left, top, right, bottom]) = ours_on()?;
    Some([(right - left) as f32, (bottom - top) as f32])
}

/// Brings this process's window titled `title` back when it is minimized,
/// without taking the focus.
pub fn unminimize(title: &str) {
    if let Some(window) = titled(title) {
        // SAFETY: a window of this process.
        unsafe {
            if IsIconic(window).as_bool() {
                let _was = ShowWindow(window, SW_SHOWNOACTIVATE);
            }
        }
    }
}

/// Moves the app's window clear of the taskbar and onto its monitor, and cuts
/// it to the room there. Says whether it had to be cut.
#[must_use]
pub fn fit() -> bool {
    let mut now = RECT::default();
    // SAFETY: the app's own window, and a local the call fills.
    let read = unsafe { GetWindowRect(window(), &raw mut now) };
    let Some((_, free)) = ours_on().filter(|_| read.is_ok()) else {
        return false;
    };
    let now = area(now);
    let [left, top, right, bottom] = within(now, free);
    let (wide, tall) = (right - left, bottom - top);
    if [left, top, right, bottom] != now {
        let only_place = SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: as above.
        let _placed = unsafe { SetWindowPos(window(), None, left, top, wide, tall, only_place) };
    }
    (wide, tall) != (now[2] - now[0], now[3] - now[1])
}

/// Restores the app's window if it is minimized and puts it in front.
///
/// Windows allows that after a click in the app, or when a program that was
/// just started lets it. Otherwise the taskbar button flashes.
pub fn come_forward() {
    if window().is_invalid() {
        return;
    }
    // SAFETY: the app's own window.
    unsafe {
        if IsIconic(window()).as_bool() {
            let _was = ShowWindow(window(), SW_RESTORE);
        }
        let _front = SetForegroundWindow(window());
    }
}

/// Gives the app's window, before it first shows, the size it has once it is
/// maximized. Returns where it goes when it is restored, for [`maximize`],
/// which is `normal` or else where it was.
#[must_use]
pub fn fill(normal: Option<Area>) -> Option<Area> {
    let (_, free) = ours_on()?;
    let mut now = RECT::default();
    let [left, top, right, bottom] = free;
    // SAFETY: the app's own window, and a local the first call fills.
    unsafe {
        GetWindowRect(window(), &raw mut now).ok()?;
        let only_place = SWP_NOZORDER | SWP_NOACTIVATE;
        let (wide, tall) = (right - left, bottom - top);
        SetWindowPos(window(), None, left, top, wide, tall, only_place).ok()?;
    }
    Some(normal.unwrap_or_else(|| within(area(now), free)))
}

/// Maximizes the app's window, with `normal` as the place it is restored to.
pub fn maximize(normal: Area) {
    let mut place = placement();
    let Some((whole, free)) = ours_on() else {
        return;
    };
    let [left, top, right, bottom] = on_screen(normal, (free, whole));
    // SAFETY: the app's own window, and a local that outlives both calls.
    unsafe {
        if GetWindowPlacement(window(), &raw mut place).is_ok() {
            place.showCmd = SW_SHOWMAXIMIZED.0.unsigned_abs();
            place.rcNormalPosition = RECT {
                left,
                top,
                right,
                bottom,
            };
            let _set = SetWindowPlacement(window(), &raw const place);
        }
    }
}

/// Whether a window titled `title` that this toolkit made is on screen or
/// minimized, in any process.
#[must_use]
pub fn is_open(title: &str) -> bool {
    let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    // SAFETY: both names are null terminated and outlive the call, and the
    // handle is only asked whether it shows.
    unsafe {
        FindWindowW(w!("Window Class"), PCWSTR(wide.as_ptr()))
            .is_ok_and(|window| IsWindowVisible(window).as_bool())
    }
}

/// Shows `words` in a box of Windows' own and waits for it to be closed, for
/// when there is no window to say them in.
pub fn alert(words: &str) {
    let wide: Vec<u16> = words.encode_utf16().chain(Some(0)).collect();
    // SAFETY: both texts are null terminated and outlive the call.
    let _pressed = unsafe {
        MessageBoxW(
            None,
            PCWSTR(wide.as_ptr()),
            w!("Valorant Overseer"),
            MB_ICONERROR | MB_TOPMOST,
        )
    };
}

/// Whether nobody can see the app's window.
///
/// That is when it is minimized, or when a window of another program covers
/// its whole monitor, the way VALORANT does when it is played full screen.
/// The desktop doesn't count, though it covers the monitor too.
#[must_use]
pub fn hidden() -> bool {
    let ours = window();
    if ours.is_invalid() {
        return false;
    }
    // SAFETY: documented calls given handles Windows just returned, checked
    // before use, and locals that outlive each call.
    unsafe {
        if IsIconic(ours).as_bool() {
            return true;
        }
        let front = GetForegroundWindow();
        let mut owner = 0;
        let _thread = GetWindowThreadProcessId(front, Some(&raw mut owner));
        if front.is_invalid() || owner == std::process::id() {
            return false;
        }
        let mut class = [0_u16; 16];
        let length = usize::try_from(GetClassNameW(front, &mut class)).unwrap_or_default();
        let name = String::from_utf16_lossy(class.get(..length).unwrap_or_default());
        if name == "Progman" || name == "WorkerW" {
            return false;
        }
        let monitor = MonitorFromWindow(ours, MONITOR_DEFAULTTONULL);
        if monitor.is_invalid() || MonitorFromWindow(front, MONITOR_DEFAULTTONULL) != monitor {
            return false;
        }
        let mut covers = RECT::default();
        if GetWindowRect(front, &raw mut covers).is_err() {
            return false;
        }
        areas(monitor).is_some_and(|([left, top, right, bottom], _)| {
            covers.left <= left
                && covers.top <= top
                && covers.right >= right
                && covers.bottom >= bottom
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{on_screen, within};

    #[test]
    fn a_restored_place_counts_from_the_free_part_of_the_monitor() {
        let taskbar_on_top = ([0, 0, 1920, 1080], [0, 48, 1920, 1080]);
        let saved = on_screen([100, 52, 1380, 852], taskbar_on_top);
        assert_eq!(saved, [100, 100, 1380, 900]);
        let (whole, free) = taskbar_on_top;
        assert_eq!(on_screen(saved, (free, whole)), [100, 52, 1380, 852]);
    }

    #[test]
    fn a_place_mostly_off_the_monitor_is_moved_onto_it() {
        let second = [2560, 0, 4480, 1080];
        assert_eq!(
            within([4050, 100, 5330, 900], second),
            [3200, 100, 4480, 900]
        );
        assert_eq!(
            within([2700, 100, 3980, 900], second),
            [2700, 100, 3980, 900]
        );
        assert_eq!(within([2700, -50, 6000, 2000], second), second);
    }
}
