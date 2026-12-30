//! Broadcast-graphic Store sections for the waiting screen: Accessory Shop,
//! Daily Shop, and Night Market.

use std::time::Duration;

use egui::{Align2, Color32, FontId, Mesh, Rect, Sense, Stroke, Ui, pos2, vec2};
use overseer_core::{AccessoryOffer, NightMarket, StoreSection, Storefront, WeaponOffer};
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{art, colour, hex, motion, size, space};

use super::{CLOCK_SLACK, expired};
use crate::board::paint;

/// Matches `recap::ABREAST` so three-column Night Market aligns with Last Match.
const ABREAST: f32 = 700.0;
/// Minimum content width for a four-card row so titles and prices stay roomy
/// even when the right detail panel is open.
const FOUR_UP: f32 = 820.0;
const HEAD: f32 = 24.0;
const ACCESSORY_CARD: f32 = 136.0;
const DAILY_CARD: f32 = 132.0;
const NIGHT_CARD: f32 = 138.0;
const NOTICE_TALL: f32 = 48.0;

/// What `store::draw` needs for one frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoreView<'a> {
    pub(crate) front: Option<&'a Storefront>,
    pub(crate) loading: bool,
    pub(crate) error: Option<&'a str>,
    pub(crate) now_secs: f64,
    pub(crate) retry_after: Option<Duration>,
}

impl StoreView<'_> {
    pub(crate) const fn visible(&self) -> bool {
        self.front.is_some() || self.loading || self.error.is_some()
    }
}

/// Draws the store underneath Last Match and returns the `offerId` of any
/// unopened Night Market card clicked this frame.
pub(crate) fn draw(ui: &mut Ui, view: &StoreView<'_>) -> Option<String> {
    let Some(front) = view.front else {
        if let Some(wait) = view.retry_after {
            ui.ctx().request_repaint_after(wait);
        }
        if view.loading {
            notice_section(ui, "Store", "Loading", "Checking your cached store...");
        } else if let Some(why) = view.error {
            notice_section(ui, "Store", "Unavailable", why);
        }
        return None;
    };

    if never_loaded(front) {
        if let Some(wait) = view.retry_after {
            ui.ctx().request_repaint_after(wait);
        }
        let msg = front.note.as_deref().unwrap_or(
            "Sign in to the Riot Client to load your Accessory Shop, Daily Shop, and Night Market. Overseer caches them here until they refresh.",
        );
        notice_section(ui, "Store", "Sign In to Load", msg);
        return None;
    }

    schedule_countdown(ui.ctx(), front, view.now_secs, view.retry_after);

    accessory_section(ui, front, view.now_secs);

    ui.add_space(space::XXL);
    daily_section(ui, front, view.now_secs);

    ui.add_space(space::XXL);
    let flipped = night_market_section(ui, front, view.now_secs);

    if let Some(note) = front.note.as_deref() {
        ui.add_space(space::MD);
        notice_slab(ui, note);
    }
    flipped
}

const fn never_loaded(front: &Storefront) -> bool {
    front.fetched_at.is_none()
        && front.daily.items.is_empty()
        && front.accessory.items.is_empty()
        && !front.night_market.known
}

/// Schedules a single repaint for the next countdown step, rotation boundary,
/// or cooldown retry so the waiting screen stays idle between updates.
fn schedule_countdown(
    ctx: &egui::Context,
    front: &Storefront,
    now_secs: f64,
    retry_after: Option<Duration>,
) {
    let countdown_wait = [
        front.daily.expires_at,
        front.accessory.expires_at,
        front.night_market.expires_at,
    ]
    .into_iter()
    .flatten()
    .filter(|exp| exp.is_finite())
    .filter_map(|exp| {
        let left = exp - now_secs;
        (left > -CLOCK_SLACK).then(|| next_tick(left))
    })
    .min();
    let next = match (countdown_wait, retry_after) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    if let Some(wait) = next {
        ctx.request_repaint_after(wait);
    }
}

fn next_tick(left_secs: f64) -> Duration {
    let gap = if !left_secs.is_finite() {
        3600.0
    } else if left_secs > 86_400.0 {
        let rem = left_secs.rem_euclid(3600.0);
        if rem < 1.0 { 3600.0 } else { rem }
    } else if left_secs > 60.0 {
        let rem = left_secs.rem_euclid(60.0);
        if rem < 1.0 { 60.0 } else { rem }
    } else {
        // Wake just after `expires_at + CLOCK_SLACK` so the single refresh
        // lands strictly past Riot's rotation boundary.
        left_secs + CLOCK_SLACK + 0.5
    };
    motion::turn_over(gap)
}

fn accessory_section(ui: &mut Ui, front: &Storefront, now_secs: f64) {
    let sec = &front.accessory;
    let stale = expired(sec.expires_at, now_secs);
    let balance = front.wallet.kc.map(|kc| format!("{} KC", commas(kc)));
    let meta = section_meta(
        ui,
        "Accessory Shop",
        balance.as_deref(),
        section_timing(sec, now_secs, stale, "Refreshes in"),
    );
    section_head(ui, "Accessory Shop", &meta);
    ui.add_space(space::LG);
    if stale || sec.items.is_empty() {
        let when = refreshed_when(sec, stale);
        let msg = if front.signed_in {
            format!("Your accessory shop refreshed {when}. Checking Riot for this week's items...")
        } else {
            format!(
                "Your accessory shop refreshed {when}. Sign in to the Riot Client to load this week's items."
            )
        };
        notice_slab(ui, &msg);
        return;
    }
    let width = ui.available_width();
    let cols = if width >= FOUR_UP { 4 } else { 2 };
    let gap = if width >= FOUR_UP {
        space::LG
    } else {
        space::MD
    };
    grid(
        ui,
        sec.items.len(),
        cols,
        (gap, ACCESSORY_CARD),
        |ui, idx, rect| {
            if let Some(offer) = sec.items.get(idx) {
                accessory_card(ui, rect, offer);
            }
        },
    );
}

fn daily_section(ui: &mut Ui, front: &Storefront, now_secs: f64) {
    let sec = &front.daily;
    let stale = expired(sec.expires_at, now_secs);
    let balance = front.wallet.vp.map(|vp| format!("{} VP", commas(vp)));
    let meta = section_meta(
        ui,
        "Daily Shop",
        balance.as_deref(),
        section_timing(sec, now_secs, stale, "Refreshes in"),
    );
    section_head(ui, "Daily Shop", &meta);
    ui.add_space(space::LG);
    if stale || sec.items.is_empty() {
        let when = refreshed_when(sec, stale);
        let msg = if front.signed_in {
            format!("Your daily shop refreshed {when}. Checking Riot for today's four skins...")
        } else {
            format!(
                "Your daily shop refreshed {when}. Sign in to the Riot Client to load today's four skins."
            )
        };
        notice_slab(ui, &msg);
        return;
    }
    let width = ui.available_width();
    let cols = if width >= FOUR_UP { 4 } else { 2 };
    let gap = if width >= FOUR_UP {
        space::LG
    } else {
        space::MD
    };
    grid(
        ui,
        sec.items.len(),
        cols,
        (gap, DAILY_CARD),
        |ui, idx, rect| {
            if let Some(offer) = sec.items.get(idx) {
                daily_card(ui, rect, offer);
            }
        },
    );
}

fn night_market_section(ui: &mut Ui, front: &Storefront, now_secs: f64) -> Option<String> {
    let nm = &front.night_market;
    let stale = expired(nm.expires_at, now_secs);
    let meta = night_market_meta(ui, nm, now_secs, stale);
    section_head(ui, "Night Market", &meta);
    ui.add_space(space::LG);
    if !nm.active {
        let msg = if !stale && nm.known {
            "Night Market is closed right now. Your six discounted skins show up here once Riot opens the next one."
                .to_owned()
        } else if front.signed_in {
            "Checking whether Night Market is open...".to_owned()
        } else {
            "Sign in to the Riot Client to check if Night Market is open.".to_owned()
        };
        notice_slab(ui, &msg);
        return None;
    }
    if stale || nm.items.is_empty() {
        let when = nm
            .expires_long
            .as_deref()
            .or(nm.refreshed_long.as_deref())
            .unwrap_or("recently");
        let msg = if front.signed_in {
            format!("Night Market ended {when}. Checking Riot for the current store...")
        } else {
            format!("Night Market ended {when}. Sign in to the Riot Client to check the store.")
        };
        notice_slab(ui, &msg);
        return None;
    }
    let width = ui.available_width();
    let cols = if width >= ABREAST { 3 } else { 2 };
    let gap = if width >= ABREAST {
        space::LG
    } else {
        space::MD
    };
    let mut flipped = None;
    grid(
        ui,
        nm.items.len(),
        cols,
        (gap, NIGHT_CARD),
        |ui, idx, rect| {
            if let Some(offer) = nm.items.get(idx)
                && let Some(id) = night_market_card(ui, rect, offer, idx)
            {
                flipped = Some(id);
            }
        },
    );
    flipped
}

fn night_market_meta(ui: &Ui, nm: &NightMarket, now_secs: f64, stale: bool) -> String {
    if !nm.active {
        return if !stale && nm.known {
            "Not Active".to_owned()
        } else {
            "Sign In to Check".to_owned()
        };
    }
    if stale {
        return nm
            .expires_short
            .as_deref()
            .map_or_else(|| "Ended".to_owned(), |at| format!("Ended {at}"));
    }
    let count = format!("{} offers", nm.items.len());
    let timing = nm.expires_at.map(|exp| {
        let cd = countdown((exp - now_secs).max(0.0));
        let short = nm.expires_short.as_deref();
        (
            short.map_or_else(
                || format!("Ends in {cd}"),
                |at| format!("Ends in {cd} · {at}"),
            ),
            format!("Ends in {cd}"),
        )
    });
    section_meta(ui, "Night Market", Some(&count), timing)
}

fn section_timing<T>(
    sec: &StoreSection<T>,
    now_secs: f64,
    stale: bool,
    verb: &str,
) -> Option<(String, String)> {
    if stale {
        let short = sec
            .refreshed_short
            .as_deref()
            .or(sec.expires_short.as_deref());
        let label = short.map_or_else(|| "Refreshed".to_owned(), |at| format!("Refreshed {at}"));
        return Some((label.clone(), label));
    }
    let exp = sec.expires_at?;
    let cd = countdown((exp - now_secs).max(0.0));
    let full = sec.expires_short.as_deref().map_or_else(
        || format!("{verb} {cd}"),
        |at| format!("{verb} {cd} · {at}"),
    );
    Some((full, cd))
}

fn refreshed_when<T>(sec: &StoreSection<T>, stale: bool) -> &str {
    if stale {
        sec.refreshed_long
            .as_deref()
            .or(sec.expires_long.as_deref())
            .unwrap_or("recently")
    } else {
        sec.refreshed_long.as_deref().unwrap_or("recently")
    }
}

/// Measures the right-aligned header label so it never collides with the
/// section title or wipes out the red double rule on narrow windows.
fn section_meta(
    ui: &Ui,
    title: &str,
    lead: Option<&str>,
    timing: Option<(String, String)>,
) -> String {
    let width = ui.available_width();
    let painter = ui.painter();
    let title_w = caps_width(painter, title, Face::Heavy.at(17.0));
    let spare = (width - title_w - space::XXL - space::XL).max(0.0);
    let candidates: Vec<String> = match (lead, timing) {
        (Some(l), Some((full, short))) => {
            vec![
                format!("{l} · {full}"),
                format!("{l} · {short}"),
                l.to_owned(),
            ]
        }
        (None, Some((full, short))) => vec![full, short],
        (Some(l), None) => vec![l.to_owned()],
        (None, None) => Vec::new(),
    };
    let label_font = paint::label();
    for candidate in &candidates {
        if caps_width(painter, candidate, label_font.clone()) <= spare {
            return candidate.clone();
        }
    }
    candidates.last().cloned().unwrap_or_default()
}

fn section_head(ui: &mut Ui, title: &str, right: &str) {
    let width = ui.available_width();
    let (rect, _resp) = ui.allocate_exact_size(vec2(width, HEAD), Sense::hover());
    if ui.is_rect_visible(rect) {
        let _drawn = paint::heading(ui.painter(), rect, title, right, 17.0);
    }
}

fn notice_section(ui: &mut Ui, title: &str, right: &str, message: &str) {
    section_head(ui, title, right);
    ui.add_space(space::LG);
    notice_slab(ui, message);
}

fn notice_slab(ui: &mut Ui, message: &str) {
    let width = ui.available_width();
    let wrap = space::LG.mul_add(-2.0, width).max(120.0);
    let galley = ui.painter().layout(
        message.to_owned(),
        Face::Body.at(size::BODY),
        colour::TEXT_DIM,
        wrap,
    );
    let tall = space::XL.mul_add(2.0, galley.size().y).max(NOTICE_TALL);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, tall), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, message));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let still = motion::is_still(ui.ctx());
    paint::slab(ui.painter(), rect, colour::BG_RAISED, 0.0, still);
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter()
        .galley(pos2(rect.left() + space::LG, y), galley, colour::TEXT_DIM);
}

fn grid(
    ui: &mut Ui,
    count: usize,
    cols: usize,
    (gap, card_tall): (f32, f32),
    mut paint_cell: impl FnMut(&mut Ui, usize, Rect),
) {
    let cols = cols.max(1);
    let rows = count.div_ceil(cols);
    let width = ui.available_width();
    let cell_w = (gap.mul_add(-(cols.saturating_sub(1) as f32), width) / cols as f32).max(1.0);
    let total_h = (rows as f32).mul_add(card_tall, gap * (rows.saturating_sub(1) as f32));
    let (area, _resp) = ui.allocate_exact_size(vec2(width, total_h), Sense::hover());
    if !ui.is_rect_visible(area) {
        return;
    }
    for idx in 0..count {
        let row = idx.div_euclid(cols);
        let col = idx.rem_euclid(cols);
        let min = pos2(
            (cell_w + gap).mul_add(col as f32, area.left()),
            (card_tall + gap).mul_add(row as f32, area.top()),
        );
        paint_cell(ui, idx, Rect::from_min_size(min, vec2(cell_w, card_tall)));
    }
}

fn accessory_card(ui: &Ui, rect: Rect, offer: &AccessoryOffer) {
    let id = ui.id().with((
        "store-acc",
        offer.offer_id.as_deref(),
        offer.item_id.as_deref(),
    ));
    let resp = ui.interact(rect, id, Sense::hover());
    let name = offer.name.as_deref().unwrap_or("Accessory");
    let kind = offer.kind.as_deref().unwrap_or("Accessory");
    let price_str = offer.price.map_or_else(String::new, commas);
    resp.widget_info(|| {
        let spoken = if price_str.is_empty() {
            format!("{name}, {kind}")
        } else {
            format!("{name}, {kind}, {price_str} Kingdom Credits")
        };
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, spoken)
    });
    let raise = hover_lift(ui.ctx(), id, resp.hovered());
    let still = motion::is_still(ui.ctx());
    let painter = ui.painter();
    paint::slab(painter, rect, colour::BG_RAISED, raise, still);

    let stage_h = 78.0;
    let stage = Rect::from_min_size(rect.min, vec2(rect.width(), stage_h));
    painter.rect_filled(stage, 0, colour::BG_INSET);
    painter.hline(rect.x_range(), stage.bottom() - 0.5, (1.0, colour::LINE));
    painter.hline(
        rect.x_range(),
        rect.top() + 0.5,
        (
            1.0,
            colour::TEXT_STRONG.gamma_multiply(0.05f32.mul_add(raise, 0.05)),
        ),
    );

    if let Some(title) = offer.title_text.as_deref() {
        title_plate(painter, stage, title);
    } else if let Some(path) = offer.art.as_deref()
        && let Some(tex) = art::file(ui.ctx(), path)
    {
        let pad = if kind == "Player Card" {
            vec2(space::MD, space::MD)
        } else {
            vec2(space::LG, space::MD)
        };
        draw_texture_fit(painter, &tex, stage.shrink2(pad));
    } else {
        art_placeholder(painter, stage, kind);
    }

    let left = rect.left() + space::LG;
    let right = rect.right() - space::LG;
    let _kind = caps_text(
        painter,
        pos2(left, stage.bottom() + 14.0),
        Align2::LEFT_CENTER,
        kind,
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
    let bottom_y = rect.bottom() - 16.0;
    let price_left = draw_price(painter, pos2(right, bottom_y), &price_str, "KC");
    let max_name = (price_left - left - space::MD).max(24.0);
    let clipped = draw_clipped_caps(
        painter,
        pos2(left, bottom_y),
        name,
        &Face::Display.at(14.0),
        colour::TEXT_STRONG,
        max_name,
    );
    if clipped {
        let _tip = resp.on_hover_text(format!("{name} ({kind})"));
    }
}

fn daily_card(ui: &Ui, rect: Rect, offer: &WeaponOffer) {
    let id = ui.id().with((
        "store-daily",
        offer.offer_id.as_deref(),
        offer.item_id.as_deref(),
    ));
    let resp = ui.interact(rect, id, Sense::hover());
    let name = offer.name.as_deref().unwrap_or("Weapon Skin");
    let tier = offer.tier.as_deref().unwrap_or("Standard");
    let price_str = offer.price.map_or_else(String::new, commas);
    resp.widget_info(|| {
        let spoken = if price_str.is_empty() {
            format!("{name}, {tier}")
        } else {
            format!("{name}, {tier}, {price_str} VP")
        };
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, spoken)
    });
    let raise = hover_lift(ui.ctx(), id, resp.hovered());
    let still = motion::is_still(ui.ctx());
    let painter = ui.painter();
    paint::slab(painter, rect, colour::BG_RAISED, raise, still);

    let left = rect.left() + space::LG;
    let right = rect.right() - space::LG;
    let tier_tint = hex(offer.tier_color.as_deref()).unwrap_or(colour::TEXT_FAINT);
    draw_tier_label(painter, pos2(left, rect.top() + 14.0), tier, tier_tint);

    let stage = Rect::from_min_max(
        pos2(rect.left() + space::LG, rect.top() + 26.0),
        pos2(rect.right() - space::LG, rect.bottom() - 32.0),
    );
    draw_weapon_art(ui.ctx(), painter, stage, offer);

    let bottom_y = rect.bottom() - 16.0;
    let price_left = draw_price(painter, pos2(right, bottom_y), &price_str, "VP");
    let max_name = (price_left - left - space::MD).max(24.0);
    let clipped = draw_clipped_caps(
        painter,
        pos2(left, bottom_y),
        name,
        &Face::Display.at(14.0),
        colour::TEXT_STRONG,
        max_name,
    );
    if clipped {
        let _tip = resp.on_hover_text(format!("{name} ({tier})"));
    }
}

fn night_market_card(ui: &Ui, rect: Rect, offer: &WeaponOffer, idx: usize) -> Option<String> {
    let id = ui.id().with(("store-nm", offer.offer_id.as_deref(), idx));
    let tier = offer.tier.as_deref().unwrap_or("Standard");
    let tier_tint = hex(offer.tier_color.as_deref()).unwrap_or(colour::TEXT_FAINT);
    if !offer.seen {
        return unopened_night_card(ui, rect, id, offer, (tier, tier_tint));
    }
    let resp = ui.interact(rect, id, Sense::hover());
    let name = offer.name.as_deref().unwrap_or("Weapon Skin");
    let price_str = offer.price.map_or_else(String::new, commas);
    let base_str = offer.base_price.map(commas);
    let pct = offer.discount_pct.unwrap_or(0);
    resp.widget_info(|| {
        let spoken = format!("{name}, {tier}, {pct}% off, {price_str} VP");
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, spoken)
    });
    let raise = hover_lift(ui.ctx(), id, resp.hovered());
    let still = motion::is_still(ui.ctx());
    let painter = ui.painter();
    paint::slab(painter, rect, colour::BG_RAISED, raise, still);

    let left = rect.left() + space::LG;
    let right = rect.right() - space::LG;
    draw_tier_label(painter, pos2(left, rect.top() + 15.0), tier, tier_tint);
    if pct > 0 {
        draw_discount_chip(painter, pos2(right, rect.top() + 15.0), pct);
    }

    let stage = Rect::from_min_max(
        pos2(rect.left() + space::LG, rect.top() + 30.0),
        pos2(rect.right() - space::LG, rect.bottom() - 32.0),
    );
    draw_weapon_art(ui.ctx(), painter, stage, offer);

    let bottom_y = rect.bottom() - 16.0;
    let mut price_left = draw_price(painter, pos2(right, bottom_y), &price_str, "VP");
    if let Some(base) = base_str.as_deref().filter(|b| *b != price_str) {
        let font = Face::Number.at(12.0);
        let struck = caps_text(
            painter,
            pos2(price_left - space::MD, bottom_y + 1.0),
            Align2::RIGHT_CENTER,
            base,
            font,
            colour::TEXT_FAINT,
        );
        painter.hline(
            (struck.left() - 1.0)..=(struck.right() + 1.0),
            struck.center().y,
            (1.0, colour::TEXT_FAINT),
        );
        price_left = struck.left();
    }
    let max_name = (price_left - left - space::MD).max(24.0);
    let clipped = draw_clipped_caps(
        painter,
        pos2(left, bottom_y),
        name,
        &Face::Display.at(14.0),
        colour::TEXT_STRONG,
        max_name,
    );
    if clipped {
        let _tip = resp.on_hover_text(format!("{name} ({tier}, -{pct}%)"));
    }
    None
}

fn unopened_night_card(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    offer: &WeaponOffer,
    (tier, tier_tint): (&str, Color32),
) -> Option<String> {
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            format!("Reveal unopened {tier} Night Market offer locally"),
        )
    });
    let lift = hover_lift(ui.ctx(), id, resp.hovered() || resp.has_focus());
    let still = motion::is_still(ui.ctx());
    let painter = ui.painter();
    paint::slab(painter, rect, colour::BG_RAISED, lift, still);
    // Thin top tier bar hints at the edition before flipping, matching the game.
    painter.rect_filled(
        Rect::from_min_size(rect.min, vec2(rect.width(), 2.0)),
        0,
        tier_tint.gamma_multiply(0.75f32.mul_add(1.0, 0.25 * lift)),
    );
    let inner = rect.shrink2(vec2(space::SM, space::SM));
    painter.rect_filled(inner, 0, colour::BG_INSET.gamma_multiply(0.55));
    draw_tier_label(
        painter,
        pos2(rect.left() + space::LG, rect.top() + 16.0),
        tier,
        tier_tint,
    );

    let mid = pos2(rect.center().x, rect.center().y + 4.0);
    let badge = Rect::from_center_size(pos2(mid.x, mid.y - 12.0), vec2(26.0, 18.0));
    paint::outline(
        painter,
        paint::slanted(badge, true, true),
        Stroke::new(
            1.5,
            tier_tint.gamma_multiply(0.55f32.mul_add(1.0, 0.4 * lift)),
        ),
    );
    let inner_badge = Rect::from_center_size(badge.center(), vec2(12.0, 8.0));
    painter.add(paint::slant(
        inner_badge,
        true,
        true,
        tier_tint.gamma_multiply(0.35f32.mul_add(1.0, 0.4 * lift)),
    ));
    let _cta = caps_text(
        painter,
        pos2(mid.x, mid.y + 12.0),
        Align2::CENTER_CENTER,
        "Click to Reveal",
        Face::Display.at(13.0),
        colour::TEXT_STRONG,
    );
    painter.text(
        pos2(mid.x, mid.y + 29.0),
        Align2::CENTER_CENTER,
        "Local preview only",
        Face::Body.at(size::LABEL),
        colour::TEXT_FAINT,
    );
    resp.clicked().then(|| offer.offer_id.clone()).flatten()
}

fn draw_tier_label(painter: &egui::Painter, at: egui::Pos2, tier: &str, tint: Color32) {
    let pip = Rect::from_center_size(pos2(at.x + 4.0, at.y), vec2(7.0, 9.0));
    painter.add(paint::slant(pip, true, true, tint));
    let _label = caps_text(
        painter,
        pos2(pip.right() + space::MD - 2.0, at.y),
        Align2::LEFT_CENTER,
        tier,
        Face::Display.at(size::MICRO),
        colour::TEXT_FAINT,
    );
}

fn draw_discount_chip(painter: &egui::Painter, right_center: egui::Pos2, pct: u32) {
    let text = format!("-{pct}%");
    let font = Face::Heavy.at(12.0);
    let text_w = caps_width(painter, &text, font.clone());
    let wide = space::LG.mul_add(1.5, text_w);
    let tall = 18.0;
    let chip = Rect::from_min_size(
        pos2(right_center.x - wide, right_center.y - tall / 2.0),
        vec2(wide, tall),
    );
    let fill = if pct >= 35 {
        colour::ALLY
    } else {
        colour::TEXT_STRONG
    };
    painter.add(paint::slant(chip, true, true, fill));
    let _pct = caps_text(
        painter,
        chip.center(),
        Align2::CENTER_CENTER,
        &text,
        font,
        colour::VOID,
    );
}

fn draw_weapon_art(ctx: &egui::Context, painter: &egui::Painter, stage: Rect, offer: &WeaponOffer) {
    if let Some(path) = offer.art.as_deref()
        && let Some(tex) = art::file(ctx, path)
    {
        draw_texture_fit(painter, &tex, stage);
        return;
    }
    let label = offer.weapon.as_deref().unwrap_or("Weapon");
    art_placeholder(painter, stage, label);
}

fn title_plate(painter: &egui::Painter, stage: Rect, title: &str) {
    let plate = Rect::from_center_size(
        stage.center(),
        vec2((stage.width() - space::XXL).max(40.0), 34.0),
    );
    painter.rect_filled(plate, 0, colour::BG);
    painter.hline(plate.x_range(), plate.top() + 0.5, (1.0, colour::LINE));
    painter.hline(plate.x_range(), plate.bottom() - 0.5, (1.0, colour::LINE));
    let max_w = (plate.width() - space::LG).max(20.0);
    let points = if caps_width(painter, title, Face::Heavy.at(18.0)) <= max_w {
        18.0
    } else {
        14.0
    };
    let clipped = fit_caps(painter, title, &Face::Heavy.at(points), max_w);
    let _drawn = caps_text(
        painter,
        plate.center(),
        Align2::CENTER_CENTER,
        &clipped,
        Face::Heavy.at(points),
        colour::TEXT_STRONG,
    );
}

fn art_placeholder(painter: &egui::Painter, stage: Rect, label: &str) {
    let frame = stage.shrink2(vec2(space::MD, space::MD));
    painter.rect_stroke(
        frame,
        0,
        Stroke::new(1.0, colour::LINE),
        egui::StrokeKind::Inside,
    );
    let _lbl = caps_text(
        painter,
        frame.center(),
        Align2::CENTER_CENTER,
        label,
        Face::Display.at(size::LABEL),
        colour::TEXT_FAINT,
    );
}

fn draw_texture_fit(painter: &egui::Painter, tex: &egui::TextureHandle, stage: Rect) {
    let size = tex.size_vec2();
    if size.x <= 0.0 || size.y <= 0.0 || stage.width() <= 1.0 || stage.height() <= 1.0 {
        return;
    }
    let scale = (stage.width() / size.x).min(stage.height() / size.y);
    let target = Rect::from_center_size(stage.center(), size * scale);
    let mut mesh = Mesh::with_texture(tex.id());
    mesh.add_rect_with_uv(
        target,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    painter.add(egui::Shape::mesh(mesh));
}

/// Draws right-aligned price + unit (`"5,500 KC"` or `"1,775 VP"`) and returns
/// the leftmost X edge so the title stays clear.
fn draw_price(painter: &egui::Painter, right_center: egui::Pos2, price: &str, unit: &str) -> f32 {
    if price.is_empty() {
        return right_center.x;
    }
    let unit_rect = caps_text(
        painter,
        pos2(right_center.x, right_center.y + 1.0),
        Align2::RIGHT_CENTER,
        unit,
        Face::Display.at(size::MICRO),
        colour::TEXT_DIM,
    );
    let num_rect = caps_text(
        painter,
        pos2(unit_rect.left() - space::SM, right_center.y),
        Align2::RIGHT_CENTER,
        price,
        Face::Heavy.at(16.0),
        colour::TEXT_STRONG,
    );
    num_rect.left()
}

fn draw_clipped_caps(
    painter: &egui::Painter,
    at: egui::Pos2,
    text: &str,
    font: &FontId,
    tint: Color32,
    max_width: f32,
) -> bool {
    let fitted = fit_caps(painter, text, font, max_width);
    let clipped = fitted != text;
    let _drawn = caps_text(
        painter,
        at,
        Align2::LEFT_CENTER,
        &fitted,
        font.clone(),
        tint,
    );
    clipped
}

fn fit_caps(painter: &egui::Painter, text: &str, font: &FontId, max_width: f32) -> String {
    if caps_width(painter, text, font.clone()) <= max_width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut len = chars.len();
    while len > 1 {
        len -= 1;
        let candidate = format!(
            "{}...",
            chars
                .get(..len)
                .unwrap_or_default()
                .iter()
                .collect::<String>()
                .trim_end()
        );
        if caps_width(painter, &candidate, font.clone()) <= max_width {
            return candidate;
        }
    }
    "...".to_owned()
}

fn hover_lift(ctx: &egui::Context, id: egui::Id, hovered: bool) -> f32 {
    ctx.animate_bool_with_time(id, hovered, motion::lasting(ctx, motion::INSTANT))
}

fn countdown(left_secs: f64) -> String {
    if !left_secs.is_finite() {
        return "<1M".to_owned();
    }
    let secs = left_secs.max(0.0) as u64;
    if secs >= 86_400 {
        let days = secs.div_euclid(86_400);
        let hours = secs.rem_euclid(86_400).div_euclid(3600);
        format!("{days}D {hours}H")
    } else if secs >= 3600 {
        let hours = secs.div_euclid(3600);
        let mins = secs.rem_euclid(3600).div_euclid(60);
        format!("{hours}H {mins}M")
    } else if secs >= 60 {
        format!("{}M", secs.div_euclid(60))
    } else {
        "<1M".to_owned()
    }
}

fn commas(value: u32) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len().div_euclid(3));
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx.is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::{commas, countdown};

    #[test]
    fn countdown_and_commas_format_cleanly() {
        assert_eq!(countdown(597_600.0), "6D 22H");
        assert_eq!(countdown(15_480.0), "4H 18M");
        assert_eq!(countdown(42.0 * 60.0), "42M");
        assert_eq!(countdown(25.0), "<1M");
        assert_eq!(commas(0), "0");
        assert_eq!(commas(875), "875");
        assert_eq!(commas(1775), "1,775");
        assert_eq!(commas(1_234_567), "1,234,567");
    }
}
