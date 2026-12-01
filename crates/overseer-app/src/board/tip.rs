use egui::{Color32, Ui, pos2, vec2};
use overseer_ui::{Face, caps_text, colour, size, space};

use super::paint;

pub(crate) struct Card<'a> {
    pub(crate) kind: &'a str,
    pub(crate) word: &'a str,
    pub(crate) means: &'a str,
    pub(crate) evidence: &'a str,
    pub(crate) accent: Color32,
}

pub(crate) fn auto(ui: &mut Ui, tag: &overseer_core::AutoTag, accent: Color32) {
    show(
        ui,
        &Card {
            kind: tag.kind.as_deref().unwrap_or("Read"),
            word: tag.tag.as_deref().unwrap_or(""),
            means: tag.means.as_deref().unwrap_or(""),
            evidence: tag.why.as_deref().unwrap_or(""),
            accent,
        },
    );
}

/// Opens a card under `rect` as soon as the pointer is on it, over
/// everything. egui's own tooltip waits for a still pointer and stands down
/// for any other popup or tooltip on the layer, so a card for a word on a
/// busy board could fail to come up at all. It stays put while the pointer
/// moves, because a card that follows the pointer across a small word
/// jitters.
pub(crate) fn under(
    ctx: &egui::Context,
    id: egui::Id,
    rect: egui::Rect,
    add: impl FnOnce(&mut Ui),
) {
    // A spot in the right half opens its card leftward from its right edge,
    // since `constrain` leaves the frame's margin hanging off a narrow
    // window like the overlay.
    let rightward = rect.center().x < ctx.content_rect().center().x;
    let (pivot, anchor) = if rightward {
        (egui::Align2::LEFT_TOP, rect.left_bottom())
    } else {
        (egui::Align2::RIGHT_TOP, rect.right_bottom())
    };
    let _card = egui::Area::new(id)
        .order(egui::Order::Tooltip)
        .pivot(pivot)
        .fixed_pos(anchor + vec2(0.0, space::SM))
        .constrain(true)
        .interactable(false)
        .fade_in(false)
        .show(ctx, |ui| egui::Frame::popup(ui.style()).show(ui, add));
}

const LINGER: f64 = 0.12;

/// Which of a group's spots has its card up. That is the one the pointer is
/// `on`, or the last one it was on, for a moment after. A group shares one
/// card, so moving to the next spot reuses it and egui does not spend a frame
/// measuring a new one out of sight.
pub(crate) fn lingering(ctx: &egui::Context, group: egui::Id, on: Option<usize>) -> Option<usize> {
    let now = ctx.input(|i| i.time);
    if let Some(spot) = on {
        ctx.data_mut(|d| d.insert_temp(group, (spot, now)));
        return Some(spot);
    }
    let (spot, at) = ctx.data(|d| d.get_temp::<(usize, f64)>(group))?;
    let left = LINGER - (now - at);
    if left <= 0.0 {
        return None;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    Some(spot)
}

pub(crate) fn say_under(ctx: &egui::Context, id: egui::Id, rect: egui::Rect, said: &str) {
    under(ctx, id, rect, |ui| {
        ui.set_max_width(2.0f32.mul_add(space::LG, WIDE));
        ui.label(
            egui::RichText::new(said)
                .font(Face::Body.at(size::BODY))
                .color(colour::TEXT),
        );
    });
}

pub(crate) fn mark_hovered(ctx: &egui::Context, layer: egui::LayerId, rect: egui::Rect) {
    ctx.layer_painter(layer).hline(
        rect.x_range(),
        rect.bottom() + 1.0,
        (1.5, colour::TEXT_STRONG),
    );
    ctx.set_cursor_icon(egui::CursorIcon::Help);
}

/// A hovered chip brightens in its own ink. An underline would double its
/// bottom edge and make it look lifted into the name above it.
pub(crate) fn chip_hovered(
    ctx: &egui::Context,
    layer: egui::LayerId,
    chip: egui::Rect,
    ink: Color32,
) {
    let painter = ctx.layer_painter(layer);
    let shape = paint::slanted(chip, false, true);
    painter.add(egui::Shape::convex_polygon(
        shape.clone(),
        ink.gamma_multiply(0.14),
        egui::Stroke::NONE,
    ));
    paint::outline(&painter, shape, (1.5, ink));
    ctx.set_cursor_icon(egui::CursorIcon::Help);
}

const WIDE: f32 = 250.0;

fn row(ui: &mut Ui, tall: f32) -> egui::Rect {
    let (rect, _response) = ui.allocate_exact_size(
        vec2(2.0f32.mul_add(space::LG, WIDE), tall),
        egui::Sense::hover(),
    );
    rect
}

pub(crate) fn show(ui: &mut Ui, card: &Card<'_>) {
    ui.set_width(2.0f32.mul_add(space::LG, WIDE));
    let top = ui.cursor().top();
    ui.add_space(space::MD);
    let rect = row(ui, 14.0);
    let _kind = caps_text(
        ui.painter(),
        pos2(rect.left() + space::LG, rect.center().y),
        egui::Align2::LEFT_CENTER,
        card.kind,
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
    let rect = row(ui, 26.0);
    let _word = caps_text(
        ui.painter(),
        pos2(rect.left() + space::LG, rect.center().y),
        egui::Align2::LEFT_CENTER,
        card.word,
        Face::Heavy.at(22.0),
        colour::TEXT_STRONG,
    );
    if !card.means.is_empty() {
        paragraph(
            ui,
            card.means,
            &Face::Body.at(size::BODY),
            colour::TEXT,
            None,
        );
    }
    if !card.evidence.is_empty() {
        evidence(ui, card);
    }
    ui.add_space(space::MD);
    if ui.is_sizing_pass() {
        return;
    }
    // The edge runs flush with the tooltip's frame, its full height. The
    // tooltip's margin sits outside this ui, so the edge is drawn on the
    // layer rather than clipped to the content.
    let margin = ui.style().spacing.menu_margin;
    let bottom = ui.cursor().top();
    let edge = egui::Rect::from_min_max(
        pos2(
            ui.max_rect().left() - f32::from(margin.left),
            top - f32::from(margin.top),
        ),
        pos2(
            ui.max_rect().left() - f32::from(margin.left) + 3.0,
            bottom + f32::from(margin.bottom),
        ),
    );
    ui.ctx()
        .layer_painter(ui.layer_id())
        .rect_filled(edge, 0, card.accent);
}

fn evidence(ui: &mut Ui, card: &Card<'_>) {
    ui.add_space(space::SM);
    let rect = row(ui, 9.0);
    ui.painter().hline(
        rect.left() + space::LG..=rect.right() - space::LG,
        rect.center().y,
        (1.0, colour::LINE),
    );
    paragraph(
        ui,
        card.evidence,
        &Face::Body.at(size::MICRO + 1.0),
        colour::TEXT_DIM,
        Some(card.accent),
    );
    if let Some(share) = share(card.evidence) {
        ui.add_space(space::SM);
        let rect = row(ui, 5.0);
        let track = egui::Rect::from_min_max(
            pos2(rect.left() + space::LG, rect.top()),
            pos2(rect.right() - space::LG, rect.bottom()),
        );
        ui.painter()
            .add(paint::slant(track, false, true, colour::BG_INSET));
        let fill = egui::Rect::from_min_size(
            track.min,
            vec2((track.width() * share).max(space::SM), track.height()),
        );
        ui.painter()
            .add(paint::slant(fill, false, true, card.accent));
    }
}

fn paragraph(
    ui: &mut Ui,
    text: &str,
    font: &egui::FontId,
    tint: Color32,
    numbers: Option<Color32>,
) {
    let mut job = egui::text::LayoutJob::default();
    for (piece, is_number) in paint::split_numbers(text) {
        let ink = match numbers {
            Some(bright) if is_number => bright,
            _ => tint,
        };
        job.append(piece, 0.0, egui::TextFormat::simple(font.clone(), ink));
    }
    job.wrap.max_width = WIDE;
    let galley = ui.painter().layout_job(job);
    let rect = row(ui, galley.size().y + 2.0);
    ui.painter().galley(
        pos2(rect.left() + space::LG, rect.top() + 1.0),
        galley,
        tint,
    );
}

/// The share in "31 of 110", if the evidence has one.
fn share(text: &str) -> Option<f32> {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.windows(3).find_map(|w| match w {
        [part, "of", whole] => {
            let part: f32 = part.parse().ok()?;
            let whole: f32 = whole.trim_end_matches(',').parse().ok()?;
            (whole > 0.0 && part <= whole).then_some(part / whole)
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::share;

    #[test]
    fn a_share_is_read_from_its_words() {
        assert_eq!(
            share("Carried the Operator in 31 of 110 rounds over their last 5 games"),
            Some(31.0 / 110.0)
        );
        assert_eq!(
            share("Bought a gun after 3 of 4 lost pistol rounds"),
            Some(0.75)
        );
        assert_eq!(share("Won their last 4 games"), None);
        assert_eq!(share("one of the best"), None);
        assert_eq!(share("5 of 0 rounds"), None);
    }
}
