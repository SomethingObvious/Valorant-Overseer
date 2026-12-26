//! Setting the window up before its first frame.

use std::path::Path;

use eframe::CreationContext;

use super::place::{Spot, WINDOW_KEY};
use super::{Overseer, waker};

impl Overseer {
    /// Sets the window and egui up, and says whether it is drawn in software
    /// and where a window to maximize is restored to.
    pub(super) fn dress(
        cc: &CreationContext<'_>,
        root: &Path,
    ) -> (bool, Option<overseer_native::Area>) {
        overseer_ui::fonts::install_fonts(&cc.egui_ctx);
        overseer_ui::art::warm(&cc.egui_ctx);
        overseer_ui::art::set_fetched_dir(root.join("backend").join("data").join("art"));
        // Lineup clips play in a child of this window, through Windows' engine.
        if let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(cc)
            && let raw_window_handle::RawWindowHandle::Win32(window) = handle.as_raw()
        {
            overseer_native::set_window(window.hwnd.get());
        }
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        // Windows' "Text size" setting, as a zoom of the whole window, since
        // every row and column here is measured from its type.
        cc.egui_ctx.set_zoom_factor(overseer_native::text_scale());
        let spot = cc
            .storage
            .and_then(|s| eframe::get_value::<Spot>(s, WINDOW_KEY))
            .unwrap_or_default();
        let saved = spot.outer_position_pixels.zip(spot.inner_size_points);
        let back = saved.and_then(|(at, size)| {
            overseer_native::put_back(
                [at.x as i32, at.y as i32],
                (size * cc.egui_ctx.zoom_factor()).into(),
            )
        });
        // The first size can be more than a small screen has room for, and
        // so can a saved one whose monitor is gone.
        let full = spot.maximized || (overseer_native::fit() && saved.is_none());
        let maximize = full.then(|| overseer_native::fill(back)).flatten();
        cc.egui_ctx
            .set_style_of(egui::Theme::Dark, overseer_ui::style());
        // A press is a drag once it moves, and a click however long it takes.
        cc.egui_ctx
            .options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
        let software = match cc.wgpu_render_state.as_ref() {
            Some(state) => {
                let adapter = state.adapter.get_info();
                println!("{}", crate::probe::adapter_line(&adapter));
                overseer_ui::draw::software(&adapter)
            }
            // Its driver's name is only an unsafe call away. With no GPU
            // listed, though, OpenGL can only be drawing in software.
            None if cc.gl.is_some() => {
                println!("adapter OpenGL through glow");
                !overseer_native::any_gpu()
            }
            None => false,
        };
        if software {
            overseer_native::one_core();
            overseer_native::step_back();
        }
        (software, maximize)
    }

    /// A flag that is set once the graphics driver goes away. Only the window
    /// itself painting ends the app then, and while it is minimized the
    /// overlay is all that paints.
    pub(super) fn watch_driver(
        cc: &CreationContext<'_>,
        root: &Path,
    ) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        let gone = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
        if let Some(state) = &cc.wgpu_render_state {
            let (lost, wake) = (std::sync::Arc::clone(&gone), waker(&cc.egui_ctx));
            let root = root.to_path_buf();
            state.device.set_device_lost_callback(move |why, words| {
                if why != eframe::egui_wgpu::wgpu::DeviceLostReason::Destroyed
                    && !lost.swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    crate::write_down(&root, &format!("the graphics device was lost: {words}"));
                    wake();
                }
            });
        }
        gone
    }
}
