//! The installer as a window: it asks its questions, then runs
//! `scripts/install.ps1` with the log on screen, so there is only one installer
//! to keep right. `--silent --region na` skips the window.

#![windows_subsystem = "windows"]

mod payload;
mod plan;
mod run;
mod shot;
mod wizard;

use std::path::PathBuf;

use eframe::NativeOptions;
use egui::ViewportBuilder;
use overseer_ui::draw;

const SIZE: [f32; 2] = [720.0, 520.0];

fn main() -> eframe::Result {
    let carried = std::env::current_exe()
        .ok()
        .filter(|exe| payload::carried(exe).is_some());
    let root = match (&carried, payload::home()) {
        (Some(_), Some(home)) => home,
        _ => install_root(),
    };
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--silent") {
        let done = region(&args).and_then(|asked| run::silent(&root, asked, carried.as_deref()));
        if let Err(why) = done {
            println!("{why}");
            run::write_down(&run::log_file(), &why);
            std::process::exit(1);
        }
        return Ok(());
    }

    let mut viewport = ViewportBuilder::default()
        .with_title("Valorant Overseer Setup")
        .with_inner_size(SIZE)
        .with_min_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(false);
    if let Some(icon) = overseer_ui::art::logo_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let made = std::cell::Cell::new(false);
    let show = |way: draw::Draw| {
        let options = NativeOptions {
            viewport: viewport.clone(),
            renderer: if way == draw::Draw::OpenGl {
                eframe::Renderer::Glow
            } else {
                eframe::Renderer::Wgpu
            },
            wgpu_options: draw::low_power_wgpu(way),
            ..NativeOptions::default()
        };
        eframe::run_native(
            "Valorant Overseer setup",
            options,
            Box::new(|cc| {
                made.set(true);
                Ok(Box::new(wizard::Wizard::new(
                    cc,
                    root.clone(),
                    carried.clone(),
                )))
            }),
        )
    };
    first_that_opens(&made, show)
}

/// Tries each way of drawing until one makes the window, and runs it.
fn first_that_opens(
    made: &std::cell::Cell<bool>,
    show: impl Fn(draw::Draw) -> eframe::Result,
) -> eframe::Result {
    let mut why = "the graphics driver crashed".to_owned();
    for way in draw::DRAWS {
        // The painter panics when the graphics driver fails under it.
        let shown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| show(way)));
        if made.get() {
            if !matches!(shown, Ok(Ok(()))) {
                run::tell(
                    "Setup closed because of a problem with your graphics driver. Run it again, and if it keeps closing, restart your PC.",
                );
            }
            return shown.unwrap_or(Ok(()));
        }
        if let Ok(Err(e)) = shown {
            why = e.to_string();
        }
    }
    run::tell(&format!(
        "Setup couldn't open its window ({why}). Update your graphics driver and try again, or run this setup with --silent --region followed by na, eu, ap, kr, latam, or br. If nothing is installed after that, {} says why.",
        run::log_file().display()
    ));
    Ok(())
}

/// The region `--region eu` or `--region=eu` asks for, by its place in
/// [`plan::REGIONS`].
fn region(args: &[String]) -> Result<Option<usize>, String> {
    let Some(at) = args
        .iter()
        .position(|a| a == "--region" || a.starts_with("--region="))
    else {
        return Ok(None);
    };
    let given = args
        .get(at)
        .and_then(|a| a.split_once('='))
        .map(|(_, value)| value)
        .or_else(|| args.get(at + 1).map(String::as_str))
        .unwrap_or_default();
    plan::region(given).map(Some).ok_or_else(|| {
        format!("Unknown region '{given}'. Use na, eu, ap, kr, latam, or br after --region.")
    })
}

fn install_root() -> PathBuf {
    if let Some(from_env) = std::env::var_os("OVERSEER_ROOT") {
        return PathBuf::from(from_env);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.ancestors()
                .find(|dir| dir.join("scripts").join("install.ps1").is_file())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::{first_that_opens, region};
    use overseer_ui::draw::Draw;

    #[test]
    fn a_window_opens_with_the_first_way_of_drawing_that_works() {
        let made = std::cell::Cell::new(false);
        let tried = std::cell::RefCell::new(Vec::new());
        let ran = first_that_opens(&made, |way| {
            tried.borrow_mut().push(way);
            match way {
                Draw::Dx12 => Err(eframe::Error::AppCreation("no device".into())),
                // As a panic in the painter does, without its message.
                Draw::Gpu => std::panic::resume_unwind(Box::new(())),
                Draw::OpenGl => Err(eframe::Error::AppCreation("no OpenGL".into())),
                Draw::Software => {
                    made.set(true);
                    Ok(())
                }
            }
        });
        assert!(ran.is_ok());
        assert_eq!(tried.into_inner(), overseer_ui::draw::DRAWS);
    }

    #[test]
    fn a_region_is_read_either_way_and_a_wrong_one_is_refused() {
        let asked = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            region(&args)
        };
        assert_eq!(asked(&["setup", "--silent"]), Ok(None));
        assert_eq!(asked(&["setup", "--region", "eu"]), Ok(Some(1)));
        assert_eq!(asked(&["setup", "--region=EU"]), Ok(Some(1)));
        assert!(asked(&["setup", "--region=moon"]).is_err());
        assert!(asked(&["setup", "--region", "--silent"]).is_err());
        assert!(asked(&["setup", "--region"]).is_err());
    }
}
