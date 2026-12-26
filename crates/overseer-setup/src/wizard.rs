use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::{App, CreationContext, Frame};
use egui::{Align2, CentralPanel, Panel, Rect, ScrollArea, Sense, Ui, pos2, vec2};
use overseer_ui::chrome::{self, Button};
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_at, caps_text};
use overseer_ui::{art, colour, shape, size, space};

use crate::plan::{self, Finding, REGIONS, Survey};
use crate::run::{self, Line, Running};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Look,
    Choose,
    Install,
}

pub(crate) struct Wizard {
    root: PathBuf,
    carried: Option<PathBuf>,
    survey: Survey,
    step: Step,
    region: usize,
    running: Option<Running>,
    log: Vec<String>,
    outcome: Option<bool>,
    /// When a close was last refused because the installer was working.
    refused: Option<Instant>,
}

/// How long after a refused close another one stops the installer.
const AGAIN: Duration = Duration::from_secs(10);
/// A close this soon after the first is the same double click.
const SAME_CLICK: Duration = Duration::from_millis(500);

impl std::fmt::Debug for Wizard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wizard")
            .field("step", &self.step)
            .field("outcome", &self.outcome)
            .finish_non_exhaustive()
    }
}

impl Wizard {
    pub(crate) fn new(cc: &CreationContext<'_>, root: PathBuf, carried: Option<PathBuf>) -> Self {
        overseer_ui::fonts::install_fonts(&cc.egui_ctx);
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        cc.egui_ctx
            .set_style_of(egui::Theme::Dark, overseer_ui::style());
        let survey = plan::survey(&root, carried.is_some());
        Self {
            root,
            carried,
            region: survey.region.unwrap_or(0),
            survey,
            step: Step::Look,
            running: None,
            log: Vec::new(),
            outcome: None,
            refused: None,
        }
    }

    /// Refuses the first close while the installer works, since it dies halfway
    /// with its output pipe. One that hangs can still be ended by a second.
    fn closing(&mut self, ctx: &egui::Context) {
        if !self.installing() || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let since = self.refused.map(|at| at.elapsed());
        if since.is_some_and(|since| (SAME_CLICK..AGAIN).contains(&since))
            && self.running.as_ref().is_some_and(Running::stop)
        {
            return;
        }
        if since.is_some_and(|since| (SAME_CLICK..AGAIN).contains(&since)) {
            let told =
                "  ! Setup can't be stopped during this step. Wait a moment, then try again.";
            if self.log.last().is_none_or(|line| line != told) {
                self.log.push(told.to_owned());
            }
        }
        if since.is_none_or(|since| since >= AGAIN) {
            self.refused = Some(Instant::now());
            self.log.push("  ! Setup is still working. Close it again in the next 10 seconds to stop it, which leaves the install unfinished.".to_owned());
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    }

    fn open(&mut self, ctx: &egui::Context) {
        match run::open(&self.root) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.log.push(format!(
                "  x Couldn't open Overseer: {e}. An antivirus may be blocking overseer.exe."
            )),
        }
    }

    fn pump(&mut self) {
        let Some(running) = self.running.as_ref() else {
            return;
        };
        for line in running.drain() {
            match line {
                Line::Said(text) => {
                    let trimmed = text.trim_end().to_owned();
                    if !trimmed.is_empty() {
                        self.log.push(trimmed);
                    }
                }
                Line::Done(ok) => self.outcome = Some(ok),
            }
        }
    }

    const fn installing(&self) -> bool {
        self.running.is_some() && self.outcome.is_none()
    }

    fn look_again(&mut self) {
        self.survey = plan::survey(&self.root, self.carried.is_some());
        self.region = self.survey.region.unwrap_or(self.region);
    }

    fn begin(&mut self, ctx: &egui::Context) {
        let region = REGIONS.get(self.region).map_or("na", |r| r.0);
        let waker = ctx.clone();
        self.log.clear();
        self.outcome = None;
        self.refused = None;
        self.running = Some(run::start(
            &self.root,
            region,
            self.carried.as_deref(),
            move || waker.request_repaint(),
        ));
        self.step = Step::Install;
    }
}

impl App for Wizard {
    // eframe calls this for a minimized window too, and `ui` only for one on screen.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        self.pump();
        self.closing(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut Frame) {
        let chrome = egui::Frame::NONE.fill(colour::BG);
        let pressed = Panel::top("head")
            .exact_size(HEAD)
            .frame(egui::Frame::NONE.fill(colour::BG_RAISED))
            .show(ui, |ui| header(ui, self.step))
            .inner;
        match pressed {
            Some(Button::Minimize) => {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            Some(Button::Close) => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {}
        }
        chrome::outline(ui.ctx());
        chrome::focus(ui.ctx());
        Panel::bottom("foot")
            .exact_size(space::XXL + space::MD)
            .frame(egui::Frame::NONE.fill(colour::BG_RAISED))
            .show(ui, |ui| {
                let updating = self.survey.region.is_some();
                let blocked = self.survey.blocked();
                if let Some(next) = footer(ui, self.step, self.outcome, (blocked, updating)) {
                    match next {
                        Action::Choose => self.step = Step::Choose,
                        Action::Back => self.step = Step::Look,
                        Action::Install => self.begin(ui.ctx()),
                        Action::Open => self.open(ui.ctx()),
                        Action::Close => {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Action::Recheck => self.look_again(),
                        Action::CopyLog => ui.ctx().copy_text(self.log.join("\n")),
                    }
                }
            });
        CentralPanel::default()
            .frame(chrome)
            .show(ui, |ui| match self.step {
                Step::Look => look(ui, &self.survey),
                Step::Choose => choose(ui, &mut self.region),
                Step::Install => install(ui, &self.log, self.outcome),
            });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Choose,
    Back,
    Install,
    Open,
    Close,
    Recheck,
    CopyLog,
}

const HEAD: f32 = space::XXL + space::XL;

/// The wizard's title bar: the mark and the name, where you are in it, then
/// minimize and close. The window has no frame from Windows, so this bar is
/// what drags it. Says which button was clicked.
pub(crate) fn header(ui: &mut Ui, step: Step) -> Option<Button> {
    let (rect, bar) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEAD), Sense::click_and_drag());
    let _fills = chrome::drag(ui, &bar);
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let (buttons_at, clicked) = chrome::buttons(
        ui,
        rect,
        &[Button::Close, Button::Minimize],
        chrome::State::default(),
    );
    let painter = ui.painter().clone();
    let middle = rect.center().y;
    let font = Face::Display.at(size::TITLE);
    let mut start = rect.left() + space::XL;
    if let Some(mark) = art::mark(ui.ctx()) {
        let galley = painter.layout_job(overseer_ui::text::caps(
            "Valorant",
            font.clone(),
            colour::TEXT_STRONG,
        ));
        let caps = galley.mesh_bounds;
        let centre = middle - galley.size().y / 2.0 + caps.center().y;
        let tall = caps.height() * art::MARK_OVER_CAPS;
        let at = Rect::from_min_size(
            pos2(start, centre - tall / 2.0),
            vec2(tall * mark.aspect_ratio(), tall),
        );
        let mut mesh = egui::Mesh::with_texture(mark.id());
        mesh.add_rect_with_uv(
            at,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        painter.add(egui::Shape::mesh(mesh));
        start = at.right() + space::MD;
    }
    let after = caps_text(
        &painter,
        pos2(start, middle),
        Align2::LEFT_CENTER,
        "Valorant",
        font,
        colour::TEXT_STRONG,
    );
    let after = caps_text(
        &painter,
        pos2(after.right() + space::MD, middle),
        Align2::LEFT_CENTER,
        "Overseer",
        Face::Display.at(size::TITLE),
        colour::TEXT_STRONG,
    );
    caps_at(
        &painter,
        pos2(after.right() + space::LG, middle + 1.0),
        Align2::LEFT_CENTER,
        "Setup",
        Face::Display.at(size::LABEL),
        colour::TEXT_DIM,
    );

    let mut x = buttons_at - space::XL;
    for at in [Step::Install, Step::Choose, Step::Look] {
        let done = step_index(step) >= step_index(at);
        let mark = Rect::from_min_size(pos2(x - 18.0, middle - 2.0), vec2(14.0, 3.0));
        painter.rect_filled(mark, 0, if done { colour::INFO } else { colour::LINE });
        x -= 22.0;
    }
    painter.hline(rect.x_range(), rect.bottom() - 1.0, (1.0, colour::LINE));
    clicked
}

const fn step_index(step: Step) -> u8 {
    match step {
        Step::Look => 0,
        Step::Choose => 1,
        Step::Install => 2,
    }
}

pub(crate) fn look(ui: &mut Ui, survey: &Survey) {
    title(
        ui,
        "What This PC Has",
        "Nothing has been changed yet. This is only a look.",
    );
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for finding in &survey.findings {
                row(ui, finding);
            }
            if survey.blocked() {
                ui.add_space(space::LG);
                overseer_ui::widgets::say(
                    ui,
                    space::XL,
                    colour::BAD,
                    "The install can't go ahead until the red line above is fixed. Then press Check Again.",
                );
            }
        });
}

fn row(ui: &mut Ui, finding: &Finding) {
    let width = ui.available_width();
    // Wrapped inside its own column, because a folder path or a Windows error
    // can run past the edge of the window.
    let detail = ui.painter().layout(
        finding.detail.clone(),
        Face::Body.at(size::MICRO),
        colour::TEXT_DIM,
        width - 190.0 - space::XL,
    );
    let line = detail.rows.first().map_or(0.0, |r| r.height());
    let (rect, _response) = ui.allocate_exact_size(
        vec2(width, space::ROW + detail.size().y - line),
        Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    let tint = if finding.blocking {
        colour::BAD
    } else {
        colour::ALLY
    };
    let middle = rect.top() + space::ROW / 2.0;
    let mark = Rect::from_min_size(pos2(rect.left() + space::XL, middle - 4.0), vec2(8.0, 8.0));
    painter.rect_filled(mark, 0, tint);
    painter.text(
        pos2(mark.right() + space::LG, middle),
        Align2::LEFT_CENTER,
        &finding.what,
        Face::Body.at(size::BODY),
        colour::TEXT_STRONG,
    );
    painter.galley(
        pos2(rect.left() + 190.0, middle - line / 2.0),
        detail,
        colour::TEXT_DIM,
    );
}

pub(crate) fn choose(ui: &mut Ui, region: &mut usize) {
    title(
        ui,
        "Where You Play",
        "So the backend talks to the right Riot servers. Run setup again to change it.",
    );
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (index, (key, name)) in REGIONS.iter().enumerate() {
                if option_row(ui, name, &key.to_uppercase(), *region == index) {
                    *region = index;
                }
            }
        });
}

pub(crate) fn install(ui: &mut Ui, log: &[String], outcome: Option<bool>) {
    let (heading_text, detail) = match outcome {
        None => (
            "Installing",
            "This takes a minute the first time, while Python is fetched.",
        ),
        Some(true) => (
            "Done",
            "Everything is installed. Open it now, or from the desktop any time.",
        ),
        Some(false) => (
            "The Install Failed",
            "The last few lines below say why. Fix that, then press Try Again. Copy Log puts the whole log on the clipboard to share.",
        ),
    };
    title(ui, heading_text, detail);
    let frame = egui::Frame::NONE
        .fill(colour::BG_RAISED)
        .stroke(egui::Stroke::new(1.0, colour::LINE))
        .inner_margin(egui::Margin::symmetric(space::LG as i8, space::MD as i8));
    ui.add_space(space::MD);
    frame.show(ui, |ui| {
        ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for line in log {
                    log_line(ui, line);
                }
            });
    });
}

fn log_line(ui: &mut Ui, line: &str) {
    let trimmed = line.trim_start();
    let words = ["+ ", "x ", "! "]
        .iter()
        .find_map(|mark| trimmed.strip_prefix(mark));
    let indent = if words.is_some() { space::XL } else { 0.0 };
    let body = ui.painter().layout(
        words.unwrap_or(trimmed).to_owned(),
        Face::Body.at(size::MICRO + 1.0),
        if words.is_some() {
            colour::TEXT
        } else {
            colour::TEXT_DIM
        },
        ui.available_width() - indent,
    );
    let first = body.rows.first().map_or(0.0, |r| r.height());
    let (rect, _response) = ui.allocate_exact_size(
        vec2(ui.available_width(), space::XL + body.size().y - first),
        Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let middle = rect.top() + space::XL / 2.0;
    if let Some(step) = trimmed.strip_prefix("==> ") {
        let _step = caps_text(
            painter,
            pos2(rect.left(), middle),
            Align2::LEFT_CENTER,
            step,
            Face::Display.at(size::LABEL),
            colour::TEXT_STRONG,
        );
        return;
    }
    let tint = tint_for(line);
    let mark = pos2(rect.left() + space::SM, middle);
    let ink = egui::Stroke::new(1.5, tint);
    match trimmed.get(..2) {
        Some("+ ") => {
            let _tick = painter.add(egui::Shape::line(
                vec![
                    mark + vec2(-4.0, 0.0),
                    mark + vec2(-1.0, 3.0),
                    mark + vec2(4.0, -3.0),
                ],
                ink,
            ));
        }
        Some("x ") => {
            painter.line_segment([mark + vec2(-3.5, -3.5), mark + vec2(3.5, 3.5)], ink);
            painter.line_segment([mark + vec2(-3.5, 3.5), mark + vec2(3.5, -3.5)], ink);
        }
        Some("! ") => {
            let _dot = painter.circle_filled(mark, 3.0, tint);
        }
        _ => {}
    }
    painter.galley(
        pos2(rect.left() + indent, middle - first / 2.0),
        body,
        colour::TEXT_DIM,
    );
}

fn tint_for(line: &str) -> egui::Color32 {
    let trimmed = line.trim_start();
    if trimmed.starts_with("x ") {
        colour::BAD
    } else if trimmed.starts_with("+ ") {
        colour::ALLY
    } else if trimmed.starts_with("! ") {
        colour::WARN
    } else if trimmed.starts_with("==>") {
        colour::TEXT_STRONG
    } else {
        colour::TEXT_DIM
    }
}

fn title(ui: &mut Ui, text: &str, about: &str) {
    ui.add_space(space::LG);
    let (rect, _response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XXL), Sense::hover());
    if ui.is_rect_visible(rect) {
        caps_at(
            ui.painter(),
            pos2(rect.left() + space::XL, rect.center().y),
            Align2::LEFT_CENTER,
            text,
            Face::Heavy.at(size::DISPLAY),
            colour::TEXT_STRONG,
        );
    }
    note(ui, about, colour::TEXT_FAINT);
    ui.add_space(space::MD);
}

fn note(ui: &mut Ui, text: &str, tint: egui::Color32) {
    let words = ui.painter().layout(
        text.to_owned(),
        Face::Body.at(size::MICRO),
        tint,
        space::XL.mul_add(-2.0, ui.available_width()),
    );
    let first = words.rows.first().map_or(0.0, |r| r.height());
    let (rect, _response) = ui.allocate_exact_size(
        vec2(ui.available_width(), space::XL + words.size().y - first),
        Sense::hover(),
    );
    if ui.is_rect_visible(rect) {
        let top = rect.top() + (space::XL - first) / 2.0;
        ui.painter()
            .galley(pos2(rect.left() + space::XL, top), words, tint);
    }
}

fn option_row(ui: &mut Ui, name: &str, about: &str, chosen: bool) -> bool {
    overseer_ui::widgets::choice(ui, name, about, chosen, true, false)
}

pub(crate) fn footer(
    ui: &mut Ui,
    step: Step,
    outcome: Option<bool>,
    (blocked, updating): (bool, bool),
) -> Option<Action> {
    let (rect, _response) = ui.allocate_exact_size(
        vec2(ui.available_width(), space::XXL + space::MD),
        Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return None;
    }
    ui.painter()
        .hline(rect.x_range(), rect.top(), (1.0, colour::LINE));

    let (label, action, enabled) = match step {
        Step::Look if blocked => ("Check Again", Action::Recheck, true),
        Step::Look if updating => ("Update", Action::Install, true),
        Step::Look => ("Continue", Action::Choose, true),
        Step::Choose => ("Install", Action::Install, true),
        Step::Install => match outcome {
            None => ("Working", Action::Close, false),
            Some(true) => ("Open Valorant Overseer", Action::Open, true),
            Some(false) => ("Try Again", Action::Install, true),
        },
    };

    let back = step == Step::Choose && button(ui, rect, "Back", 1, true);
    let copy =
        step == Step::Install && outcome == Some(false) && button(ui, rect, "Copy Log", 1, true);
    let region = step == Step::Look && updating && button(ui, rect, "Region", 1, !blocked);
    if button(ui, rect, label, 0, enabled) && enabled {
        Some(action)
    } else if region && !blocked {
        Some(Action::Choose)
    } else if copy {
        Some(Action::CopyLog)
    } else {
        back.then_some(Action::Back)
    }
}

fn button(ui: &Ui, footer: Rect, label: &str, from_right: usize, enabled: bool) -> bool {
    let narrow = 108.0;
    let font = Face::Display.at(size::LABEL);
    let width = space::XL
        .mul_add(
            2.0,
            overseer_ui::text::caps_width(ui.painter(), label, font.clone()),
        )
        .max(narrow);
    let height = space::XXL;
    let step = narrow + space::MD;
    let x = step.mul_add(-(from_right as f32), footer.right() - space::XL) - width;
    let rect = Rect::from_min_size(
        pos2(x, footer.center().y - height / 2.0),
        vec2(width, height),
    );
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.id().with(label), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let painter = ui.painter();
    // Under the pointer a button inverts outright rather than tinting, as
    // Riot's own buttons do. Otherwise only the one that moves you forward is
    // bright.
    let (fill, text) = if !enabled {
        (colour::LINE, colour::TEXT_FAINT)
    } else if response.hovered() {
        (colour::TEXT_STRONG, colour::VOID)
    } else if from_right == 0 {
        (colour::TEXT, colour::VOID)
    } else {
        (colour::BG_INSET, colour::TEXT)
    };
    painter.add(egui::Shape::gradient_rect(
        rect,
        egui::Direction::TopDown,
        [shape::blend(fill, colour::TEXT_STRONG, 0.10), fill],
    ));
    if from_right > 0 {
        painter.rect_stroke(
            rect,
            0,
            egui::Stroke::new(1.0, colour::LINE),
            egui::StrokeKind::Inside,
        );
    }
    caps_at(
        painter,
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        text,
    );
    response.clicked()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use eframe::App as _;
    use egui::ViewportCommand;
    use overseer_ui::colour;

    use super::{Step, Wizard, tint_for};
    use crate::plan::Survey;
    use crate::run::{Line, Running};

    fn wizard(running: Option<Running>) -> Wizard {
        Wizard {
            root: PathBuf::from("Z:/nowhere"),
            carried: None,
            survey: Survey::default(),
            step: Step::Install,
            region: 0,
            running,
            log: Vec::new(),
            outcome: None,
            refused: None,
        }
    }

    /// What the window is told when `run` meets a close, as eframe runs a
    /// minimized one: the logic alone, with no `ui`.
    fn minimized(run: impl FnMut(&egui::Context)) -> Vec<ViewportCommand> {
        let mut input = egui::RawInput::default();
        let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        root.events.push(egui::ViewportEvent::Close);
        let out = egui::Context::default().run_logic(&input, run);
        out.viewport_commands
            .into_values()
            .flat_map(IntoIterator::into_iter)
            .collect()
    }

    fn close(wizard: &mut Wizard) -> bool {
        let mut frame = eframe::Frame::_new_kittest();
        !minimized(|ctx| wizard.logic(ctx, &mut frame)).contains(&ViewportCommand::CancelClose)
    }

    #[test]
    fn a_minimized_setup_refuses_a_close_only_while_it_installs() {
        let (running, tx) = Running::idle();
        let mut wizard = wizard(Some(running));
        assert!(!close(&mut wizard));
        assert_eq!(wizard.log.len(), 1);
        assert!(!close(&mut wizard), "the same double click");
        assert_eq!(wizard.log.len(), 1);
        // Nothing has been started yet that a second close could stop.
        wizard.refused = Instant::now().checked_sub(Duration::from_secs(1));
        assert!(!close(&mut wizard));
        assert!(wizard.log.last().unwrap().contains("can't be stopped"));
        tx.send(Line::Done(true)).unwrap();
        assert!(close(&mut wizard), "it's done");
    }

    #[test]
    fn trying_again_forgets_a_close_that_was_refused() {
        let mut wizard = wizard(None);
        wizard.refused = Some(Instant::now());
        wizard.begin(&egui::Context::default());
        assert_eq!(wizard.refused, None);
    }

    #[test]
    fn looking_again_takes_the_region_it_finds() {
        let root =
            std::env::temp_dir().join(format!("overseer-setup-again-{}", std::process::id()));
        std::fs::create_dir_all(root.join("backend")).unwrap();
        std::fs::write(root.join("backend").join(".env"), "RIOT_REGION=eu\n").unwrap();
        let mut wizard = wizard(None);
        wizard.root.clone_from(&root);
        wizard.look_again();
        drop(std::fs::remove_dir_all(&root));
        assert_eq!(wizard.region, 1);
    }

    #[test]
    fn a_window_that_does_not_open_keeps_setup_on_screen() {
        let mut wizard = wizard(None);
        let told = minimized(|ctx| wizard.open(ctx));
        assert!(told.is_empty());
        assert!(wizard.log.iter().any(|line| line.starts_with("  x ")));
    }

    #[test]
    fn the_log_reads_the_installers_own_marks() {
        assert_eq!(
            tint_for("  x Setup failed: This PC doesn't meet the requirements above."),
            colour::BAD
        );
        assert_eq!(tint_for("  + Python 3.12.10 x64 ready."), colour::ALLY);
        assert_eq!(
            tint_for("  ! pip install failed. Trying again (2 of 3)."),
            colour::WARN
        );
        assert_eq!(tint_for("==> Checking this PC"), colour::TEXT_STRONG);
        assert_eq!(tint_for("something else entirely"), colour::TEXT_DIM);
    }
}
