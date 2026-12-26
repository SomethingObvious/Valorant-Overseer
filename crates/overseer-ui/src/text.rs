//! Labels, names, and notes, set and painted.

use egui::{Color32, FontId};

use super::{colour, size};
use crate::bidi::{from_the_right, in_runs, ordered, reads_from_the_right};
use crate::fonts::needs;

/// A label in caps, tracked with `extra_letter_spacing` so widths, wrapping
/// and hit testing agree with what is drawn.
#[must_use]
pub fn caps(text: &str, font: FontId, tint: Color32) -> egui::text::LayoutJob {
    set(&capitals(text), font, tint)
}

/// Words somebody typed, tracked like a label but in the case they were
/// typed in, since capitals would change what they wrote.
#[must_use]
pub fn typed(text: &str, font: FontId, tint: Color32) -> egui::text::LayoutJob {
    set(text, font, tint)
}

fn set(upper: &str, font: FontId, tint: Color32) -> egui::text::LayoutJob {
    let tracking = tracking_for(font.size);
    let base = egui::TextFormat {
        font_id: font,
        extra_letter_spacing: tracking,
        color: tint,
        ..egui::TextFormat::default()
    };
    let mut job = egui::text::LayoutJob::default();
    for (run, solid) in in_runs(upper, reads_from_the_right(upper)) {
        let format = if solid {
            egui::TextFormat {
                extra_letter_spacing: 0.0,
                ..base.clone()
            }
        } else {
            base.clone()
        };
        job.append(&run, 0.0, format);
    }
    job
}

/// The air between capitals at a size, from 6.5% of it at [`size::MICRO`] to
/// 2% at [`size::HERO`], because small caps need the help and large ones do not.
#[must_use]
pub fn tracking_for(points: f32) -> f32 {
    let t = ((points - size::MICRO) / (size::HERO - size::MICRO)).clamp(0.0, 1.0);
    points * 0.045f32.mul_add(-t, 0.065)
}

/// Whether no face here has the capital of `c`, as with Georgian, and the
/// turned and small letters name generators write with.
#[must_use]
pub fn no_capital(c: char) -> bool {
    const ABSENT: [(u32, u32); 4] = [
        (0x0331, 0x0331),
        (0x1C90, 0x1CBF),
        (0x2C60, 0x2C7F),
        (0xA720, 0xA7FF),
    ];
    c.to_uppercase().any(|up| needs(&ABSENT, up))
}

/// The text in capitals, less the letters whose capitals no face here has.
#[must_use]
pub fn capitals(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if no_capital(c) {
            out.push(c);
        } else {
            out.extend(c.to_uppercase());
        }
    }
    out
}

/// Words somebody typed, wrapped to `width`, each line in the order it's
/// read.
#[must_use]
pub fn prose(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    tint: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    if !text.chars().any(from_the_right) {
        return painter.layout(text.to_owned(), font, tint, width);
    }
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        let rtl = reads_from_the_right(paragraph);
        let fits = |line: &str| {
            let line = ordered(line.trim_end(), rtl);
            painter.layout_no_wrap(line, font.clone(), tint).size().x <= width
        };
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            if fits(&format!("{line}{word}")) {
                line.push_str(word);
                continue;
            }
            if !line.is_empty() {
                lines.push(ordered(line.trim_end(), rtl));
                line.clear();
            }
            // One wider than a whole line is cut where it runs out of room.
            for c in word.chars() {
                if !line.is_empty() && !fits(&format!("{line}{c}")) {
                    lines.push(ordered(line.trim_end(), rtl));
                    line.clear();
                }
                line.push(c);
            }
        }
        lines.push(ordered(line.trim_end(), rtl));
    }
    painter.layout_no_wrap(lines.join("\n"), font, tint)
}

/// How wide [`caps_text`] will set a label, before it is drawn.
#[must_use]
pub fn caps_width(painter: &egui::Painter, text: &str, font: FontId) -> f32 {
    painter
        .layout_job(caps(text, font, colour::TEXT_DIM))
        .size()
        .x
}

/// How wide [`typed_text`] will set some words.
#[must_use]
pub fn typed_width(painter: &egui::Painter, text: &str, font: FontId) -> f32 {
    painter
        .layout_job(typed(text, font, colour::TEXT_DIM))
        .size()
        .x
}

/// Paints a caps label, for call sites that do not need where it landed.
pub fn caps_at(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: &str,
    font: FontId,
    tint: Color32,
) {
    let _drawn = caps_text(painter, pos, anchor, text, font, tint);
}

/// Paints a caps label like [`egui::Painter::text`] and returns where it landed.
#[must_use]
pub fn caps_text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: &str,
    font: FontId,
    tint: Color32,
) -> egui::Rect {
    let galley = painter.layout_job(caps(text, font, tint));
    let rect = anchor.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, tint);
    rect
}

/// Paints words somebody typed like [`caps_text`], in their own case.
#[must_use]
pub fn typed_text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: &str,
    font: FontId,
    tint: Color32,
) -> egui::Rect {
    let galley = painter.layout_job(typed(text, font, tint));
    let rect = anchor.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, tint);
    rect
}

#[cfg(test)]
mod tests {
    use super::{caps, tracking_for};
    use crate::fonts::{Face, cover_now, install_fonts};
    use crate::{colour, size};

    #[test]
    fn a_hangul_name_is_not_spaced_out() {
        let job = caps(
            "gg \u{BE5B}\u{B098}",
            Face::Display.at(size::LABEL),
            colour::TEXT,
        );
        let spacing: Vec<f32> = job
            .sections
            .iter()
            .map(|s| s.format.extra_letter_spacing)
            .collect();
        assert_eq!(
            spacing,
            [tracking_for(size::LABEL), 0.0],
            "one tracked run and one solid one"
        );
    }

    #[test]
    fn a_name_from_the_right_reads_in_order() {
        let set = |text: &str| caps(text, Face::Display.at(size::LABEL), colour::TEXT).text;
        let (first, second) = ("\u{05E9}\u{05DC}", "\u{05D0}\u{05D1}");
        assert_eq!(
            set(&format!("{first} {second}")),
            format!("{second} {first}")
        );
        assert_eq!(
            set(&format!("a {first} 7 {second} b {first}")),
            format!("A {second} 7 {first} B {first}"),
            "the words round them stay put"
        );
        assert_eq!(
            set(&format!("({first}) {second}")),
            format!("{second} ({first})"),
            "the brackets stay round their word"
        );
        assert_eq!(set(&format!("{first} 7")), format!("7 {first}"));
        assert_eq!(set(&format!("{first}\u{2026}")), format!("\u{2026}{first}"));
        assert_eq!(
            set(&format!("a ({first}) {second} 7")),
            format!("A ({first}) 7 {second}")
        );
        assert_eq!(set("a (b) 7"), "A (B) 7");
    }

    /// What a galley shows from left to right.
    fn seen(galley: &egui::Galley) -> String {
        let mut glyphs: Vec<(f32, char)> = galley
            .rows
            .iter()
            .flat_map(|row| row.glyphs.iter())
            .filter(|glyph| glyph.advance_width > 0.0)
            .map(|glyph| (glyph.pos.x, glyph.chr))
            .collect();
        glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
        glyphs.into_iter().map(|(_, c)| c).collect()
    }

    fn painted(mut draw: impl FnMut(&egui::Painter)) {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        for frame in 0..4 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                if frame == 0 {
                    cover_now(ui.ctx(), "\u{05E9}\u{0661}\u{06F1}");
                } else if frame == 3 {
                    draw(ui.painter());
                }
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn a_number_in_arabic_digits_reads_forward() {
        painted(|painter| {
            let font = Face::Body.at(size::BODY);
            for number in [
                "\u{0661}\u{0662}",
                "\u{0661}\u{0662}.\u{0665}",
                "\u{06F2}:\u{06F1}",
                "\u{0661}\u{066B}\u{0665}",
                "\u{0661}/\u{0662}/\u{0663}\u{0664}",
            ] {
                let job = super::typed(number, font.clone(), colour::TEXT);
                assert_eq!(seen(&painter.layout_job(job)), number);
                let line = super::prose(painter, number, font.clone(), colour::TEXT, 400.0);
                assert_eq!(seen(&line), number);
            }
        });
        let haven = "Haven \u{0661}.\u{0665}";
        assert_eq!(crate::bidi::in_order(haven), haven);
    }

    #[test]
    fn a_wrapped_note_keeps_every_letter_once() {
        let word = "\u{05E9}\u{05DC}\u{05D5}\u{05DD}";
        painted(|painter| {
            let font = Face::Body.at(size::BODY);
            let set = |text: &str, width: f32| {
                super::prose(painter, text, font.clone(), colour::TEXT, width)
            };
            let one = set(word, 400.0);
            assert_eq!(one.job.text, word);
            assert_eq!(seen(&one), word.chars().rev().collect::<String>());
            let wide = one.size().x * 2.5;
            let four = set(&format!("{word} ab {word} {word}\n{word}"), wide);
            let letters = four.job.text.chars().filter(|c| !c.is_whitespace());
            assert_eq!(letters.count(), 18, "{}", four.job.text);
            assert!(four.size().x <= wide);
            assert!(four.job.text.ends_with(&format!("\n{word}")));
            let mixed = set(&format!("{word} {word} {word} ab"), wide);
            assert_eq!(mixed.job.text, format!("{word} {word}\nab {word}"));
            // Two letters a line, the first two on top.
            let narrow = set(word, one.size().x * 0.7);
            let cut: String = narrow.job.text.split('\n').collect();
            assert_eq!(cut, word);
            assert!(narrow.rows.len() > 1 && narrow.size().x <= one.size().x * 0.7);
        });
    }

    #[test]
    fn only_letters_with_a_capital_to_draw_are_raised() {
        let set = |text: &str| caps(text, Face::Display.at(size::LABEL), colour::TEXT).text;
        assert_eq!(
            set("gr\u{00FC}\u{00DF}e \u{0436}\u{0443}\u{043A}"),
            "GR\u{00DC}SSE \u{0416}\u{0423}\u{041A}"
        );
        let as_typed = "\u{0250}\u{026A}\u{10E5}\u{10D0}";
        assert_eq!(set(as_typed), as_typed, "letters with no capital to draw");
    }

    #[test]
    fn no_air_follows_the_last_letter() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = Face::Display.at(size::HERO);
            let plain = ui
                .painter()
                .layout_no_wrap("H".to_owned(), font.clone(), colour::TEXT);
            let label = super::caps_width(ui.painter(), "H", font);
            assert!((plain.size().x - label).abs() < 0.01, "{label}");
        });
        output.textures_delta.clear();
    }
}
