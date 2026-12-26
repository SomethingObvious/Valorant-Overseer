//! Keys and mouse buttons pressed anywhere, for the overlay's button.
//!
//! This is Windows' raw input, read and never taken, so the game still gets
//! every press, nothing is injected and no other process is touched. A
//! process has one raw input target per kind of device, so this replaces the
//! one winit makes for its device events, which egui doesn't read.

use std::ffi::c_void;
use std::sync::mpsc::{SyncSender, sync_channel};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LWIN,
    VK_MENU, VK_RCONTROL, VK_RMENU, VK_RWIN, VK_SHIFT, VkKeyScanExW,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RAWINPUTHEADER,
    RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
    RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GW_OWNER, GetForegroundWindow, GetMessageW, GetQueueStatus,
    GetSystemMetrics, GetWindow, GetWindowThreadProcessId, MSG, PostThreadMessageW, QS_RAWINPUT,
    SM_SWAPBUTTON, WM_APP, WM_INPUT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_core::{PCWSTR, w};

use crate::window::window;

/// A key or mouse button going down. Holding a key down reports it once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Press {
    /// Its virtual-key code. The mouse buttons have theirs too, from 1 for
    /// the left button to 6 for the second side button.
    pub key: u16,
    /// What was held with it.
    pub held: Held,
    /// Whether a window of this process had the foreground.
    pub ours: bool,
}

/// Ctrl, Alt and Shift, either one of each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    /// Whether Ctrl was held.
    pub ctrl: bool,
    /// Whether Alt was held.
    pub alt: bool,
    /// Whether Shift was held.
    pub shift: bool,
}

/// The thread reading the presses, which runs until the process ends.
#[derive(Debug, Clone, Copy)]
pub struct Buttons {
    thread: u32,
}

impl Buttons {
    /// Starts or stops reading the mouse. Every move of it is a message, up
    /// to 8,000 a second on a gaming mouse, so it is only read while a mouse
    /// button is wanted.
    pub fn mouse(self, on: bool) {
        // SAFETY: a post to a thread whose queue was made before `listen`
        // returned. Nothing is passed with it but a flag.
        let _posted =
            unsafe { PostThreadMessageW(self.thread, WM_APP, WPARAM(usize::from(on)), LPARAM(0)) };
    }
}

/// Starts reading the keyboard on a thread of its own and hands each press
/// to `sink` there.
///
/// # Errors
///
/// Windows' own reason when the window or the registration fails.
pub fn listen(sink: impl Fn(Press) + Send + 'static) -> Result<Buttons, String> {
    let (told, heard) = sync_channel(1);
    let _thread = std::thread::Builder::new()
        .name("buttons".to_owned())
        .spawn(move || run(&told, &sink))
        .map_err(|why| why.to_string())?;
    heard.recv().map_err(|why| why.to_string())?
}

const DESKTOP: u16 = 0x01;
const MOUSE: u16 = 0x02;
const KEYBOARD: u16 = 0x06;

fn run(told: &SyncSender<Result<Buttons, String>>, sink: &impl Fn(Press)) {
    // SAFETY: a hidden window of a system class on this thread, never shown,
    // with no parent, menu or creation data.
    let made = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    };
    let window = match made {
        Ok(window) => window,
        Err(why) => {
            let _told = told.send(Err(why.message()));
            return;
        }
    };
    if let Err(why) = register(KEYBOARD, Some(window)) {
        let _told = told.send(Err(why));
        return;
    }
    // SAFETY: always safe to call.
    let thread = unsafe { GetCurrentThreadId() };
    let _told = told.send(Ok(Buttons { thread }));
    let mut keys = Keys::default();
    let mut message = MSG::default();
    // SAFETY: the documented message loop, on the thread that owns the
    // window. A result of -1 is an error and ends it like 0 does.
    while unsafe { GetMessageW(&raw mut message, None, 0, 0) }.0 > 0 {
        if message.message == WM_APP && message.hwnd.is_invalid() {
            let on = message.wParam.0 != 0;
            let _done = register(MOUSE, on.then_some(window));
            continue;
        }
        if message.message == WM_INPUT
            && let Some(raw) = read(HRAWINPUT(message.lParam.0 as *mut c_void))
        {
            // SAFETY: always safe to call.
            let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
            let down = keys.pressed(&raw, message.time, swapped);
            if !down.is_empty() && !waiting() {
                keys.unstick();
            }
            // With a Windows key it is a shortcut of Windows' own.
            let theirs = keys.is(VK_LWIN) || keys.is(VK_RWIN);
            for key in down.into_iter().filter(|_| !theirs) {
                if let Some(ours) = ours() {
                    let held = keys.held(alt_gr);
                    sink(Press { key, held, ours });
                }
            }
        }
        // SAFETY: a message this loop just took. The default handling of
        // WM_INPUT frees what Windows kept for it.
        let _handled = unsafe { DispatchMessageW(&raw const message) };
    }
}

fn register(usage: u16, window: Option<HWND>) -> Result<(), String> {
    let flags: RAWINPUTDEVICE_FLAGS = if window.is_some() {
        RIDEV_INPUTSINK
    } else {
        RIDEV_REMOVE
    };
    let device = RAWINPUTDEVICE {
        usUsagePage: DESKTOP,
        usUsage: usage,
        dwFlags: flags,
        hwndTarget: window.unwrap_or_default(),
    };
    let size = u32::try_from(size_of::<RAWINPUTDEVICE>()).unwrap_or_default();
    // SAFETY: one device described by a local that outlives the call.
    unsafe { RegisterRawInputDevices(&[device], size) }.map_err(|why| why.message())
}

fn read(handle: HRAWINPUT) -> Option<RAWINPUT> {
    let mut raw = RAWINPUT::default();
    let mut size = u32::try_from(size_of::<RAWINPUT>()).ok()?;
    let header = u32::try_from(size_of::<RAWINPUTHEADER>()).ok()?;
    // SAFETY: the buffer is a whole RAWINPUT, which a mouse or keyboard's
    // input always fits, and `size` says how big it is.
    let got = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            Some((&raw mut raw).cast()),
            &raw mut size,
            header,
        )
    };
    (got != u32::MAX && got > 0).then_some(raw)
}

const MOUSE_DOWN: [(u16, u16); 5] = [(1, 0x01), (2, 0x04), (4, 0x10), (5, 0x40), (6, 0x100)];

/// Longer than any wait Windows has before a held key repeats, in
/// milliseconds.
const REPEATS_WITHIN: u32 = 1500;

/// The keys that are down, each with when its last input came, on Windows'
/// clock.
struct Keys([Option<u32>; 256]);

impl Default for Keys {
    fn default() -> Self {
        Self([None; 256])
    }
}

impl Keys {
    fn is(&self, key: VIRTUAL_KEY) -> bool {
        self.0.get(usize::from(key.0)).is_some_and(Option::is_some)
    }

    /// Notes a key's input, and says whether it was a press. A held key
    /// repeats, so one with no input for longer was let go of where that
    /// isn't heard, like on the Ctrl+Alt+Del screen.
    fn set(&mut self, key: u16, now: bool, at: u32) -> bool {
        let Some(kept) = self.0.get_mut(usize::from(key)) else {
            return false;
        };
        let was = std::mem::replace(kept, now.then_some(at));
        now && was.is_none_or(|last| at.wrapping_sub(last) > REPEATS_WITHIN)
    }

    /// Asks Windows about Ctrl, Alt, Shift, and the Windows keys, whose
    /// release may not have been heard either. Only right with no input
    /// waiting, since Windows is ahead of what was read until then.
    fn unstick(&mut self) {
        for key in [
            VK_LCONTROL,
            VK_RCONTROL,
            VK_LMENU,
            VK_RMENU,
            VK_SHIFT,
            VK_LWIN,
            VK_RWIN,
        ] {
            if let Some(kept) = self.0.get_mut(usize::from(key.0)) {
                *kept = key_held(key.0).then(|| kept.unwrap_or_default());
            }
        }
    }

    /// The right Alt is `AltGr` where the keyboard has one, and Windows puts
    /// the left Ctrl down with it.
    fn held(&self, alt_gr: impl Fn() -> bool) -> Held {
        let left = self.is(VK_LCONTROL) && !(self.is(VK_RMENU) && alt_gr());
        Held {
            ctrl: left || self.is(VK_RCONTROL),
            alt: self.is(VK_LMENU) || self.is(VK_RMENU),
            shift: self.is(VK_SHIFT),
        }
    }

    fn pressed(&mut self, raw: &RAWINPUT, at: u32, swapped: bool) -> Vec<u16> {
        pressed(raw, swapped)
            .into_iter()
            .filter_map(|(key, now)| self.set(key, now, at).then_some(key))
            .collect()
    }
}

/// The keys and buttons an input is about, and whether each went down.
fn pressed(raw: &RAWINPUT, swapped: bool) -> Vec<(u16, bool)> {
    let mut all = Vec::new();
    if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
        // SAFETY: the header says this is the keyboard's half.
        let keyboard = unsafe { raw.data.keyboard };
        // 255 is a key Windows made up to go with another, like the Shift
        // sent around a number pad key.
        if keyboard.VKey != 0xFF {
            let right = keyboard.Flags & 2 != 0;
            let key = match (VIRTUAL_KEY(keyboard.VKey), right) {
                (VK_CONTROL, false) => VK_LCONTROL.0,
                (VK_CONTROL, true) => VK_RCONTROL.0,
                (VK_MENU, false) => VK_LMENU.0,
                (VK_MENU, true) => VK_RMENU.0,
                _ => keyboard.VKey,
            };
            all.push((key, keyboard.Flags & 1 == 0));
        }
    } else if raw.header.dwType == RIM_TYPEMOUSE.0 {
        // SAFETY: the header says this is the mouse's half.
        let flags = unsafe { raw.data.mouse.Anonymous.Anonymous.usButtonFlags };
        // A mouse says which button it is, whatever Windows makes of it. A
        // touchpad's press comes from no device and is swapped by then.
        let swapped = swapped && !raw.header.hDevice.is_invalid();
        for (key, flag) in MOUSE_DOWN {
            let key = if swapped && key < 3 { 3 - key } else { key };
            if flags & flag != 0 {
                all.push((key, true));
            } else if flags & (flag << 1) != 0 {
                all.push((key, false));
            }
        }
    }
    all
}

/// Whether the key with this virtual-key code is down right now, as Windows
/// has it.
fn key_held(key: u16) -> bool {
    // SAFETY: always safe to call.
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

/// Whether there is input that this thread hasn't read.
fn waiting() -> bool {
    // SAFETY: always safe to call. The high half says what is in the queue.
    unsafe { GetQueueStatus(QS_RAWINPUT) >> 16 != 0 }
}

/// Whether the layout being typed with has letters behind Ctrl and Alt
/// together, which is what makes its right Alt an `AltGr`.
fn alt_gr() -> bool {
    // SAFETY: documented calls that only read, given a window and a layout
    // Windows just returned.
    unsafe {
        let typing = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let layout = GetKeyboardLayout(typing);
        (0x21..0x250)
            .chain([0x20AC])
            .any(|letter| VkKeyScanExW(letter, layout) >> 8 == 6)
    }
}

/// The key that types a question mark in the layout being used.
#[must_use]
pub fn question_key() -> u16 {
    // SAFETY: always safe to call.
    let typed = unsafe { VkKeyScanExW(u16::from(b'?'), GetKeyboardLayout(0)) };
    // The high half is what to hold with it.
    let [key, _] = typed.to_le_bytes();
    key.into()
}

/// Whether Overseer is in front. Nothing while a dialog of its window is,
/// which has the keys to itself.
fn ours() -> Option<bool> {
    // SAFETY: documented calls with a local that outlives them.
    unsafe {
        let front = GetForegroundWindow();
        let mut owner = 0;
        let _thread = GetWindowThreadProcessId(front, Some(&raw mut owner));
        let ours = owner == std::process::id();
        let dialog = ours && GetWindow(front, GW_OWNER).is_ok_and(|over| over == window());
        (!dialog).then_some(ours)
    }
}

#[cfg(test)]
mod tests {
    use super::{Held, Keys, RAWINPUT, REPEATS_WITHIN, pressed};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::UI::Input::{RIM_TYPEKEYBOARD, RIM_TYPEMOUSE};

    const O: u16 = 0x4F;

    fn key(key: u16, flags: u16) -> RAWINPUT {
        let mut raw = RAWINPUT::default();
        raw.header.dwType = RIM_TYPEKEYBOARD.0;
        raw.data.keyboard.VKey = key;
        raw.data.keyboard.Flags = flags;
        raw
    }

    #[test]
    fn a_held_key_is_one_press_and_a_lost_release_costs_none() {
        let mut keys = Keys::default();
        let mut down = |at: u32| keys.pressed(&key(O, 0), at, false);
        assert_eq!(down(u32::MAX - 100), [O]);
        assert!(down(400).is_empty(), "a repeat, over the clock's end");
        assert_eq!(down(401 + REPEATS_WITHIN), [O], "let go of unheard");
        assert!(keys.pressed(&key(O, 1), 2000, false).is_empty());
        assert_eq!(keys.pressed(&key(O, 0), 2010, false), [O]);
    }

    #[test]
    fn a_quick_chord_has_its_ctrl_and_alt() {
        let mut keys = Keys::default();
        for raw in [key(0x11, 0), key(0x12, 0), key(O, 0)] {
            keys.pressed(&raw, 1, false);
        }
        let all = Held {
            ctrl: true,
            alt: true,
            shift: false,
        };
        assert_eq!(keys.held(|| true), all);

        let mut typed = Keys::default();
        for raw in [key(0x11, 0), key(0x12, 2), key(O, 0)] {
            typed.pressed(&raw, 1, false);
        }
        assert!(!typed.held(|| true).ctrl, "AltGr typing a letter");
        assert!(typed.held(|| false).ctrl, "a keyboard with no AltGr");
        typed.pressed(&key(0x11, 2), 1, false);
        assert!(typed.held(|| true).ctrl, "the other Ctrl as well");
    }

    #[test]
    fn swapped_buttons_are_the_ones_windows_sees() {
        let mut raw = RAWINPUT::default();
        raw.header.dwType = RIM_TYPEMOUSE.0;
        raw.data.mouse.Anonymous.Anonymous.usButtonFlags = 0x04;
        assert_eq!(pressed(&raw, true), [(2, true)], "a touchpad's");
        raw.header.hDevice = HANDLE(std::ptr::dangling_mut());
        assert_eq!(pressed(&raw, true), [(1, true)]);
        assert_eq!(pressed(&raw, false), [(2, true)]);
    }
}
