//! The curve that shows where somebody falls among their peers.

use egui::{Align2, Sense, Ui, pos2, vec2};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{colour, size, space};

const BELL_MIN_W: f32 = 48.0;
const BELL_H: f32 = 24.0;
const BELL_ENDS: f32 = 16.0;
const BELL_TOP: f32 = 16.0;
pub(super) const BELL_SPAN: f32 = 2.6;
/// The row under the curve's ends for the figures there, above the words.
const BELL_FIGURES: f32 = size::MICRO + 3.0;

pub(super) struct Bell<'a> {
    pub(super) shape: &'a [f32],
    pub(super) lo: f32,
    pub(super) hi: f32,
    pub(super) pos: f32,
    pub(super) at_mark: &'a str,
    pub(super) at_middle: &'a str,
    pub(super) low_figure: &'a str,
    pub(super) high_figure: &'a str,
    pub(super) left_word: &'a str,
    pub(super) right_word: &'a str,
    pub(super) named: &'a str,
}

impl Bell<'_> {
    fn spoken(&self) -> String {
        format!(
            "{}: {}, between {} {} and {} {}",
            self.named,
            self.at_mark,
            self.left_word,
            self.low_figure,
            self.right_word,
            self.high_figure
        )
    }

    const fn figures(&self) -> f32 {
        if self.low_figure.is_empty() && self.high_figure.is_empty() {
            0.0
        } else {
            BELL_FIGURES
        }
    }
}

struct Frame {
    left: f32,
    width: f32,
    base: f32,
    top: f32,
}

impl Frame {
    const fn x_at(&self, t: f32) -> f32 {
        t.mul_add(self.width, self.left)
    }
}

const BELL_SAMPLES: u8 = 48;

pub(super) static NORMAL_SHAPE: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
    (0..=BELL_SAMPLES)
        .map(|i| {
            let z = (f32::from(i) / f32::from(BELL_SAMPLES)).mul_add(2.0 * BELL_SPAN, -BELL_SPAN);
            (-(z * z) / 2.0).exp()
        })
        .collect()
});

fn shape_at(shape: &[f32], peak: f32, t: f32) -> f32 {
    let last = shape.len().saturating_sub(1);
    if last == 0 {
        return 0.0;
    }
    let scaled = t.clamp(0.0, 1.0) * last as f32;
    let i = (scaled.floor() as usize).min(last - 1);
    let frac = scaled - i as f32;
    let (Some(&from), Some(&to)) = (shape.get(i), shape.get(i + 1)) else {
        return 0.0;
    };
    (to - from).mul_add(frac, from) / peak
}

pub(super) fn bell(ui: &mut Ui, bell: &Bell<'_>) {
    let width = ui.available_width();
    let frame_width = 2.0f32.mul_add(-space::LG, width).max(BELL_MIN_W);
    let height = BELL_TOP + BELL_H + BELL_ENDS + bell.figures();
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, bell.spoken()));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let frame = Frame {
        left: rect.left() + space::LG,
        width: frame_width,
        base: rect.top() + BELL_TOP + BELL_H,
        top: rect.top(),
    };
    let painter = ui.painter();
    let span = (bell.hi - bell.lo).max(f32::EPSILON);
    let peak = bell
        .shape
        .iter()
        .copied()
        .fold(0.0f32, f32::max)
        .max(f32::EPSILON);
    let height_at = |t: f32| shape_at(bell.shape, peak, t) * (BELL_H - 2.0);
    let mark = ((bell.pos - bell.lo) / span).clamp(0.0, 1.0);
    let tint = colour::EDGE.gamma_multiply(0.45);
    let mut fill = egui::Mesh::default();
    let samples = (0..=BELL_SAMPLES)
        .map(|i| f32::from(i) / f32::from(BELL_SAMPLES))
        .take_while(|t| *t < mark)
        .chain(std::iter::once(mark));
    for t in samples {
        let at = u32::try_from(fill.vertices.len()).unwrap_or(u32::MAX);
        fill.colored_vertex(pos2(frame.x_at(t), frame.base), tint);
        fill.colored_vertex(pos2(frame.x_at(t), frame.base - height_at(t)), tint);
        if at >= 2 {
            fill.add_triangle(at - 2, at - 1, at);
            fill.add_triangle(at - 1, at, at + 1);
        }
    }
    painter.add(fill);
    let curve: Vec<egui::Pos2> = (0..=BELL_SAMPLES)
        .map(|i| {
            let t = f32::from(i) / f32::from(BELL_SAMPLES);
            pos2(frame.x_at(t), frame.base - height_at(t))
        })
        .collect();
    painter.add(egui::Shape::line(curve, (1.0, colour::EDGE)));
    painter.line_segment(
        [
            pos2(frame.left, frame.base),
            pos2(frame.left + frame.width, frame.base),
        ],
        (1.0, colour::LINE),
    );
    painter.line_segment(
        [
            pos2(frame.x_at(0.5), frame.base),
            pos2(frame.x_at(0.5), frame.base + 3.0),
        ],
        (1.0, colour::EDGE),
    );
    painter.line_segment(
        [
            pos2(frame.x_at(mark), frame.base),
            pos2(frame.x_at(mark), frame.base - BELL_H),
        ],
        (1.5, colour::TEXT_STRONG),
    );
    bell_words(painter, bell, &frame, mark);
}

fn bell_words(painter: &egui::Painter, bell: &Bell<'_>, frame: &Frame, mark: f32) {
    if !bell.at_mark.is_empty() {
        let font = Face::Heavy.at(size::BODY);
        let galley = painter.layout_no_wrap(bell.at_mark.to_owned(), font, colour::TEXT_STRONG);
        let half = galley.size().x / 2.0;
        let x = frame
            .x_at(mark)
            .min(frame.left + frame.width - half)
            .max(frame.left + half);
        painter.galley(
            pos2(
                x - half,
                frame.top + (BELL_TOP - galley.size().y).max(0.0) / 2.0,
            ),
            galley,
            colour::TEXT_STRONG,
        );
    }
    let figure = Face::Number.at(size::MICRO);
    painter.text(
        pos2(frame.left, frame.base + 2.0),
        Align2::LEFT_TOP,
        bell.low_figure,
        figure.clone(),
        colour::TEXT_DIM,
    );
    painter.text(
        pos2(frame.left + frame.width, frame.base + 2.0),
        Align2::RIGHT_TOP,
        bell.high_figure,
        figure,
        colour::TEXT_DIM,
    );
    let words = frame.base + 2.0 + bell.figures();
    let ends = Face::Display.at(size::MICRO);
    let _left = caps_text(
        painter,
        pos2(frame.left, words),
        Align2::LEFT_TOP,
        bell.left_word,
        ends.clone(),
        colour::TEXT_FAINT,
    );
    let _right = caps_text(
        painter,
        pos2(frame.left + frame.width, words),
        Align2::RIGHT_TOP,
        bell.right_word,
        ends.clone(),
        colour::TEXT_FAINT,
    );
    if !bell.at_middle.is_empty() {
        painter.text(
            pos2(frame.x_at(0.5), frame.base + 1.0),
            Align2::CENTER_TOP,
            format!("peers {}", bell.at_middle),
            ends,
            colour::TEXT_FAINT,
        );
    }
}
