//! The design system, with one set of values for the window and the
//! installer, so two panels do not end up eight and eleven points apart.

use egui::{Color32, FontFamily, FontId, Stroke, Style, TextStyle, Visuals};

pub mod art;
mod art_assets;
pub mod chrome;

/// Type sizes in points, whole because a 13.5 point body rasterises as a
/// blurrier 13.
pub mod size {
    /// The score, and nothing else is ever this big.
    pub const HERO: f32 = 30.0;
    /// A screen's own title, and the subject of the panel.
    pub const DISPLAY: f32 = 20.0;
    /// A section's subject: a team, a heading with weight behind it.
    pub const TITLE: f32 = 15.0;
    /// Everything that is read rather than scanned.
    pub const BODY: f32 = 13.0;
    /// Column headings and section labels. Caps, letterspaced.
    pub const LABEL: f32 = 11.0;
    /// Footnotes and counters that only matter when looked for.
    pub const MICRO: f32 = 10.0;
}

/// A four point grid, since values off it do not line up with each other.
pub mod space {
    /// Between two things that belong to each other.
    pub const SM: f32 = 4.0;
    /// The default gap, and the gutter between columns.
    pub const MD: f32 = 8.0;
    /// A panel's inner padding.
    pub const LG: f32 = 12.0;
    /// Between two blocks that are not related.
    pub const XL: f32 = 16.0;
    /// Around something that wants to be alone.
    pub const XXL: f32 = 24.0;
    /// One player: body type doubled and rounded onto the grid.
    pub const ROW: f32 = 28.0;
    /// One player, on a window too narrow to spend the extra four points.
    pub const ROW_TIGHT: f32 = 24.0;
}

/// How long things take, in seconds, after Riot's own interfaces: mostly 150
/// to 250 ms, 700 for a bar that measures something, and nothing bounces.
pub mod motion {
    /// A hover tint.
    pub const INSTANT: f32 = 0.15;
    /// A selection moving, a value changing, a colour swapping.
    pub const QUICK: f32 = 0.20;
    /// A bar filling, slow enough that its length reads as a number.
    pub const MEASURE: f32 = 0.70;

    /// Every duration in the efficient tier, where nothing animates.
    pub const EFFICIENT: f32 = 0.0;

    /// Something that has just loaded coming in.
    pub const ENTER: f32 = 0.32;
    /// How far below its place it starts, in points.
    pub const RISE: f32 = 10.0;
    /// The most a list waits before its last row comes in, however long the
    /// list, so a long one doesn't trickle.
    pub const STAGGER_MOST: f32 = 0.25;

    /// How long to wait for a clock on screen that turns over in `gap` seconds.
    ///
    /// Never under half a second, since egui takes a wait shorter than a
    /// frame as a repaint now, and a frame drawn in software can take a
    /// quarter second.
    #[must_use]
    pub fn turn_over(gap: f64) -> std::time::Duration {
        std::time::Duration::from_secs_f64(gap.max(0.5))
    }

    /// The one easing curve, decelerating, because easing in at both ends
    /// reads as a slideshow.
    #[must_use]
    pub fn eased(t: f32) -> f32 {
        egui::emath::easing::cubic_out(t.clamp(0.0, 1.0))
    }

    fn still_key() -> egui::Id {
        egui::Id::new("motion-still")
    }

    /// Says whether this frame is in the efficient tier, where nothing comes
    /// in and everything is just there. Until something says otherwise it is,
    /// so a picture of a screen is never caught halfway.
    pub fn set_still(ctx: &egui::Context, still: bool) {
        ctx.data_mut(|store| store.insert_temp(still_key(), still));
    }

    /// Whether this frame is in the efficient tier, where nothing moves.
    #[must_use]
    pub fn is_still(ctx: &egui::Context) -> bool {
        ctx.data(|store| store.get_temp::<bool>(still_key()).unwrap_or(true))
    }

    /// How long a change `seconds` long takes this frame, which is no time
    /// at all in the efficient tier.
    #[must_use]
    pub fn lasting(ctx: &egui::Context, seconds: f32) -> f32 {
        if is_still(ctx) { 0.0 } else { seconds }
    }

    /// How far `id` has come in, eased from 0 to 1, starting `delay` seconds
    /// after the first frame it was drawn. One that stops being drawn starts
    /// over when it comes back.
    #[must_use]
    pub fn enter(ctx: &egui::Context, id: egui::Id, delay: f32) -> f32 {
        if is_still(ctx) {
            return 1.0;
        }
        let now = ctx.input(|i| i.time);
        let pass = ctx.cumulative_pass_nr();
        let key = id.with("motion-enter");
        let since = ctx.data_mut(|store| {
            let seen = store.get_temp_mut_or_insert_with(key, || (now, pass));
            // Two passes of slack, since egui sometimes runs a frame twice.
            if seen.1.saturating_add(2) < pass {
                *seen = (now, pass);
            }
            seen.1 = pass;
            seen.0
        });
        let t = (((now - since) as f32 - delay) / ENTER).clamp(0.0, 1.0);
        if t < 1.0 {
            ctx.request_repaint();
        }
        eased(t)
    }

    /// The wait before the `index`th row of `count` comes in, spread so the
    /// last waits [`STAGGER_MOST`] at most.
    #[must_use]
    pub fn stagger(index: usize, count: usize) -> f32 {
        let step = (STAGGER_MOST / count.max(1) as f32).min(0.04);
        index as f32 * step
    }

    /// Draws `add` coming in: faded and a little below its place on the
    /// frames after `id` is first drawn, then just as it is.
    pub fn arrive<R>(
        ui: &mut egui::Ui,
        id: egui::Id,
        delay: f32,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let t = enter(ui.ctx(), id, delay);
        // Always in a scope, even once it has arrived, so the ids of what is
        // inside stay the same and a nested arrival doesn't play twice.
        ui.scope(|ui| {
            if t < 1.0 {
                ui.multiply_opacity(t);
                ui.add_space(RISE * (1.0 - t));
            }
            add(ui)
        })
        .inner
    }
}

/// Colour by the job it does.
pub mod colour {
    use egui::Color32;

    /// Below the ground: shadows, input wells, and dark ink on a pale fill.
    pub const VOID: Color32 = Color32::from_rgb(0x05, 0x06, 0x08);
    /// The ground, a neutral near black, because a broadcast is printed on
    /// black and not on the game's menu slate.
    pub const BG: Color32 = Color32::from_rgb(0x0A, 0x0B, 0x0E);
    /// A slab sitting on the ground: a row, a card, a plate.
    pub const BG_RAISED: Color32 = Color32::from_rgb(0x15, 0x17, 0x1C);
    /// A slab on a slab: a chip, an input, the panel's inner cards.
    pub const BG_INSET: Color32 = Color32::from_rgb(0x1D, 0x20, 0x27);
    /// A slab under the pointer.
    pub const BG_HOVER: Color32 = Color32::from_rgb(0x1C, 0x1F, 0x26);
    /// The slab you chose.
    pub const BG_SELECTED: Color32 = Color32::from_rgb(0x25, 0x29, 0x33);
    /// A rule, where a rule is really needed.
    pub const LINE: Color32 = Color32::from_rgb(0x2A, 0x2E, 0x36);

    /// Names and numerals: the broadcast's cream. 15.6:1 on a slab.
    pub const TEXT_STRONG: Color32 = Color32::from_rgb(0xF2, 0xEF, 0xE8);
    /// A value. 11.3:1 on a slab.
    pub const TEXT: Color32 = Color32::from_rgb(0xC9, 0xCE, 0xD6);
    /// Secondary text. 6.9:1 on a slab.
    pub const TEXT_DIM: Color32 = Color32::from_rgb(0x9A, 0xA1, 0xAB);
    /// A label. 5.7:1 on a slab, past the 4.5:1 that small text needs.
    pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x8B, 0x92, 0x9C);
    /// The words in an empty text box. A step under a label, but still 4.6:1
    /// in the box's well, since a hint nobody can read is no hint.
    pub const HINT: Color32 = Color32::from_rgb(0x73, 0x7A, 0x85);
    /// The edge of something you can click or type in, 3:1 on an inset slab,
    /// so an empty box still shows where it is.
    pub const EDGE: Color32 = Color32::from_rgb(0x64, 0x6B, 0x75);
    /// Your team.
    pub const ALLY: Color32 = Color32::from_rgb(0x18, 0xE5, 0xA7);
    /// The other team. The one colour that owns a whole slab.
    pub const ENEMY: Color32 = Color32::from_rgb(0xFF, 0x46, 0x55);
    /// You, in cream rather than a team colour, because in game your own row
    /// is the light one.
    pub const YOU: Color32 = TEXT_STRONG;
    /// Good for you: your own rating going up, a match you won.
    pub const GOOD: Color32 = ALLY;
    /// A measurement rather than an outcome.
    pub const INFO: Color32 = Color32::from_rgb(0x9A, 0xDE, 0xFF);
    /// Worth a look. Amber, because red already means the enemy.
    pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xC8, 0x45);
    /// Bad for you.
    pub const BAD: Color32 = Color32::from_rgb(0xFF, 0x80, 0x88);

    /// The other team's parties, cyan then blue. Each side has its own pair so
    /// a duo on each team never reads as the same duo.
    pub const PARTY_THEIRS: [Color32; 2] = [
        Color32::from_rgb(0x5C, 0xE1, 0xE6),
        Color32::from_rgb(0x7A, 0xA2, 0xFF),
    ];

    /// Your team's parties: violet, then pink.
    pub const PARTY_OURS: [Color32; 2] = [
        Color32::from_rgb(0xC5, 0x8B, 0xFF),
        Color32::from_rgb(0xF2, 0x8D, 0xD5),
    ];

    /// An enemy's number as a threat, from neutral at 0 through amber to red
    /// at 1, since a good number on their side is bad news on yours.
    #[must_use]
    pub fn threat(t: f32) -> Color32 {
        let t = t.clamp(0.0, 1.0);
        if t < 0.5 {
            super::shape::blend(TEXT, WARN, t * 2.0)
        } else {
            super::shape::blend(WARN, ENEMY, (t - 0.5) * 2.0)
        }
    }

    /// The same idea for your own side: neutral up to your team's green.
    #[must_use]
    pub fn strength(t: f32) -> Color32 {
        super::shape::blend(TEXT, ALLY, t.clamp(0.0, 1.0))
    }
}

/// One colour per rank group, byte for byte the `color` of each tier in
/// `valorant-api.com/v1/competitivetiers`, so a badge here matches the game's.
const RANKS: [Color32; 10] = [
    Color32::from_rgb(0x4A, 0x4A, 0x4A),
    Color32::from_rgb(0x86, 0x89, 0x86),
    Color32::from_rgb(0xA5, 0x85, 0x5D),
    Color32::from_rgb(0xBB, 0xC2, 0xC2),
    Color32::from_rgb(0xEC, 0xCF, 0x56),
    Color32::from_rgb(0x59, 0xA9, 0xB6),
    Color32::from_rgb(0xB4, 0x89, 0xC4),
    Color32::from_rgb(0x6A, 0xE2, 0xAF),
    Color32::from_rgb(0xBB, 0x3D, 0x65),
    Color32::from_rgb(0xFF, 0xFF, 0xAA),
];

/// The colour for a rank tier. Tier 0 to 2 is unranked, then three per group.
#[must_use]
pub fn rank(tier: Option<u32>) -> Color32 {
    match tier {
        // 12, 13 and 14 are all Gold.
        Some(t) if t >= 3 => *RANKS
            .get(t.div_euclid(3) as usize)
            .or_else(|| RANKS.last())
            .unwrap_or(&colour::TEXT),
        _ => colour::TEXT_FAINT,
    }
}

/// What Riot calls the group a tier belongs to, in lowercase.
#[must_use]
pub fn rank_group(tier: u32) -> &'static str {
    const NAMES: [&str; 10] = [
        "unranked",
        "iron",
        "bronze",
        "silver",
        "gold",
        "platinum",
        "diamond",
        "ascendant",
        "immortal",
        "radiant",
    ];
    NAMES
        .get(tier.div_euclid(3) as usize)
        .or_else(|| NAMES.last())
        .unwrap_or(&"unranked")
}

/// The shapes the interface is allowed to make, most of them built on the
/// game's own 45 degree cut corner.
pub mod shape {
    use egui::{Color32, Pos2, Rect, Shape, Stroke, pos2};

    /// A rectangle with its top left and bottom right corners cut, since all
    /// four would read as an octagon.
    #[must_use]
    pub fn cut_corners(rect: Rect, cut: f32) -> Vec<Pos2> {
        let cut = cut.min(rect.width() * 0.5).min(rect.height() * 0.5);
        vec![
            pos2(rect.left() + cut, rect.top()),
            pos2(rect.right(), rect.top()),
            pos2(rect.right(), rect.bottom() - cut),
            pos2(rect.right() - cut, rect.bottom()),
            pos2(rect.left(), rect.bottom()),
            pos2(rect.left(), rect.top() + cut),
        ]
    }

    /// Fills a chamfered rectangle.
    pub fn cut_filled(rect: Rect, cut: f32, fill: Color32) -> Shape {
        Shape::convex_polygon(cut_corners(rect, cut), fill, Stroke::NONE)
    }

    /// Mixes two premultiplied colours, so a fade out has to end at
    /// [`Color32::TRANSPARENT`] and not the same colour with no alpha.
    #[must_use]
    pub fn blend(from: Color32, to: Color32, t: f32) -> Color32 {
        let mix = |a: u8, b: u8| (f32::from(b) - f32::from(a)).mul_add(t, f32::from(a)) as u8;
        Color32::from_rgba_premultiplied(
            mix(from.r(), to.r()),
            mix(from.g(), to.g()),
            mix(from.b(), to.b()),
            mix(from.a(), to.a()),
        )
    }

    /// Dark or light ink for text on `fill`, by Rec. 601 luma, since agent
    /// colours run from near black to pale yellow.
    #[must_use]
    pub fn ink_on(fill: Color32) -> Color32 {
        let luma = 0.299f32.mul_add(
            f32::from(fill.r()),
            0.587f32.mul_add(f32::from(fill.g()), 0.114 * f32::from(fill.b())),
        );
        if luma > 140.0 {
            super::colour::VOID
        } else {
            super::colour::TEXT_STRONG
        }
    }

    /// One result, as a block of colour lit from the top. It is too small for
    /// a hairline, so the light is the gradient itself.
    pub fn pip(rect: Rect, tint: Color32) -> Shape {
        Shape::gradient_rect(
            rect,
            egui::Direction::TopDown,
            [
                blend(tint, super::colour::TEXT_STRONG, 0.28),
                tint.gamma_multiply(0.78),
            ],
        )
    }
}

/// The app saying something, as a washed band in `tint` indented by the
/// screen's own `gutter`.
pub fn say(ui: &mut egui::Ui, gutter: f32, tint: Color32, message: &str) {
    let (rect, _response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), space::ROW),
        egui::Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().clone();
    let band = egui::Rect::from_min_max(
        egui::pos2(rect.left() + gutter, rect.top()),
        egui::pos2(rect.right() - gutter, rect.bottom() - space::SM),
    );
    painter.add(shape::cut_filled(band, 4.0, tint.gamma_multiply(0.10)));
    painter.text(
        egui::pos2(band.left() + space::LG, band.center().y),
        egui::Align2::LEFT_CENTER,
        message,
        Face::Body.at(size::MICRO),
        tint,
    );
}

/// A row that can be switched on, true when clicked.
pub fn choice(
    ui: &mut egui::Ui,
    name: &str,
    about: &str,
    on: bool,
    one_of: bool,
    still: bool,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_CHOICE),
        egui::Sense::click(),
    );
    let kind = if one_of {
        egui::WidgetType::RadioButton
    } else {
        egui::WidgetType::Checkbox
    };
    response.widget_info(|| egui::WidgetInfo::selected(kind, true, on, name));
    ui.add_space(space::SM);
    if !ui.is_rect_visible(rect) {
        return response.clicked();
    }
    let painter = ui.painter().clone();
    let lift = motion::eased(ui.ctx().animate_bool_with_time(
        response.id,
        response.hovered(),
        if still {
            motion::EFFICIENT
        } else {
            motion::INSTANT
        },
    ));
    let slab = egui::Rect::from_min_max(
        egui::pos2(rect.left() + space::LG, rect.top()),
        egui::pos2(rect.right() - space::LG, rect.bottom()),
    );
    let ground = if on && one_of {
        colour::BG_SELECTED
    } else {
        colour::BG_RAISED
    };
    painter.rect_filled(slab, 0, shape::blend(ground, colour::BG_HOVER, lift * 0.7));
    painter.hline(
        slab.x_range(),
        slab.top() + 0.5,
        (
            1.0,
            colour::TEXT_STRONG.gamma_multiply(0.05f32.mul_add(lift, 0.05)),
        ),
    );
    let pip = egui::Rect::from_center_size(
        egui::pos2(slab.left() + space::XL + 6.0, slab.center().y),
        egui::vec2(12.0, 16.0),
    );
    mark(&painter, pip, on, one_of);
    let drawn = caps_text(
        &painter,
        egui::pos2(pip.right() + space::LG, slab.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        Face::Display.at(size::BODY + 1.0),
        if on || lift > 0.0 {
            colour::TEXT_STRONG
        } else {
            colour::TEXT
        },
    );
    let named = widest_name(ui, drawn.right() - pip.right());
    let at = (pip.right() + named).max(slab.left() + 190.0) + space::LG;
    explanation(
        &painter,
        about,
        (at, slab.right() - space::LG, slab.center().y),
    );
    response.clicked()
}

fn explanation(painter: &egui::Painter, about: &str, (at, end, middle): (f32, f32, f32)) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        about.to_owned(),
        Face::Body.at(size::LABEL + 1.0),
        colour::TEXT_FAINT,
    );
    job.wrap = egui::text::TextWrapping {
        max_width: end - at,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('\u{2026}'),
    };
    let galley = painter.layout_job(job);
    painter.galley(
        egui::pos2(at, middle - galley.size().y / 2.0),
        galley,
        colour::TEXT_FAINT,
    );
}

fn widest_name(ui: &egui::Ui, named: f32) -> f32 {
    let key = egui::Id::new(("choice-names", ui.id()));
    let before = ui
        .ctx()
        .data(|store| store.get_temp::<f32>(key))
        .unwrap_or(0.0);
    if named > before {
        ui.ctx().data_mut(|store| store.insert_temp(key, named));
        ui.ctx().request_repaint();
    }
    named.max(before)
}

/// The slanted pip that says a switch is on, `on`, or off, for anything
/// else that is on or done, so the app says it one way.
pub fn pip(painter: &egui::Painter, rect: egui::Rect, on: bool) {
    mark(painter, rect, on, false);
}

/// A tick box for a switch and a round dot for one of several, the marks
/// every app uses for them. The slanted pip is kept for a game's result, so
/// it only ever means one thing.
fn mark(painter: &egui::Painter, pip: egui::Rect, on: bool, one_of: bool) {
    let centre = pip.center();
    let edge = Stroke::new(
        1.5,
        if on {
            colour::TEXT_STRONG
        } else {
            colour::EDGE
        },
    );
    if one_of {
        painter.circle_stroke(centre, 7.0, edge);
        if on {
            painter.circle_filled(centre, 3.5, colour::TEXT_STRONG);
        }
        return;
    }
    let square = egui::Rect::from_center_size(centre, egui::vec2(14.0, 14.0));
    if on {
        painter.rect_filled(square, 2.0, colour::TEXT_STRONG);
        painter.add(egui::Shape::line(
            vec![
                centre + egui::vec2(-3.5, 0.0),
                centre + egui::vec2(-1.0, 2.5),
                centre + egui::vec2(3.5, -2.5),
            ],
            Stroke::new(1.75, colour::VOID),
        ));
    } else {
        painter.rect_stroke(square.shrink(0.75), 2.0, edge, egui::StrokeKind::Inside);
    }
}

const ROW_CHOICE: f32 = 32.0;

/// One key, drawn as a plate with its letter on it.
#[must_use]
pub fn keycap(painter: &egui::Painter, at: egui::Pos2, key: &str) -> egui::Rect {
    let galley = painter.layout_no_wrap(key.to_uppercase(), keycap_face(key), colour::TEXT_DIM);
    let plate = egui::Rect::from_min_size(
        egui::pos2(at.x, at.y - 8.0),
        egui::vec2(keycap_width(painter, key), 16.0),
    );
    painter.add(egui::Shape::gradient_rect(
        plate,
        egui::Direction::TopDown,
        [colour::BG_HOVER, colour::BG_INSET],
    ));
    painter.rect_stroke(
        plate,
        0,
        Stroke::new(1.0, colour::LINE),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            plate.center().x - galley.size().x / 2.0,
            plate.center().y - galley.size().y / 2.0,
        ),
        galley,
        colour::TEXT_DIM,
    );
    plate
}

/// How wide [`keycap`] will draw a key, so a row of hints can check the next
/// one fits before drawing it.
#[must_use]
pub fn keycap_width(painter: &egui::Painter, key: &str) -> f32 {
    let galley = painter.layout_no_wrap(key.to_uppercase(), keycap_face(key), colour::TEXT_DIM);
    (galley.size().x + space::MD).max(16.0)
}

fn keycap_face(key: &str) -> FontId {
    if key.is_ascii() {
        Face::Display.at(size::MICRO)
    } else {
        Face::Body.at(size::MICRO)
    }
}

/// A colour sent as `#RRGGBB`, the way Riot sends agent colours, if it parses.
#[must_use]
pub fn hex(text: Option<&str>) -> Option<Color32> {
    let raw = text?.trim().trim_start_matches('#');
    if raw.len() < 6 {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(raw.get(at..at + 2)?, 16).ok();
    Some(Color32::from_rgb(byte(0)?, byte(2)?, byte(4)?))
}

/// The five faces, by the job each one does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// Barlow Condensed Bold, for names, labels and headings set in caps.
    Display,
    /// Barlow Condensed at extra bold italic, for the numerals, team titles,
    /// score and map.
    Heavy,
    /// Barlow Condensed at semibold. Secondary numbers and the quieter labels.
    Number,
    /// Inter, for sentences, the only text here read word by word.
    Body,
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
            Self::Body => {
                let mut coords = egui::epaint::text::VariationCoords::default();
                coords.push(*b"wght", 440.0);
                coords.push(*b"opsz", 16.0);
                egui::FontTweak {
                    coords,
                    ..egui::FontTweak::default()
                }
            }
        }
    }
}

const FACES: [(Face, &[u8]); 5] = [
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
    (Face::Body, include_bytes!("../assets/Inter[opsz,wght].ttf")),
    // Cut from the site's variable Anybody at weight 900 and width 90 with
    // fontTools' instancer, since egui reads one static TrueType file.
    (
        Face::Cut,
        include_bytes!("../assets/Anybody-BlackItalic.ttf"),
    ),
];

/// Registers the five faces and their fallbacks.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Barlow has no Cyrillic, and egui's own face looks like a caption beside
    // Barlow Bold, so Inter at 700 goes behind it first.
    let mut bold = egui::epaint::text::VariationCoords::default();
    bold.push(*b"wght", 700.0);
    bold.push(*b"opsz", 16.0);
    fonts.font_data.insert(
        BOLD_FALLBACK.to_owned(),
        std::sync::Arc::new(
            egui::FontData::from_static(include_bytes!("../assets/Inter[opsz,wght].ttf")).tweak(
                egui::FontTweak {
                    coords: bold,
                    ..egui::FontTweak::default()
                },
            ),
        ),
    );
    for (face, bytes) in FACES {
        let key = face.key().to_owned();
        fonts.font_data.insert(
            key.clone(),
            std::sync::Arc::new(egui::FontData::from_static(bytes).tweak(face.tweak())),
        );
        // Inter behind the caps faces, then egui's bundled font, so a glyph
        // the face lacks still draws instead of becoming a box.
        let mut chain = vec![key.clone()];
        if face != Face::Body {
            chain.push(BOLD_FALLBACK.to_owned());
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

/// Inter at 700, registered behind the Barlow faces.
const BOLD_FALLBACK: &str = "overseer-bold-fallback";

/// Windows' own bold faces for scripts Inter lacks, read from its font folder
/// because bundling them would add fifty megabytes to the binary. Segoe UI
/// covers Arabic, Hebrew, Armenian, Georgian and the small caps letters name
/// generators use, Nirmala the Indic scripts, Gadugi Cherokee, Segoe UI
/// Symbol the script and double struck letters, and the rest one script each.
/// A Riot ID can hold a letter of any script, so every script Windows ships a
/// face for is here, as the code point ranges each face is asked for.
const SCRIPTS: [Script; 15] = [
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
            (0x0530, 0x08FF),
            (0x10A0, 0x10FF),
            (0x1D00, 0x1DBF),
            (0xA720, 0xA7FF),
            (0xFB00, 0xFDFC),
            (0xFE70, 0xFEFF),
        ],
    ),
    ("Nirmala.ttc", 1, &[(0x0900, 0x0DFF)]),
    ("gadugib.ttf", 0, &[(0x13A0, 0x167F), (0xAB70, 0xABBF)]),
    ("seguisym.ttf", 0, &[(0x1_D400, 0x1_D7FF)]),
];

type Script = (&'static str, u32, &'static [(u32, u32)]);

fn needs(ranges: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&c))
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
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let Ok(bytes) = std::fs::read(std::path::Path::new(&root).join("Fonts").join(file)) else {
        return false;
    };
    let mut data = egui::FontData::from_owned(bytes);
    data.index = index;
    let families = [Face::Display, Face::Heavy, Face::Number, Face::Body]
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

/// The app's style: flat, dark, one accent and square corners, like the game.
#[must_use]
pub fn style() -> Style {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = colour::BG;
    visuals.window_fill = colour::BG;
    visuals.extreme_bg_color = colour::VOID;
    visuals.faint_bg_color = colour::BG_RAISED;
    visuals.override_text_color = Some(colour::TEXT);
    visuals.window_stroke = Stroke::new(1.0, colour::LINE);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, colour::LINE);
    visuals.widgets.inactive.bg_fill = colour::BG_INSET;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, colour::EDGE);
    visuals.widgets.inactive.weak_bg_fill = colour::BG_INSET;
    visuals.widgets.hovered.bg_fill = colour::BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, colour::TEXT_FAINT);
    visuals.widgets.hovered.weak_bg_fill = colour::BG_HOVER;
    visuals.widgets.active.bg_fill = colour::BG_SELECTED;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, colour::ENEMY);
    visuals.widgets.active.weak_bg_fill = colour::BG_SELECTED;
    visuals.selection.bg_fill = colour::ENEMY.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, colour::TEXT_STRONG);
    visuals.text_cursor.stroke = Stroke::new(2.0, colour::ENEMY);
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::ZERO;
    }
    visuals.window_corner_radius = egui::CornerRadius::ZERO;
    visuals.menu_corner_radius = egui::CornerRadius::ZERO;

    let mut style = Style {
        visuals,
        ..Style::default()
    };
    style.spacing.item_spacing = egui::vec2(space::MD, space::SM);
    style.spacing.window_margin = egui::Margin::ZERO;
    style.interaction.selectable_labels = false;
    style.text_styles = [
        (TextStyle::Heading, Face::Display.at(size::TITLE)),
        (TextStyle::Body, Face::Body.at(size::BODY)),
        (TextStyle::Button, Face::Display.at(size::LABEL)),
        (TextStyle::Small, Face::Body.at(size::MICRO)),
        (TextStyle::Monospace, Face::Number.at(size::BODY)),
    ]
    .into();
    style
}

/// A label in caps, tracked with `extra_letter_spacing` so widths, wrapping
/// and hit testing agree with what is drawn.
#[must_use]
pub fn caps(text: &str, font: FontId, tint: Color32) -> egui::text::LayoutJob {
    set(&text.to_uppercase(), font, tint)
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
    // Runs of Hangul, kana, Han and Thai are set solid, because tracking
    // between syllable blocks pulls a name apart into letters.
    let mut start = 0;
    let mut chars = upper.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        let solid = unspaced(c);
        if chars
            .peek()
            .is_none_or(|(_, next)| unspaced(*next) != solid)
        {
            let end = chars.peek().map_or(upper.len(), |(next, _)| *next);
            let format = if solid {
                egui::TextFormat {
                    extra_letter_spacing: 0.0,
                    ..base.clone()
                }
            } else {
                base.clone()
            };
            job.append(upper.get(start..end).unwrap_or_default(), 0.0, format);
            start = end;
        }
    }
    job
}

fn unspaced(c: char) -> bool {
    SCRIPTS.iter().any(|(_, _, ranges)| needs(ranges, c))
}

fn trailing(text: &str, points: f32) -> f32 {
    if text.chars().last().is_some_and(unspaced) {
        0.0
    } else {
        tracking_for(points)
    }
}

/// The air between capitals at a size, from 6.5% of it at [`size::MICRO`] to
/// 2% at [`size::HERO`], because small caps need the help and large ones do not.
#[must_use]
pub fn tracking_for(points: f32) -> f32 {
    let t = ((points - size::MICRO) / (size::HERO - size::MICRO)).clamp(0.0, 1.0);
    points * 0.045f32.mul_add(-t, 0.065)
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

/// How wide [`caps_text`] will set a label, before it is drawn.
#[must_use]
pub fn caps_width(painter: &egui::Painter, text: &str, font: FontId) -> f32 {
    let trailing = trailing(text, font.size);
    let galley = painter.layout_job(caps(text, font, colour::TEXT_DIM));
    (galley.size().x - trailing).max(0.0)
}

/// How wide [`typed_text`] will set some words.
#[must_use]
pub fn typed_width(painter: &egui::Painter, text: &str, font: FontId) -> f32 {
    let trailing = trailing(text, font.size);
    let galley = painter.layout_job(typed(text, font, colour::TEXT_DIM));
    (galley.size().x - trailing).max(0.0)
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
    let trailing = trailing(text, font.size);
    let galley = painter.layout_job(typed(text, font, tint));
    let size = egui::vec2((galley.size().x - trailing).max(0.0), galley.size().y);
    let rect = anchor.anchor_size(pos, size);
    painter.galley(rect.min, galley, tint);
    rect
}

/// Paints a caps label like [`egui::Painter::text`] and returns where it landed,
/// less the tracking after the last letter so edges and centres line up.
#[must_use]
pub fn caps_text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: &str,
    font: FontId,
    tint: Color32,
) -> egui::Rect {
    let trailing = trailing(text, font.size);
    let galley = painter.layout_job(caps(text, font, tint));
    let size = egui::vec2((galley.size().x - trailing).max(0.0), galley.size().y);
    let rect = anchor.anchor_size(pos, size);
    painter.galley(rect.min, galley, tint);
    rect
}

#[cfg(test)]
mod tests {
    use super::{Face, caps, colour, cover_now, install_fonts, size, tracking_for};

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

    /// Tracking between Hangul syllable blocks reads as separate letters.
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
                for face in [Face::Display, Face::Body] {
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
