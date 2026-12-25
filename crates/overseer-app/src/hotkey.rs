//! The overlay's button, Ctrl+Alt+O unless another is chosen. Any key or
//! mouse button but the left one can be, with Ctrl, Alt or Shift or without.
//!
//! This is how the overlay goes on and off while VALORANT has the
//! foreground. The presses come from Windows' raw input, which reads them
//! without taking them, so a key chosen here still does what it does in the
//! game. Nothing is injected, no input is sent, and no other process is read.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};

use overseer_native::{Buttons, Held, Press};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Saved")]
pub(crate) struct Binding {
    pub(crate) key: u16,
    pub(crate) ctrl: bool,
    pub(crate) alt: bool,
    pub(crate) shift: bool,
}

impl Binding {
    pub(crate) const DEFAULT: Self = Self {
        key: 0x4F,
        ctrl: true,
        alt: true,
        shift: false,
    };

    const fn mouse(self) -> bool {
        matches!(self.key, 1 | 2 | 4 | 5 | 6)
    }

    /// Whether `press` is this one, with at least its Ctrl, Alt and Shift
    /// held. More is fine, since Shift walks and Ctrl crouches in VALORANT,
    /// except that Alt+Tab leaves it.
    const fn matches(self, press: Press) -> bool {
        press.key == self.key
            && (press.key != 0x09 || press.held.alt == self.alt)
            && (press.held.ctrl || !self.ctrl)
            && (press.held.alt || !self.alt)
            && (press.held.shift || !self.shift)
    }

    /// Whether this is O without Ctrl or Alt, which is the window's own
    /// shortcut for the overlay.
    const fn windows_own(self) -> bool {
        self.key == Self::DEFAULT.key && !self.ctrl && !self.alt
    }

    /// Whether `press` flips the overlay. In front, only the exact keys do,
    /// since Ctrl+Z or a question mark is something else there. The window
    /// acts on its own shortcut itself, a right click has its own use, and
    /// Tab moves the focus.
    fn wanted(self, press: Press) -> bool {
        if !press.ours {
            return self.matches(press);
        }
        let exact = Held {
            ctrl: self.ctrl,
            alt: self.alt,
            shift: self.shift,
        };
        let taken = self.key == 2 || (self.key == 0x09 && !self.ctrl) || self.windows_own();
        press.key == self.key && press.held == exact && !taken
    }

    /// The window's own shortcut on this key, if it could be one. Enter,
    /// Space, Tab, and Backspace press buttons and edit text instead.
    fn shortcut(self) -> Option<egui::Key> {
        match self.key {
            0x08 | 0x09 | 0x0D | 0x20 => None,
            // The number pad's, which zoom the window with Ctrl.
            0x6B => Some(egui::Key::Plus),
            0x6D => Some(egui::Key::Minus),
            0x60..=0x69 => egui::Key::from_name(&(self.key - 0x60).to_string()),
            _ if self.windows_own() => None,
            key => egui::Key::from_name(&key_name(key)),
        }
    }

    fn takes(self, event: &egui::Event, held: egui::Modifiers) -> bool {
        let ours = match event {
            egui::Event::Key {
                key, pressed: true, ..
            } => {
                // This comes as a key of its own, whichever one types it.
                let asks =
                    *key == egui::Key::Questionmark && self.key == overseer_native::question_key();
                asks || self.shortcut() == Some(*key)
            }
            // egui has these in place of C, X, and V with Ctrl, and of Insert
            // and Delete. A paste from a button comes with nothing held.
            egui::Event::Copy => self.ctrl && matches!(self.key, 0x43 | 0x2D),
            egui::Event::Cut => (self.ctrl && self.key == 0x58) || (self.shift && self.key == 0x2E),
            egui::Event::Paste(_) => {
                (self.ctrl && self.key == 0x56) || (self.shift && self.key == 0x2D)
            }
            _ => false,
        };
        ours && (held.ctrl, held.alt, held.shift) == (self.ctrl, self.alt, self.shift)
    }

    pub(crate) fn label(self) -> String {
        let mut out = String::new();
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if held {
                out.push_str(name);
            }
        }
        out + &key_name(self.key)
    }
}

impl Default for Binding {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Saved {
    Bound {
        // All of it or none, as a key without its Ctrl is another key.
        key: u16,
        ctrl: bool,
        alt: bool,
        shift: bool,
    },
    Named(String),
}

impl From<Saved> for Binding {
    fn from(saved: Saved) -> Self {
        match saved {
            Saved::Bound {
                key,
                ctrl,
                alt,
                shift,
            } => Self {
                key,
                ctrl,
                alt,
                shift,
            },
            Saved::Named(name) => match name.as_str() {
                "ctrl-shift-o" => Self {
                    alt: false,
                    shift: true,
                    ..Self::DEFAULT
                },
                "ctrl-alt-v" => Self {
                    key: 0x56,
                    ..Self::DEFAULT
                },
                "ctrl-alt-f8" => Self {
                    key: 0x77,
                    ..Self::DEFAULT
                },
                _ => Self::DEFAULT,
            },
        }
    }
}

fn key_name(key: u16) -> String {
    let named = match key {
        1 => "Left Click",
        2 => "Right Click",
        4 => "Middle Click",
        5 => "Mouse 4",
        6 => "Mouse 5",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2C => "Print Screen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5B | 0x5C => "Windows",
        0x5D => "Menu",
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xAD => "Mute",
        0xAE => "Volume Down",
        0xAF => "Volume Up",
        0xB0 => "Next Track",
        0xB1 => "Previous Track",
        0xB3 => "Play Pause",
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_owned();
    }
    match key {
        0x30..=0x39 | 0x41..=0x5A => {
            u8::try_from(key).map_or_else(|_| String::new(), |k| char::from(k).to_string())
        }
        0x60..=0x69 => format!("Num {}", key - 0x60),
        0x70..=0x87 => format!("F{}", key - 0x6F),
        _ => format!("Key {key}"),
    }
}

/// The binding in use. There is one overlay button a process, so the hints
/// that print it and the thread that listens for it read it from here.
static CHOSEN: Mutex<Binding> = Mutex::new(Binding::DEFAULT);

static CATCHING: AtomicBool = AtomicBool::new(false);

fn chosen() -> Binding {
    *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn label() -> String {
    chosen().label()
}

/// Whether `event` is a press of the overlay's key, which the window would
/// take for a shortcut of its own as well.
pub(crate) fn takes(event: &egui::Event, held: egui::Modifiers) -> bool {
    chosen().takes(event, held)
}

pub(crate) fn catching() -> bool {
    CATCHING.load(Ordering::Relaxed)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Heard {
    pub(crate) presses: usize,
    /// How many of `presses` came while Overseer was in front and are only a
    /// letter in a text box.
    pub(crate) typed: usize,
    pub(crate) caught: Option<Binding>,
    pub(crate) done: bool,
}

pub(crate) struct Listener {
    buttons: Buttons,
    presses: Receiver<Press>,
}

impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listener").field("label", &label()).finish()
    }
}

/// The keys a pick takes no notice of: a left click, Ctrl, Alt and Shift by
/// themselves, and the Windows keys, which leave Overseer.
const fn passed_over(key: u16) -> bool {
    matches!(key, 1 | 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

/// Whether a key does nothing to a text box: F1 to F24 and the mouse's side
/// buttons.
const fn types_nothing(key: u16) -> bool {
    matches!(key, 5 | 6 | 0x70..=0x87)
}

/// What some presses come to with `chosen` as the overlay's key. The first
/// one a pick takes ends it, and any after that in the same frame are left
/// out.
fn hear(presses: impl Iterator<Item = Press>, catching: bool, chosen: Binding) -> Heard {
    let mut heard = Heard::default();
    for press in presses {
        if !catching {
            if chosen.wanted(press) {
                heard.presses += 1;
                heard.typed += usize::from(press.ours && !types_nothing(press.key));
            }
            continue;
        }
        match press.key {
            _ if heard.done => {}
            0x1B => heard.done = true,
            // Alt+Tab leaves the window, and Alt+F4 closes it.
            0x09 | 0x73 if press.held.alt => {}
            key if passed_over(key) => {}
            key => {
                heard.caught = Some(Binding {
                    key,
                    ctrl: press.held.ctrl,
                    alt: press.held.alt,
                    shift: press.held.shift,
                });
                heard.done = true;
            }
        }
    }
    heard
}

impl Listener {
    pub(crate) fn heard(&self) -> Heard {
        let heard = hear(self.presses.try_iter(), catching(), chosen());
        if let Some(caught) = heard.caught {
            self.choose(caught);
        } else if heard.done {
            self.stop();
        }
        heard
    }

    pub(crate) fn catch(&self) {
        CATCHING.store(true, Ordering::Relaxed);
        self.buttons.mouse(true);
    }

    pub(crate) fn stop(&self) {
        CATCHING.store(false, Ordering::Relaxed);
        self.buttons.mouse(chosen().mouse());
    }

    pub(crate) fn choose(&self, binding: Binding) {
        *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner) = binding;
        self.stop();
    }
}

pub(crate) fn start(
    binding: Binding,
    wake: impl Fn() + Send + Sync + 'static,
) -> Result<Listener, String> {
    *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner) = binding;
    let (tx, presses) = channel();
    // Filtered on that thread, so a round of typing and walking doesn't
    // draw a frame a key.
    let buttons = overseer_native::listen(move |press| {
        let wanted = if catching() {
            press.ours
        } else {
            chosen().wanted(press)
        };
        if wanted && tx.send(press).is_ok() {
            wake();
        }
    })?;
    buttons.mouse(binding.mouse());
    Ok(Listener { buttons, presses })
}

#[cfg(test)]
mod tests {
    use overseer_native::Held;

    use super::{Binding, Heard, Press, hear};

    fn press(key: u16, alt: bool, ours: bool) -> Press {
        Press {
            key,
            held: Held {
                alt,
                ..Held::default()
            },
            ours,
        }
    }

    const fn plain(key: u16) -> Binding {
        Binding {
            key,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }

    #[test]
    fn a_pick_leaves_alt_f4_and_whatever_follows_it_alone() {
        let picked = |presses: &[Press]| hear(presses.iter().copied(), true, Binding::DEFAULT);
        for leaving in [0x09, 0x73] {
            assert_eq!(picked(&[press(leaving, true, true)]), Heard::default());
        }
        let tab = picked(&[press(0x09, false, true)]);
        assert_eq!(tab.caught, Some(plain(0x09)), "VALORANT's scoreboard");
        let esc = press(0x1B, false, true);
        let given_up = picked(&[esc, esc, press(0x48, false, true)]);
        assert!(given_up.done && given_up.caught.is_none() && given_up.presses == 0);
        let f4 = picked(&[press(0x73, false, true), press(0x74, false, true)]);
        assert_eq!(f4.caught, Some(plain(0x73)));

        // The rest of a pick can be read once it is over.
        let after = hear([esc].into_iter(), false, Binding::DEFAULT);
        assert_eq!(after, Heard::default());
    }

    #[test]
    fn a_function_key_works_in_a_text_box() {
        let typed = |key| hear([press(key, false, true)].into_iter(), false, plain(key)).typed;
        assert_eq!((typed(0x48), typed(0x77), typed(5)), (1, 0, 0));
    }

    #[test]
    fn the_overlay_key_is_not_a_shortcut_as_well() {
        let event = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (none, ctrl) = (egui::Modifiers::NONE, egui::Modifiers::CTRL);
        for (code, key) in [
            (0x48, egui::Key::H),
            (0x70, egui::Key::F1),
            (0xBC, egui::Key::Comma),
            (0x24, egui::Key::Home),
            (0x26, egui::Key::ArrowUp),
        ] {
            assert!(plain(code).takes(&event(key), none), "{key:?}");
        }
        assert!(!plain(0x48).takes(&event(egui::Key::L), none));
        assert!(!plain(0x4F).takes(&event(egui::Key::O), none));
        assert!(!plain(0x0D).takes(&event(egui::Key::Enter), none));
        let chord = Binding {
            alt: true,
            ..plain(0x48)
        };
        assert!(!chord.takes(&event(egui::Key::H), none));
        assert!(chord.takes(&event(egui::Key::H), egui::Modifiers::ALT));
        assert!(!plain(0x5A).takes(&event(egui::Key::Z), ctrl), "it is Undo");
        let slash = Binding {
            shift: true,
            ..plain(overseer_native::question_key())
        };
        assert!(slash.takes(&event(egui::Key::Questionmark), egui::Modifiers::SHIFT));
        let copy = Binding {
            ctrl: true,
            ..plain(0x43)
        };
        assert!(copy.takes(&egui::Event::Copy, ctrl));
        assert!(!plain(0x43).takes(&egui::Event::Copy, ctrl));
        let insert = Binding { key: 0x2D, ..copy };
        assert!(insert.takes(&egui::Event::Copy, ctrl));
        let plus = Binding { key: 0x6B, ..copy };
        assert!(plus.takes(&event(egui::Key::Plus), ctrl));
        let zero = Binding { key: 0x60, ..copy };
        assert!(zero.takes(&event(egui::Key::Num0), ctrl));
        let paste = egui::Event::Paste("a code".to_owned());
        assert!(!plain(0x56).takes(&paste, none), "a button asked for it");
        assert!(Binding { key: 0x56, ..copy }.takes(&paste, ctrl));

        // O with Ctrl and Alt is the overlay's key like any other.
        let held = egui::Modifiers::CTRL | egui::Modifiers::ALT;
        assert!(Binding::DEFAULT.takes(&event(egui::Key::O), held));
        assert!(!Binding::DEFAULT.takes(&event(egui::Key::O), none));
    }

    #[test]
    fn tab_moves_the_focus_in_front_and_alt_tab_leaves() {
        let tab = plain(0x09);
        assert!(!tab.wanted(press(0x09, false, true)), "in front");
        assert!(tab.wanted(press(0x09, false, false)), "in the game");
        assert!(!tab.wanted(press(0x09, true, false)), "Alt+Tab");
        let ctrl = Binding { ctrl: true, ..tab };
        let held = Held {
            ctrl: true,
            ..Held::default()
        };
        assert!(ctrl.wanted(Press {
            held,
            ..press(0x09, false, true)
        }));
    }

    #[test]
    fn the_old_named_keys_still_read() {
        let read = |text: &str| serde_json::from_str::<Binding>(text).unwrap();
        assert_eq!(read(r#""ctrl-alt-o""#), Binding::DEFAULT);
        assert_eq!(read(r#""ctrl-shift-o""#).label(), "Ctrl+Shift+O");
        assert_eq!(read(r#""ctrl-alt-f8""#).label(), "Ctrl+Alt+F8");
        let side = Binding {
            key: 5,
            ctrl: false,
            alt: false,
            shift: false,
        };
        let written = serde_json::to_string(&side).unwrap();
        assert_eq!(read(&written), side);
        assert_eq!(side.label(), "Mouse 4");
    }

    #[test]
    fn extra_modifiers_still_match() {
        let press = |key, ctrl, alt, shift| Press {
            key,
            held: Held { ctrl, alt, shift },
            ours: false,
        };
        let side = Binding {
            key: 5,
            ctrl: false,
            alt: false,
            shift: false,
        };
        assert!(side.matches(press(5, true, false, true)));
        assert!(!side.matches(press(6, false, false, false)));
        assert!(Binding::DEFAULT.matches(press(0x4F, true, true, true)));
        assert!(!Binding::DEFAULT.matches(press(0x4F, true, false, false)));

        let in_front = |key| Press {
            ours: true,
            ..press(key, true, true, false)
        };
        let chord = Binding {
            ctrl: true,
            alt: true,
            ..side
        };
        assert!(chord.wanted(in_front(5)), "it works in front");
        assert!(!side.wanted(in_front(5)), "with only its own keys held");
        let right = Binding { key: 2, ..chord };
        assert!(!right.wanted(in_front(2)));
        assert!(right.wanted(press(2, true, true, false)));
        assert!(Binding::DEFAULT.wanted(in_front(0x4F)));
        let own = Press {
            ours: true,
            ..press(0x4F, false, false, false)
        };
        assert!(
            !Binding { key: 0x4F, ..side }.wanted(own),
            "the window's own"
        );
        assert!(super::passed_over(0x5B) && super::passed_over(0x5C));
        assert!(!super::passed_over(0x77));
    }
}
