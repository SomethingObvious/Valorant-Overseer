//! The design system, with one set of values for the window and the
//! installer, so two panels do not end up eight and eleven points apart.

use egui::{Color32, Stroke, Style, TextStyle, Visuals};

use fonts::Face;

pub mod art;
mod art_assets;
pub mod bidi;
pub mod chrome;
pub mod draw;
pub mod fonts;
pub mod text;
pub mod widgets;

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

    /// Whether something put up at `since` for `span` seconds is still up,
    /// on egui's clock.
    ///
    /// While it is, a frame is asked for when it ends. That has to be asked
    /// again in every frame, since a frame drawn before then drops the wait.
    #[must_use]
    pub fn still_up(ctx: &egui::Context, since: f64, span: f64) -> bool {
        let left = since + span - ctx.input(|i| i.time);
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        left > 0.0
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

    /// The most of an entrance that its second frame can be into it.
    const FIRST_STEP: f64 = 1.0 / 60.0;

    #[derive(Clone, Copy)]
    struct Entrance {
        since: f64,
        pass: u64,
        moving: bool,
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
            let fresh = Entrance {
                since: now,
                pass,
                moving: false,
            };
            let seen = store.get_temp_mut_or_insert_with(key, || fresh);
            // Two passes of slack, since egui sometimes runs a frame twice.
            if seen.pass.saturating_add(2) < pass {
                *seen = fresh;
            }
            // The first frame decodes the pictures it shows, and counting that
            // time would skip the start of the entrance.
            if !seen.moving && now > seen.since {
                seen.moving = true;
                seen.since = seen.since.max(now - FIRST_STEP);
            }
            seen.pass = pass;
            seen.since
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

    /// Moves a shape without copying its text, which `Shape::transform` does.
    fn moved(shape: &mut egui::Shape, by: egui::Vec2) {
        match shape {
            egui::Shape::Text(text) => text.pos += by,
            egui::Shape::Vec(all) => all.iter_mut().for_each(|one| moved(one, by)),
            other => other.translate(by),
        }
    }

    /// Draws `add` faded and `from` away from its place on the frames after
    /// `id` is first drawn. Only the paint moves, so what is laid out after it
    /// is in its final place from the first frame.
    pub fn slide<R>(
        ui: &mut egui::Ui,
        id: egui::Id,
        delay: f32,
        from: egui::Vec2,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let t = enter(ui.ctx(), id, delay);
        if t >= 1.0 {
            return add(ui);
        }
        let layer = ui.layer_id();
        let next = |ctx: &egui::Context| {
            ctx.graphics(|all| all.get(layer).map_or(0, |list| list.next_idx().0))
        };
        let strong = ui.opacity();
        let start = next(ui.ctx());
        ui.set_opacity(strong * t);
        let out = add(ui);
        ui.set_opacity(strong);
        let end = next(ui.ctx());
        ui.ctx().graphics_mut(|all| {
            let list = all.entry(layer);
            for at in start..end {
                list.mutate_shape(egui::layers::ShapeIdx(at), |drawn| {
                    moved(&mut drawn.shape, from * (1.0 - t));
                });
            }
        });
        out
    }

    /// Draws `add` rising into place from [`RISE`] below it.
    pub fn arrive<R>(
        ui: &mut egui::Ui,
        id: egui::Id,
        delay: f32,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        ui.scope(|ui| glide(ui, id, delay, RISE, add)).inner
    }

    /// Draws `add` rising into place from `rise` points below it, with no
    /// scope of its own, so the spacing round it stays as it was.
    pub fn glide<R>(
        ui: &mut egui::Ui,
        id: egui::Id,
        delay: f32,
        rise: f32,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        slide(ui, id, delay, egui::vec2(0.0, rise), add)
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
    /// The words in an empty text box. A step under a label, but still 4.5:1
    /// on an inset slab, since a hint nobody can read is no hint.
    pub const HINT: Color32 = Color32::from_rgb(0x80, 0x87, 0x92);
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
