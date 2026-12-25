//! What is done to the wheel and the mouse buttons before egui sees them.

#[derive(Debug, Default)]
pub(super) struct Wheel {
    at: f64,
    boost: f32,
}

impl Wheel {
    const BASE: f32 = 1.6;
    const FLICK: f64 = 0.12;
    const STEP: f32 = 0.15;
    const MOST: f32 = 1.6;

    /// Whether `delta` is whole notches of a wheel. Windows sends a touchpad
    /// the same way, in small parts of one.
    pub(super) fn whole(delta: egui::Vec2) -> bool {
        delta != egui::Vec2::ZERO && (delta - delta.round()).length() < 1e-3
    }

    pub(super) fn notch(&mut self, now: f64) -> f32 {
        self.boost = if now - self.at < Self::FLICK {
            (self.boost + Self::STEP).min(Self::MOST)
        } else {
            1.0
        };
        self.at = now;
        Self::BASE * self.boost
    }
}

/// Lets go of every mouse button that is down as the window loses the focus,
/// since the release goes to the other window. The moves keep it from being a
/// click.
pub(super) fn let_go(ctx: &egui::Context, raw_input: &mut egui::RawInput) {
    use egui::PointerButton::{Extra1, Extra2, Middle, Primary, Secondary};
    let left = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(false));
    if !raw_input.events.iter().any(left) {
        return;
    }
    let mut held = vec![Primary, Secondary, Middle, Extra1, Extra2];
    let mut at = ctx.input(|i| {
        held.retain(|button| i.pointer.button_down(*button));
        i.pointer.interact_pos()
    });
    // egui hasn't seen this frame's own presses and releases yet.
    for event in &raw_input.events {
        match event {
            egui::Event::PointerMoved(pos) => at = Some(*pos),
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                ..
            } => {
                at = Some(*pos);
                held.retain(|other| other != button);
                if *pressed {
                    held.push(*button);
                }
            }
            _ => {}
        }
    }
    let Some(pos) = at.filter(|_| !held.is_empty()) else {
        return;
    };
    // egui counts a press as a click until it is 6 points from where it began,
    // which can be to the right of here.
    raw_input.events.extend([
        egui::Event::PointerMoved(pos + egui::vec2(20.0, 0.0)),
        egui::Event::PointerMoved(pos),
    ]);
    let release = |button| egui::Event::PointerButton {
        pos,
        button,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    };
    raw_input.events.extend(held.into_iter().map(release));
}

#[cfg(test)]
mod tests {
    use super::Wheel;

    #[test]
    fn leaving_the_window_lets_go_of_what_is_still_down() {
        use egui::PointerButton::{Middle, Primary, Secondary};
        let pos = egui::pos2(50.0, 50.0);
        let button = |button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let leave = egui::Event::WindowFocused(false);
        // Whether a button is down, and whether anything was clicked, once
        // `frames` are over.
        let after = |frames: Vec<Vec<egui::Event>>| {
            let ctx = egui::Context::default();
            let mut seen = (false, 0);
            for events in frames {
                let mut input = egui::RawInput {
                    events,
                    ..egui::RawInput::default()
                };
                super::let_go(&ctx, &mut input);
                let mut drawn = ctx.run_ui(input, |ui| {
                    let pointer = ui.input(|i| i.pointer.clone());
                    // A second release right behind the first is a double click.
                    let clicks = usize::from(pointer.any_click())
                        + usize::from(pointer.button_double_clicked(Primary));
                    seen = (pointer.any_down(), seen.1 + clicks);
                });
                drawn.textures_delta.clear();
            }
            seen
        };
        for held in [Primary, Secondary, Middle] {
            let frames = vec![vec![button(held, true)], vec![leave.clone()]];
            assert_eq!(after(frames), (false, 0), "{held:?}");
        }
        let both = vec![
            vec![button(Secondary, true), button(Middle, true)],
            vec![leave.clone()],
        ];
        assert_eq!(after(both), (false, 0));
        let real = vec![
            vec![button(Primary, true)],
            vec![button(Primary, false), leave.clone()],
        ];
        assert_eq!(after(real), (false, 1), "a click that was over in time");
        let sudden = vec![vec![button(Primary, true), leave.clone()]];
        assert_eq!(after(sudden), (false, 0));
        let slipped = egui::Event::PointerMoved(pos - egui::vec2(5.0, 0.0));
        let frames = vec![vec![button(Primary, true)], vec![slipped], vec![leave]];
        assert_eq!(after(frames), (false, 0), "a slip that was still a click");
    }

    #[test]
    fn leaving_the_window_lets_go_of_the_button_without_a_click() {
        let ctx = egui::Context::default();
        let pos = egui::pos2(50.0, 50.0);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                events,
                ..egui::RawInput::default()
            };
            super::let_go(&ctx, &mut input);
            let mut seen = (false, false);
            let mut drawn = ctx.run_ui(input, |ui| {
                let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
                let bar = ui.allocate_rect(whole, egui::Sense::click_and_drag());
                seen = (bar.is_pointer_button_down_on(), bar.clicked());
            });
            drawn.textures_delta.clear();
            seen
        };
        frame(vec![egui::Event::PointerMoved(pos)]);
        frame(vec![button(true)]);
        assert_eq!(frame(Vec::new()), (true, false));
        assert_eq!(
            frame(vec![egui::Event::WindowFocused(false)]),
            (false, false)
        );
        assert_eq!(frame(Vec::new()), (false, false));
        assert_eq!(frame(vec![button(false)]), (false, false), "the late one");
    }

    #[test]
    fn only_whole_notches_are_boosted() {
        assert!(Wheel::whole(egui::vec2(0.0, -1.0)));
        assert!(Wheel::whole(egui::vec2(0.0, 3.0)));
        assert!(!Wheel::whole(egui::vec2(0.0, 0.1)));
        assert!(!Wheel::whole(egui::vec2(0.0, 1.4)));
        assert!(!Wheel::whole(egui::Vec2::ZERO));
    }
}
