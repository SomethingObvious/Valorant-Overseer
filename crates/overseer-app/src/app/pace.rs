//! How much the window moves, which follows how fast it draws.

use eframe::Frame;
use egui::Ui;
use overseer_ui::motion;

use super::Overseer;
use crate::settings::{self, Quality};

/// A frame over this many seconds is a frame that missed, at 60Hz with room
/// to spare for the compositor.
const SLOW_FRAME: f32 = 1.0 / 45.0;
const SLOW_STREAK: u32 = 3;
const FAST_STREAK: u32 = 600;
/// How long to let the window settle before believing anything its frame
/// clock says.
const WARMUP: f64 = 1.5;
const APPEAR: f32 = 0.45;
const STEADY: f64 = 0.15;
/// Most we hold the opening curtain while cached Last Match and Store finish
/// reading from disk so the whole layout fades in together without popping.
const INTRO_AT_MOST: f64 = 1.4;

/// How the frames are keeping to their budget, behind the automatic quality
/// drop and the frame trace.
#[derive(Debug, Default)]
pub(super) struct Budget {
    slow: u32,
    fast: u32,
    pub(super) dropped: bool,
    trace: bool,
    pub(super) calm: Calm,
}

impl Budget {
    pub(super) fn starting(software: bool) -> Self {
        Self {
            trace: std::env::var_os("OVERSEER_TRACE_FRAMES").is_some(),
            calm: if software {
                Calm::Software
            } else if overseer_native::animations() {
                Calm::No
            } else {
                Calm::Animations
            },
            ..Self::default()
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Calm {
    #[default]
    No,
    /// Windows' animation effects are off, which auto takes as a wish for no
    /// motion.
    Animations,
    Software,
}

/// The window fading in, once its size and scale have settled.
#[derive(Debug, Default)]
pub(super) struct Opening {
    at: Option<f64>,
    /// Whether a frame has been drawn since `at`.
    fading: bool,
    settling: Option<((egui::Vec2, f32), f64, f64)>,
}

impl Overseer {
    pub(super) fn pace(&self, base: f32) -> f32 {
        if self.quality() == Quality::Efficient {
            motion::EFFICIENT
        } else {
            base
        }
    }

    pub(super) fn slow_pc(&self) -> bool {
        match self.settings.pc {
            settings::Pc::Auto => !self.machine.slow_because().is_empty(),
            settings::Pc::Fast => false,
            settings::Pc::Slow => true,
        }
    }

    pub(super) const fn quality(&self) -> Quality {
        match self.settings.quality {
            _ if matches!(self.budget.calm, Calm::Software) => Quality::Efficient,
            Quality::Auto
                if self.budget.dropped || matches!(self.budget.calm, Calm::Animations) =>
            {
                Quality::Efficient
            }
            Quality::Auto => Quality::Rich,
            other => other,
        }
    }

    pub(super) fn watch_frames(&mut self, ctx: &egui::Context, frame: &Frame) {
        if self.budget.trace
            && let Some(dt) = frame.info().cpu_usage
        {
            println!(
                "frame {:.2} ms at {:.3} size {:?} scale {}",
                dt * 1000.0,
                ctx.input(|i| i.time),
                ctx.content_rect().size(),
                ctx.pixels_per_point()
            );
        }
        if self.settings.quality != Quality::Auto {
            return;
        }
        let since = ctx.input(|i| i.time);
        let Some(dt) = frame.info().cpu_usage else {
            return;
        };
        if since < WARMUP {
            return;
        }
        if dt > SLOW_FRAME {
            self.budget.slow = self.budget.slow.saturating_add(1);
            self.budget.fast = 0;
            if self.budget.slow >= SLOW_STREAK {
                self.budget.dropped = true;
            }
            return;
        }
        self.budget.slow = 0;
        self.budget.fast = self.budget.fast.saturating_add(1);
        if self.budget.dropped && self.budget.fast >= FAST_STREAK {
            self.budget.dropped = false;
            self.budget.fast = 0;
        }
    }

    pub(super) fn appear(&mut self, ui: &mut Ui, now: f64) {
        let appear = self.pace(APPEAR);
        if appear <= 0.0 {
            // Counted as opened, or picking Full later would fade it in.
            let _opened = self.opening.at.get_or_insert(now);
            return;
        }
        let shape = (ui.ctx().content_rect().size(), ui.ctx().pixels_per_point());
        if self.opening.at.is_none() {
            let (seen, first, changed) = self.opening.settling.get_or_insert((shape, now, now));
            if *seen != shape {
                *seen = shape;
                *changed = now;
            }
            let steady = now - *changed >= STEADY;
            let elapsed = now - *first;
            if !steady && elapsed < INTRO_AT_MOST {
                ui.multiply_opacity(0.0);
                ui.ctx().request_repaint();
                return;
            }
            if !self.intro_ready() && elapsed < INTRO_AT_MOST {
                ui.multiply_opacity(0.0);
                let left = (INTRO_AT_MOST - elapsed).max(0.05);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(left));
                return;
            }
        }
        let opened = self.opening.at.get_or_insert(now);
        // The first frame decodes every picture in it, and counting that time
        // would skip the start of the fade.
        if !self.opening.fading && now > *opened {
            self.opening.fading = true;
            *opened = opened.max(now - 1.0 / 60.0);
        }
        let open = (now - *opened) as f32;
        if open < appear {
            ui.multiply_opacity(motion::eased(open / appear));
            ui.ctx().request_repaint();
        }
    }
}
