//! The six faces, and the Windows ones behind them for scripts they lack.

use egui::{FontFamily, FontId};

/// The six faces, by the job each one does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// Barlow Condensed Bold, for names, labels and headings set in caps.
    Display,
    /// Barlow Condensed at extra bold italic, for the numerals, team titles,
    /// score and map.
    Heavy,
    /// Barlow Condensed at semibold. Secondary numbers and the quieter labels.
    Number,
    /// Bahnschrift, or Inter on a PC without it, for sentences, the only text
    /// here read word by word.
    Body,
    /// Bahnschrift Bold, or Inter Bold on a PC without it, for sentences that
    /// carry emphasis, such as save status notices.
    Bold,
    /// Anybody at black italic, a little narrow, the website's display face,
    /// for the enemy's plate.
    Cut,
}

impl Face {
    const fn key(self) -> &'static str {
        match self {
            Self::Display => "overseer-display",
            Self::Heavy => "overseer-heavy",
            Self::Number => "overseer-number",
            Self::Body => "overseer-body",
            Self::Bold => "overseer-bold",
            Self::Cut => "overseer-cut",
        }
    }

    /// This face at a size.
    #[must_use]
    pub fn at(self, points: f32) -> FontId {
        FontId::new(points, FontFamily::Name(self.key().into()))
    }

    fn tweak(self) -> egui::FontTweak {
        match self {
            Self::Display | Self::Heavy | Self::Number | Self::Cut => egui::FontTweak {
                y_offset_factor: 0.02,
                ..egui::FontTweak::default()
            },
            Self::Body | Self::Bold => {
                let mut coords = egui::epaint::text::VariationCoords::default();
                coords.push(*b"wght", if self == Self::Bold { 700.0 } else { 440.0 });
                coords.push(*b"opsz", 16.0);
                egui::FontTweak {
                    coords,
                    ..egui::FontTweak::default()
                }
            }
        }
    }
}

const SENTENCES: &str = "overseer-sentences";
const SENTENCES_BOLD: &str = "overseer-sentences-bold";

/// Bahnschrift, the DIN that comes with Windows, whose licence keeps it out of
/// the binary.
fn sentences(bytes: Vec<u8>, weight: f32) -> egui::FontData {
    let mut coords = egui::epaint::text::VariationCoords::default();
    coords.push(*b"wght", weight);
    egui::FontData::from_owned(bytes).tweak(egui::FontTweak {
        coords,
        // As tall as Inter and on the same line, so either fits a layout.
        scale: 1.077,
        // egui rounds each letter to a pixel by itself, so a shift that
        // comes to half of one at some size leaves the letters uneven.
        y_offset_factor: 0.15,
        ..egui::FontTweak::default()
    })
}

fn system_font(file: &str) -> Option<Vec<u8>> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    std::fs::read(std::path::Path::new(&root).join("Fonts").join(file)).ok()
}

const INTER: &[u8] = include_bytes!("../assets/Inter[opsz,wght].ttf");

const FACES: [(Face, &[u8]); 6] = [
    (
        Face::Display,
        include_bytes!("../assets/BarlowCondensed-Bold.ttf"),
    ),
    (
        Face::Heavy,
        include_bytes!("../assets/BarlowCondensed-ExtraBoldItalic.ttf"),
    ),
    (
        Face::Number,
        include_bytes!("../assets/BarlowCondensed-SemiBold.ttf"),
    ),
    (Face::Body, INTER),
    (Face::Bold, INTER),
    // Cut from the site's variable Anybody at weight 900 and width 90 with
    // fontTools' instancer, since egui reads one static TrueType file.
    (
        Face::Cut,
        include_bytes!("../assets/Anybody-BlackItalic.ttf"),
    ),
];

/// Registers the six faces and their fallbacks.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Barlow has no Cyrillic, and egui's own face looks like a caption beside
    // Barlow Bold, so Inter at 700 goes behind it first.
    let mut bold = egui::epaint::text::VariationCoords::default();
    bold.push(*b"wght", 700.0);
    bold.push(*b"opsz", 16.0);
    fonts.font_data.insert(
        BOLD_FALLBACK.to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(INTER).tweak(egui::FontTweak {
            coords: bold,
            ..egui::FontTweak::default()
        })),
    );
    let bahnschrift = system_font("bahnschrift.ttf");
    for (face, bytes) in FACES {
        let key = face.key().to_owned();
        fonts.font_data.insert(
            key.clone(),
            std::sync::Arc::new(egui::FontData::from_static(bytes).tweak(face.tweak())),
        );
        // Inter behind the caps faces, then egui's bundled font, so a glyph
        // the face lacks still draws instead of becoming a box.
        let mut chain = vec![key.clone()];
        match face {
            Face::Body | Face::Bold => {
                if let Some(raw) = bahnschrift.as_ref() {
                    let (name, weight) = if face == Face::Bold {
                        (SENTENCES_BOLD, 700.0)
                    } else {
                        (SENTENCES, 420.0)
                    };
                    fonts.font_data.insert(
                        name.to_owned(),
                        std::sync::Arc::new(sentences(raw.clone(), weight)),
                    );
                    chain.insert(0, name.to_owned());
                }
            }
            Face::Display | Face::Heavy | Face::Number | Face::Cut => {
                chain.push(BOLD_FALLBACK.to_owned());
            }
        }
        chain.extend(
            fonts
                .families
                .get(&FontFamily::Proportional)
                .cloned()
                .unwrap_or_default(),
        );
        fonts.families.insert(FontFamily::Name(key.into()), chain);
    }
    ctx.set_fonts(fonts);
}

const BOLD_FALLBACK: &str = "overseer-bold-fallback";

/// Windows' own bold faces, and the code points each is asked for.
// They are read from its font folder because bundling them would add fifty
// megabytes to the binary. A Riot ID can hold a letter of any script, so every
// script Windows ships a face for is here.
const SCRIPTS: [Script; 21] = [
    (
        "malgunbd.ttf",
        0,
        &[
            (0x1100, 0x11FF),
            (0x3130, 0x318F),
            (0xA960, 0xA97F),
            (0xAC00, 0xD7FF),
            (0xFFA0, 0xFFDC),
        ],
    ),
    (
        "YuGothB.ttc",
        0,
        &[
            (0x3000, 0x30FF),
            (0x31F0, 0x31FF),
            (0xFF00, 0xFF9F),
            (0xFFE0, 0xFFEF),
        ],
    ),
    (
        "msyhbd.ttc",
        0,
        &[
            (0x2E80, 0x2FDF),
            (0x3100, 0x312F),
            (0x31A0, 0x31EF),
            (0x3200, 0x4DBF),
            (0x4E00, 0x9FFF),
            (0xF900, 0xFAFF),
        ],
    ),
    ("simsunb.ttf", 0, &[(0x2_0000, 0x2_A6DF)]),
    ("SimsunExtG.ttf", 0, &[(0x2_A700, 0x3_134F)]),
    (
        "LeelawUI.ttf",
        0,
        &[(0x0E00, 0x0EFF), (0x1780, 0x17FF), (0x19E0, 0x19FF)],
    ),
    (
        "mmrtextb.ttf",
        0,
        &[(0x1000, 0x109F), (0xA9E0, 0xA9FF), (0xAA60, 0xAA7F)],
    ),
    (
        "ebrimabd.ttf",
        0,
        &[
            (0x07C0, 0x07FF),
            (0x1200, 0x139F),
            (0x2D30, 0x2DDF),
            (0xA500, 0xA63F),
            (0xAB00, 0xAB2F),
        ],
    ),
    ("himalaya.ttf", 0, &[(0x0F00, 0x0FFF)]),
    ("monbaiti.ttf", 0, &[(0x1800, 0x18AF)]),
    ("msyi.ttf", 0, &[(0xA000, 0xA4CF)]),
    (
        "segoeuib.ttf",
        0,
        &[
            (0x0255, 0x0255),
            (0x027C, 0x027D),
            (0x0285, 0x0285),
            (0x0291, 0x0291),
            (0x02A5, 0x02A5),
            (0x0370, 0x0373),
            (0x0377, 0x0377),
            (0x03D8, 0x03E1),
            (0x047A, 0x047F),
            (0x0500, 0x08FF),
            (0x10A0, 0x10FF),
            (0x1D00, 0x1DBF),
            (0x2C60, 0x2C7F),
            (0xA640, 0xA69F),
            (0xA720, 0xA7FF),
            (0xAB30, 0xAB6F),
            (0xFB00, 0xFDFC),
            (0xFE70, 0xFEFF),
        ],
    ),
    ("Nirmala.ttc", 1, &[(0x0900, 0x0DFF)]),
    // What Windows 10 and the first Windows 11 have in place of the .ttc.
    ("NirmalaB.ttf", 0, &[(0x0900, 0x0DFF)]),
    ("gadugib.ttf", 0, &[(0x13A0, 0x167F), (0xAB70, 0xABBF)]),
    (
        "seguisym.ttf",
        0,
        &[
            (0x2100, 0x2BFF),
            (0x1_0400, 0x1_044F),
            (0x1_D400, 0x1_D7FF),
            (0x1_F000, 0x1_F2FF),
        ],
    ),
    (
        "seguihis.ttf",
        0,
        &[
            (0x03E2, 0x03EF),
            (0x1680, 0x16FF),
            (0x2C00, 0x2C5F),
            (0x2C80, 0x2CFF),
            (0x1_0280, 0x1_03FF),
            (0x1_0800, 0x1_0CFF),
            (0x1_2000, 0x1_342F),
        ],
    ),
    ("javatext.ttf", 0, &[(0xA980, 0xA9DF)]),
    ("taile.ttf", 0, &[(0x1950, 0x197F)]),
    ("ntailu.ttf", 0, &[(0x1980, 0x19DF)]),
    ("phagspa.ttf", 0, &[(0xA840, 0xA87F)]),
];

type Script = (&'static str, u32, &'static [(u32, u32)]);

pub(super) fn needs(ranges: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&c))
}

pub(super) fn unspaced(c: char) -> bool {
    SCRIPTS.iter().any(|(_, _, ranges)| needs(ranges, c))
}

/// Loads the system face for any script in `text` that has none yet, on its
/// own thread because the files are tens of megabytes.
pub fn cover(ctx: &egui::Context, text: &str) {
    for (file, index) in wanted(ctx, text) {
        let ctx = ctx.clone();
        let _loading = std::thread::Builder::new()
            .name("overseer-font".to_owned())
            .spawn(move || {
                if add_system_font(&ctx, file, index) {
                    ctx.request_repaint();
                }
            });
    }
}

/// [`cover`], on this thread, for a test that has to see the result.
pub fn cover_now(ctx: &egui::Context, text: &str) {
    for (file, index) in wanted(ctx, text) {
        let _added = add_system_font(ctx, file, index);
    }
}

fn wanted(ctx: &egui::Context, text: &str) -> Vec<(&'static str, u32)> {
    let asked = egui::Id::new("overseer-scripts");
    let mut out = Vec::new();
    for (file, index, ranges) in SCRIPTS {
        if !text.chars().any(|c| needs(ranges, c)) {
            continue;
        }
        let key = asked.with(file);
        if ctx.data(|d| d.get_temp::<bool>(key)).unwrap_or(false) {
            continue;
        }
        ctx.data_mut(|d| d.insert_temp(key, true));
        out.push((file, index));
    }
    out
}

/// Reads a face from Windows' font folder and puts it at the back of every
/// family. False when the file is not there, which leaves the boxes.
fn add_system_font(ctx: &egui::Context, file: &str, index: u32) -> bool {
    let Some(bytes) = system_font(file) else {
        return false;
    };
    let mut data = egui::FontData::from_owned(bytes);
    data.index = index;
    let families = [
        Face::Display,
        Face::Heavy,
        Face::Number,
        Face::Body,
        Face::Bold,
    ]
    .iter()
    .map(|face| FontFamily::Name(face.key().into()))
    .chain([FontFamily::Proportional, FontFamily::Monospace])
    .map(|family| egui::epaint::text::InsertFontFamily {
        family,
        priority: egui::epaint::text::FontPriority::Lowest,
    })
    .collect();
    ctx.add_font(egui::epaint::text::FontInsert::new(file, data, families));
    true
}

#[cfg(test)]
mod tests {
    use super::{Face, cover_now, install_fonts};
    use crate::{colour, size};

    #[test]
    fn every_face_is_bound() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let ctx = ui.ctx();
            for face in [
                Face::Display,
                Face::Heavy,
                Face::Number,
                Face::Body,
                Face::Bold,
                Face::Cut,
            ] {
                let galley = ctx.fonts_mut(|fonts| {
                    fonts.layout_no_wrap("W".to_owned(), face.at(size::BODY), colour::TEXT)
                });
                assert!(galley.size().x > 0.0, "{face:?} laid out nothing");
            }
        });
        // Nothing uploads the font atlas this frame made, and egui panics if
        // it is dropped without being cleared.
        output.textures_delta.clear();
    }

    #[test]
    fn flat_letters_stand_on_one_baseline() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut bent = Vec::new();
        for quarters in 4..=12u8 {
            ctx.set_pixels_per_point(f32::from(quarters) / 4.0);
            for _settling in 0..2 {
                ctx.run_ui(egui::RawInput::default(), |_| {})
                    .textures_delta
                    .clear();
            }
            let scale = ctx.pixels_per_point();
            for points in [
                size::MICRO,
                size::LABEL,
                size::LABEL + 1.0,
                size::BODY + 1.0,
                size::BODY,
                size::TITLE,
            ] {
                for face in [Face::Display, Face::Number, Face::Body, Face::Bold] {
                    let galley = ctx.fonts_mut(|fonts| {
                        fonts.layout_no_wrap("AHnifrhkmx".to_owned(), face.at(points), colour::TEXT)
                    });
                    let bottoms: std::collections::BTreeSet<String> = galley
                        .rows
                        .iter()
                        .flat_map(|row| &row.glyphs)
                        .map(|g| {
                            let top = (g.pos.y + g.uv_rect.offset.y) * scale;
                            format!("{:.0}", g.uv_rect.size.y.mul_add(scale, top.round()))
                        })
                        .collect();
                    if bottoms.len() != 1 {
                        bent.push(format!("{face:?} {points} at {scale}: {bottoms:?}"));
                    }
                }
            }
        }
        assert!(bent.is_empty(), "{bent:#?}");
    }

    #[test]
    fn strange_names_have_glyphs() {
        let names = [
            "\u{0642}\u{0646}\u{0627}\u{0635}",
            "\u{05E9}\u{05DC}\u{05D5}\u{05DD}",
            "\u{0930}\u{093E}\u{091C}\u{093E}",
            "\u{09AC}\u{09BE}\u{0982}\u{09B2}\u{09BE}",
            "\u{0B95}\u{0BB2}\u{0BCD}",
            "\u{0531}\u{0580}\u{0574}",
            "\u{10E5}\u{10D0}\u{10E0}\u{10D7}",
            "\u{0E2A}\u{0E27}\u{0E31}\u{0E2A}",
            "\u{3086}\u{304D}\u{30C4}\u{FF92}",
            "\u{BE5B}\u{B098}",
            "\u{4E42}\u{5F61}",
            "Nguy\u{1EC5}n \u{03A9}\u{03BC}\u{03AD}\u{03B3}\u{03B1} \u{0416}\u{0443}\u{043A}",
            "\u{1D4DA}\u{1D4F2}\u{1D4F7}\u{1D4F0}",
            "\u{1D0B}\u{026A}\u{0274}\u{0262}\u{1D4F}\u{A731}",
            "\u{FF2B}\u{FF29}\u{FF2E}\u{FF27}",
            "\u{2020}\u{029A}\u{029E}\u{00D8}",
            "\u{13B7}\u{13A1}\u{13D2}",
            "\u{6DDA}\u{6C34}\u{6D41}\u{904E}\u{751F}\u{547D}",
            "\u{FF33}\u{FF41}\u{FF47}\u{FF45}",
            "\u{3010}\u{738B}\u{3011}",
            "\u{0EA5}\u{0EB2}\u{0EA7}",
            "\u{1781}\u{17D2}\u{1798}\u{17C2}\u{179A}",
            "\u{1019}\u{103C}\u{1014}\u{103A}\u{1019}\u{102C}",
            "\u{12A0}\u{121B}\u{122D}\u{129B}",
            "\u{0F56}\u{0F7C}\u{0F51}",
            "\u{182E}\u{1823}\u{1829}",
            "\u{A188}\u{A320}",
            "\u{20B9F}\u{2A6A5}",
            "\u{2B820}\u{30000}",
            "\u{16A0}\u{16D2}\u{16B1}",
            "\u{2C95}\u{2C89}\u{03E3}",
            "\u{210D}\u{1D556}\u{2115}",
            "\u{A9C1}\u{A9C2}",
            "\u{0255}\u{027D}\u{0285}\u{0291}\u{02A5}",
            "\u{0371}\u{0377}\u{03D9}\u{03DF}\u{03E1}",
            "\u{047B}\u{047F}\u{0501}\u{052F}\u{A641}\u{A69B}",
        ];
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut missing = Vec::new();
        for frame in 0..4 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                if frame == 1 {
                    // Each name has to bring its own face in, so a character
                    // the bundled faces lack must name one by itself.
                    for c in names.concat().chars() {
                        if !super::unspaced(c)
                            && !ui
                                .ctx()
                                .fonts_mut(|f| f.has_glyph(&Face::Body.at(size::BODY), c))
                        {
                            missing.push(format!("no face asked for U+{:04X}", u32::from(c)));
                        }
                    }
                    cover_now(ui.ctx(), &names.concat());
                }
                if frame < 3 {
                    return;
                }
                for face in [Face::Display, Face::Body, Face::Bold] {
                    for c in names.concat().chars() {
                        if !ui.ctx().fonts_mut(|f| f.has_glyph(&face.at(size::BODY), c)) {
                            missing.push(format!("{face:?} U+{:04X}", u32::from(c)));
                        }
                    }
                }
            });
            output.textures_delta.clear();
        }
        assert!(missing.is_empty(), "{missing:?}");
    }
}
