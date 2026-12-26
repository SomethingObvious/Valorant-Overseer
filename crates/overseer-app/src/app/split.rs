//! The edge between the board and the detail panel.

use egui::{Key, Rect, Sense, Ui};
use overseer_ui::{colour, space};

use super::{COMPACT, WIDE};
use crate::board;

const PANEL_NARROW: f32 = 280.0;
const PANEL_WIDE: f32 = 340.0;
const PANEL_MOST: f32 = 680.0;
const BOARD_LEAST: f32 = COMPACT - PANEL_NARROW;

pub(crate) fn panel_width(width: f32, chosen: Option<f32>) -> f32 {
    if let Some(chosen) = chosen {
        let widest = (width - BOARD_LEAST).clamp(PANEL_NARROW, PANEL_MOST);
        return chosen.clamp(PANEL_NARROW, widest);
    }
    if width >= WIDE {
        (width - board::full_width()).clamp(PANEL_WIDE, PANEL_MOST)
    } else {
        PANEL_NARROW
    }
}

pub(crate) fn panel_grip(ui: &Ui, panel: Rect, width: f32, chosen: &mut Option<f32>) -> bool {
    let grip = Rect::from_x_y_ranges(panel.left() - 3.0..=panel.left() + 5.0, panel.y_range());
    let response = ui
        .interact(grip, egui::Id::new("panel-grip"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    response
        .widget_info(|| egui::WidgetInfo::slider(true, f64::from(panel.width()), "Panel width"));
    if response.has_focus() {
        // Left and right resize it rather than move focus on.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
        let (wider, narrower) = ui.input(|i| {
            (
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
            )
        });
        if wider != narrower {
            let step = if wider { space::XL } else { -space::XL };
            *chosen = Some(panel_width(width, Some(panel.width() + step)));
            return true;
        }
    }
    if response.dragged()
        && let Some(at) = response.interact_pointer_pos()
    {
        *chosen = Some(panel_width(width, Some(panel.right() - at.x)));
    }
    if response.hovered() || response.dragged() || response.has_focus() {
        ui.painter()
            .vline(panel.left() + 0.5, panel.y_range(), (2.0, colour::TEXT_DIM));
    }
    if response.double_clicked() {
        *chosen = None;
        return true;
    }
    response.drag_stopped()
}

#[cfg(test)]
mod tests {
    use super::panel_grip;

    /// A real drag on the panel's edge, in a 1200 wide window whose panel
    /// starts 340 wide: 100 points left makes it 440, and a double click
    /// gives the width back to the window.
    #[test]
    fn the_panel_edge_drags() {
        let panel = egui::Rect::from_min_max(egui::pos2(860.0, 0.0), egui::pos2(1200.0, 600.0));
        let mut shot = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1200.0, 600.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, state: &mut (Option<f32>, bool)| {
                    let at = state.0.map_or(panel, |w| {
                        egui::Rect::from_min_max(egui::pos2(1200.0 - w, 0.0), panel.max)
                    });
                    state.1 |= panel_grip(ui, at, 1200.0, &mut state.0);
                },
                (None, false),
            );
        let y = 300.0;
        shot.hover_at(egui::pos2(861.0, y));
        shot.run();
        shot.drag_at(egui::pos2(861.0, y));
        shot.run();
        for x in [840.0, 800.0, 761.0] {
            shot.hover_at(egui::pos2(x, y));
            shot.run();
        }
        shot.drop_at(egui::pos2(761.0, y));
        shot.run();
        let (chosen, saved) = *shot.state();
        assert!(
            chosen.is_some_and(|w| (w - 439.0).abs() < 0.5),
            "the panel is {chosen:?} wide"
        );
        assert!(saved, "letting go didn't ask for a save");

        let edge = egui::pos2(762.0, y);
        shot.hover_at(edge);
        shot.run();
        for pressed in [true, false, true, false] {
            shot.event(egui::Event::PointerButton {
                pos: edge,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            shot.step();
        }
        assert_eq!(
            shot.state().0,
            None,
            "a double click kept the dragged width"
        );

        shot.state_mut().1 = false;
        shot.ctx
            .memory_mut(|m| m.request_focus(egui::Id::new("panel-grip")));
        shot.run();
        shot.key_press(egui::Key::ArrowLeft);
        shot.run();
        let (chosen, saved) = *shot.state();
        assert_eq!(chosen, Some(356.0), "the left arrow didn't widen it");
        assert!(saved, "a key press didn't ask for a save");
    }
}
