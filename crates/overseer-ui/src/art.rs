//! Riot's portraits, killfeed crops, cards, map strips and rank emblems, bound
//! into the binary and decoded on first use.
//!
//! An agent or a map newer than the build is drawn from Riot's art the
//! backend fetches, cut to the same sizes and frames the bound art was.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use egui::{Context, TextureHandle, TextureOptions};

use crate::art_assets::{CARDS, KILLFEED, MAPS, PORTRAITS, RANKS};

/// The square portrait for an agent, or `None` for one newer than this build,
/// which callers draw as a plate with its initial.
#[must_use]
pub fn agent(ctx: &Context, name: &str) -> Option<TextureHandle> {
    named(ctx, "agent", &PORTRAITS, name).or_else(|| {
        fetched(ctx, Kind::Agent, "agent", name, |dir, key| {
            raw(dir, "agents", key).map(|full| portrait(&full))
        })
    })
}

/// The killfeed crop for an agent, two wide by one tall and tight on the face.
#[must_use]
pub fn killfeed(ctx: &Context, name: &str) -> Option<TextureHandle> {
    named(ctx, "killfeed", &KILLFEED, name).or_else(|| {
        fetched(ctx, Kind::Agent, "killfeed", name, |dir, key| {
            killfeed_from(raw(dir, "killfeed", key), raw(dir, "agents", key))
        })
    })
}

/// An agent's card for the top of the panel, eyes to chin at 2.4 to 1, since
/// the 256 pixel killfeed crop goes soft stretched that wide.
#[must_use]
pub fn card(ctx: &Context, name: &str) -> Option<TextureHandle> {
    named(ctx, "card", &CARDS, name).or_else(|| {
        fetched(ctx, Kind::Agent, "card", name, |dir, key| {
            raw(dir, "agents", key).map(|full| card_from(&full))
        })
    })
}

/// The guns a wallbang can be for, bound so they show at once, cut to
/// their edges and 256 pixels wide.
const GUNS: [(&str, &[u8]); 3] = [
    ("odin", include_bytes!("../assets/guns/odin.png")),
    ("operator", include_bytes!("../assets/guns/operator.png")),
    ("vandal", include_bytes!("../assets/guns/vandal.png")),
];

/// Where each bound gun's weight sits in its picture, as a share of its
/// width and height: the middle of its opacity, measured off the files.
const GUN_CORES: [(&str, [f32; 2]); 3] = [
    ("odin", [0.5818, 0.3873]),
    ("operator", [0.647, 0.408]),
    ("vandal", [0.5908, 0.3304]),
];

/// Where a gun's weight sits in its picture, the middle for one not bound.
#[must_use]
pub fn weapon_core(name: &str) -> [f32; 2] {
    let key = slug(name);
    GUN_CORES
        .iter()
        .find(|(known, _)| *known == key)
        .map_or([0.5, 0.5], |(_, core)| *core)
}

/// A weapon's picture, bound or fetched from valorant-api through the
/// backend. The bound ones keep mipmaps, since the map draws them small.
#[must_use]
pub fn weapon(ctx: &Context, name: &str) -> Option<TextureHandle> {
    let key = slug(name);
    if let Some((_, bytes)) = GUNS.iter().find(|(known, _)| *known == key) {
        let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        return cached_with(ctx, &format!("weapon:{key}"), options, || decode(bytes));
    }
    fetched(ctx, Kind::Weapon, "weapon", name, |dir, key| {
        raw(dir, "weapons", key)
    })
}

/// A bound gun as a white shape on clear, for drawing small and tinted.
#[must_use]
pub fn weapon_shape(ctx: &Context, name: &str) -> Option<TextureHandle> {
    let key = slug(name);
    let (_, bytes) = GUNS.iter().find(|(known, _)| *known == key)?;
    let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    cached_with(ctx, &format!("weapon-shape:{key}"), options, || {
        let mut image = decode(bytes)?;
        for pixel in &mut image.pixels {
            *pixel = egui::Color32::from_white_alpha(pixel.a());
        }
        Some(image)
    })
}

/// A map's band of art, for behind the header.
#[must_use]
pub fn map(ctx: &Context, name: &str) -> Option<TextureHandle> {
    named(ctx, "map", &MAPS, name).or_else(|| {
        fetched(ctx, Kind::Map, "map", name, |dir, key| {
            raw(dir, "maps", key)
        })
    })
}

/// What the backend is asked for art of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// An agent: their portrait and killfeed art.
    Agent,
    /// A map: its band of art.
    Map,
    /// A weapon: its picture.
    Weapon,
}

impl Kind {
    /// The name the backend knows it by.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Map => "map",
            Self::Weapon => "weapon",
        }
    }
}

static FETCHED: OnceLock<PathBuf> = OnceLock::new();

/// A kind of art and its name, as the backend is asked for it.
pub type Asked = (Kind, String);

/// When each name may be asked for again: never while an ask is out or
/// after one worked.
type Again = BTreeMap<Asked, f64>;

/// What is waiting to be handed over, and when each name may be asked for again.
static WANTED: Mutex<(Vec<Asked>, Again)> = Mutex::new((Vec::new(), BTreeMap::new()));

/// How long a failed ask waits before the same art is asked for again.
const ASK_AGAIN: f64 = 60.0;

const LOOK_AGAIN: f64 = 3.0;

/// Says where fetched art is kept, once, before anything is drawn.
pub fn set_fetched_dir(dir: PathBuf) {
    let _first = FETCHED.set(dir);
}

/// The agents and maps newer than this build whose art was looked for,
/// each handed over once, for the app to ask the backend for.
#[must_use]
pub fn wanted() -> Vec<Asked> {
    WANTED
        .lock()
        .map(|mut wanted| std::mem::take(&mut wanted.0))
        .unwrap_or_default()
}

/// The backend couldn't get this art, or its answer was lost, so it may be
/// asked for again a minute after `now`.
pub fn failed(asked: Asked, now: f64) {
    if let Ok(mut wanted) = WANTED.lock() {
        wanted.1.insert(asked, now + ASK_AGAIN);
    }
}

fn fetched(
    ctx: &Context,
    kind: Kind,
    use_: &str,
    name: &str,
    make: impl FnOnce(&Path, &str) -> Option<egui::ColorImage>,
) -> Option<TextureHandle> {
    let key = slug(name);
    let dir = FETCHED.get().filter(|_| !key.is_empty())?;
    let looked = egui::Id::new(("art-looked", use_, &key));
    let now = ctx.input(|i| i.time);
    let due = ctx
        .data(|store| store.get_temp::<f64>(looked))
        .is_none_or(|at| now - at >= LOOK_AGAIN);
    let found = cached(ctx, &format!("{use_}-fetched:{key}"), || {
        due.then(|| make(dir, &key)).flatten()
    });
    if found.is_none() && due {
        ctx.data_mut(|store| store.insert_temp(looked, now));
        if let Ok(mut wanted) = WANTED.lock() {
            let asked = (kind, key);
            if wanted.1.get(&asked).is_none_or(|again| now >= *again) {
                wanted.1.insert(asked.clone(), f64::INFINITY);
                wanted.0.push(asked);
            }
        }
    }
    found
}

fn raw(dir: &Path, kind: &str, key: &str) -> Option<egui::ColorImage> {
    std::fs::read(dir.join(kind).join(format!("{key}.png")))
        .ok()
        .and_then(|bytes| decode(&bytes))
}

/// The bound portraits' 64 pixel square from Riot's 1024 pixel portrait:
/// trimmed to what shows, shrunk to fit and centred.
fn portrait(full: &egui::ColorImage) -> egui::ColorImage {
    const SIDE: usize = 64;
    let shown = trimmed(full);
    let [wide, high] = shown.size;
    let size = thumbnail_size([wide, high], SIDE);
    let small = resized(&shown, size);
    let mut tile = egui::ColorImage::filled([SIDE, SIDE], egui::Color32::TRANSPARENT);
    let at = [
        (SIDE - size[0]).div_euclid(2),
        (SIDE - size[1]).div_euclid(2),
    ];
    for y in 0..size[1] {
        for x in 0..size[0] {
            tile[(at[0] + x, at[1] + y)] = small[(x, y)];
        }
    }
    tile
}

fn thumbnail_size([wide, high]: [usize; 2], side: usize) -> [usize; 2] {
    if wide <= side && high <= side {
        return [wide.max(1), high.max(1)];
    }
    let aspect = wide as f64 / high.max(1) as f64;
    let closest = |exact: f64, off: &dyn Fn(f64) -> f64| {
        let (low, up) = (exact.floor(), exact.ceil());
        let pick = if off(up) < off(low) { up } else { low };
        (pick as usize).max(1)
    };
    let edge = side as f64;
    if aspect <= 1.0 {
        [closest(edge * aspect, &|n| (aspect - n / edge).abs()), side]
    } else {
        [side, closest(edge / aspect, &|n| (aspect - edge / n).abs())]
    }
}

/// The bound cards' frame from Riot's portrait: eyes to chin at 2.4 to 1,
/// from 250 down on the 1024 pixel portrait, 512 wide.
fn card_from(full: &egui::ColorImage) -> egui::ColorImage {
    let square = resized(full, [1024, 1024]);
    resized(&cropped(&square, [0, 250], [1024, 427]), [512, 213])
}

/// Riot's killfeed art, or, where Riot's is too small, the same 2 to 1
/// frame cut from the portrait, the way two of the bound ones were.
fn killfeed_from(
    feed: Option<egui::ColorImage>,
    full: Option<egui::ColorImage>,
) -> Option<egui::ColorImage> {
    match (feed, full) {
        (Some(feed), _) if feed.size[0] >= 256 => Some(feed),
        (feed, Some(full)) => {
            let square = resized(&full, [1024, 1024]);
            Some(resized(
                &cropped(&square, [0, 220], [1024, 512]),
                [256, 128],
            ))
            .or(feed)
        }
        (feed, None) => feed,
    }
}

fn trimmed(image: &egui::ColorImage) -> egui::ColorImage {
    let [wide, high] = image.size;
    let shows = |x: usize, y: usize| image[(x, y)].a() > 0;
    let rows: Vec<usize> = (0..high)
        .filter(|&y| (0..wide).any(|x| shows(x, y)))
        .collect();
    let columns: Vec<usize> = (0..wide)
        .filter(|&x| (0..high).any(|y| shows(x, y)))
        .collect();
    match (rows.first(), rows.last(), columns.first(), columns.last()) {
        (Some(&top), Some(&bottom), Some(&left), Some(&right)) => {
            cropped(image, [left, top], [right + 1 - left, bottom + 1 - top])
        }
        _ => image.clone(),
    }
}

fn cropped(image: &egui::ColorImage, at: [usize; 2], size: [usize; 2]) -> egui::ColorImage {
    let at = [at[0].min(image.size[0]), at[1].min(image.size[1])];
    let size = [
        size[0].min(image.size[0] - at[0]),
        size[1].min(image.size[1] - at[1]),
    ];
    let mut out = egui::ColorImage::filled(size, egui::Color32::TRANSPARENT);
    for y in 0..size[1] {
        for x in 0..size[0] {
            out[(x, y)] = image[(at[0] + x, at[1] + y)];
        }
    }
    out
}

fn resized(picture: &egui::ColorImage, size: [usize; 2]) -> egui::ColorImage {
    let bytes: Vec<u8> = picture
        .pixels
        .iter()
        .flat_map(egui::Color32::to_array)
        .collect();
    let fit = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).max(1);
    let Some(source) =
        image::RgbaImage::from_raw(fit(picture.size[0]), fit(picture.size[1]), bytes)
    else {
        return picture.clone();
    };
    let out = image::imageops::resize(
        &source,
        fit(size[0]),
        fit(size[1]),
        image::imageops::FilterType::Lanczos3,
    );
    egui::ColorImage::from_rgba_premultiplied(size, out.as_raw())
}

/// The emblem for a tier, if it is one Riot has an emblem for.
#[must_use]
pub fn rank(ctx: &Context, tier: u32) -> Option<TextureHandle> {
    texture(ctx, &format!("rank:{tier}"), emblem(tier)?)
}

/// A tier's emblem blurred and white with [`GLOW_PAD`] of room each side, for
/// the caller to tint as the light behind it.
#[must_use]
pub fn rank_glow(ctx: &Context, tier: u32) -> Option<TextureHandle> {
    let bytes = emblem(tier)?;
    cached(ctx, &format!("rank-glow:{tier}"), || {
        decode(bytes).map(|e| bloom(&e))
    })
}

fn emblem(tier: u32) -> Option<&'static [u8]> {
    RANKS
        .iter()
        .find(|(known, _)| *known == tier)
        .map(|(_, bytes)| *bytes)
}

/// Makes every emblem and its glow on a thread at startup, because blurring
/// ten of them on first use drops frames while the lobby animates in.
pub fn warm(ctx: &Context) {
    let ctx = ctx.clone();
    let _warming = std::thread::Builder::new()
        .name("overseer-art".to_owned())
        .spawn(move || {
            for (tier, _bytes) in RANKS {
                let _emblem = rank(&ctx, tier);
                let _glow = rank_glow(&ctx, tier);
            }
        });
}

/// How far the glow reaches past the emblem on every side, in the emblem's
/// pixels.
pub const GLOW_PAD: usize = 48;

fn bloom(emblem: &egui::ColorImage) -> egui::ColorImage {
    const RADIUS: usize = 14;
    let [w, h] = emblem.size;
    let (width, height) = (w + 2 * GLOW_PAD, h + 2 * GLOW_PAD);
    let mut alpha = vec![0.0_f32; width * height];
    for (row, source) in alpha
        .chunks_mut(width)
        .skip(GLOW_PAD)
        .zip(emblem.pixels.chunks(w))
    {
        for (to, pixel) in row.iter_mut().skip(GLOW_PAD).zip(source) {
            *to = f32::from(pixel.a()) / 255.0;
        }
    }
    for _pass in 0..3 {
        blur_rows(&mut alpha, width, RADIUS);
        let mut down = transpose(&alpha, width);
        blur_rows(&mut down, height, RADIUS);
        alpha = transpose(&down, height);
    }
    let pixels = alpha
        .iter()
        .map(|a| egui::Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0).round() as u8))
        .collect();
    egui::ColorImage::new([width, height], pixels)
}

fn blur_rows(values: &mut [f32], width: usize, radius: usize) {
    let span = (2 * radius + 1) as f32;
    for row in values.chunks_mut(width) {
        let sums: Vec<f32> = std::iter::once(0.0)
            .chain(row.iter().scan(0.0, |total, v| {
                *total += v;
                Some(*total)
            }))
            .collect();
        let sum = |at: usize| sums.get(at).copied().unwrap_or(0.0);
        for (j, out) in row.iter_mut().enumerate() {
            let (from, to) = (j.saturating_sub(radius), (j + radius + 1).min(width));
            *out = (sum(to) - sum(from)) / span;
        }
    }
}

fn transpose(values: &[f32], width: usize) -> Vec<f32> {
    (0..width)
        .flat_map(|x| values.iter().skip(x).step_by(width).copied())
        .collect()
}

const LOGO: &[u8] = include_bytes!("../assets/logo.png");

/// The mark as the window icon for the taskbar and Alt Tab, in place of
/// egui's own logo.
#[must_use]
pub fn logo_icon() -> Option<egui::IconData> {
    let image = decode(LOGO)?;
    let [width, height] = image.size;
    Some(egui::IconData {
        rgba: image
            .pixels
            .iter()
            .flat_map(egui::Color32::to_srgba_unmultiplied)
            .collect(),
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
    })
}

/// How much taller than the capitals beside it the mark is drawn in a
/// title bar, centred on them.
pub const MARK_OVER_CAPS: f32 = 1.4;

/// The mark cut to its own edges, for drawing inside the window.
#[must_use]
pub fn mark(ctx: &Context) -> Option<TextureHandle> {
    texture(ctx, "mark", include_bytes!("../assets/mark.png"))
}

/// The Spike as Riot draws it on the Standard mode's icon, for a lineup that
/// is only the Spike, planted.
const SPIKE: &[u8] = include_bytes!("../assets/spike.png");

/// The Spike's icon, white on clear, for the caller to tint. It is drawn far
/// smaller than it is, so it keeps mipmaps to stay sharp.
#[must_use]
pub fn spike(ctx: &Context) -> Option<TextureHandle> {
    let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    cached_with(ctx, "spike", options, || decode(SPIKE))
}

/// Where the middle of the Spike's core is in its icon, as a share of its
/// width and height, measured off the hexagon's edges.
pub const SPIKE_CORE: [f32; 2] = [63.9 / 128.0, 49.85 / 128.0];

fn named(ctx: &Context, kind: &str, table: &[(&str, &[u8])], name: &str) -> Option<TextureHandle> {
    let key = slug(name);
    let bytes = table
        .iter()
        .find(|(known, _)| *known == key)
        .map(|(_, bytes)| *bytes)?;
    texture(ctx, &format!("{kind}:{key}"), bytes)
}

/// A picture from a local file, for the player cards the backend fetches. A
/// file that fails is remembered, or it would be read again every frame.
#[must_use]
pub fn file(ctx: &Context, path: &str) -> Option<TextureHandle> {
    let failed = egui::Id::new(("art-failed", path));
    if ctx.data(|store| store.get_temp::<bool>(failed)).is_some() {
        return None;
    }
    let found = cached(ctx, &format!("file:{path}"), || {
        std::fs::read(path).ok().and_then(|bytes| decode(&bytes))
    });
    if found.is_none() {
        ctx.data_mut(|store| store.insert_temp(failed, true));
    }
    found
}

/// The pixels of a local picture, for code that reads them rather than draws
/// them. Decoded once and kept, a file that fails included.
#[must_use]
pub fn file_pixels(ctx: &Context, path: &str) -> Option<std::sync::Arc<egui::ColorImage>> {
    let id = egui::Id::new(("art-pixels", path));
    if let Some(kept) =
        ctx.data(|store| store.get_temp::<Option<std::sync::Arc<egui::ColorImage>>>(id))
    {
        return kept;
    }
    let image = std::fs::read(path)
        .ok()
        .and_then(|bytes| decode(&bytes))
        .map(std::sync::Arc::new);
    ctx.data_mut(|store| store.insert_temp(id, image.clone()));
    image
}

/// Only the pixels of a local picture that `keep` picks, in white, and the
/// rest clear, for lighting part of a picture in a colour of its own. `name`
/// tells apart two picks from the same file.
#[must_use]
pub fn file_where(
    ctx: &Context,
    path: &str,
    name: &str,
    keep: fn(egui::Color32) -> bool,
) -> Option<TextureHandle> {
    let failed = egui::Id::new(("art-failed", name, path));
    if ctx.data(|store| store.get_temp::<bool>(failed)).is_some() {
        return None;
    }
    let found = cached(ctx, &format!("file-where:{name}:{path}"), || {
        let image = std::fs::read(path).ok().and_then(|bytes| decode(&bytes))?;
        let pixels = image
            .pixels
            .iter()
            .map(|p| {
                if keep(*p) {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::TRANSPARENT
                }
            })
            .collect();
        Some(egui::ColorImage::new(image.size, pixels))
    });
    if found.is_none() {
        ctx.data_mut(|store| store.insert_temp(failed, true));
    }
    found
}

/// Writes a picture to a PNG file, for a map somebody exports.
///
/// # Errors
///
/// When the file can't be created or written.
pub fn save_png(path: &Path, image: &egui::ColorImage) -> std::io::Result<()> {
    let [width, height] = image.size;
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(
        file,
        u32::try_from(width).map_err(std::io::Error::other)?,
        u32::try_from(height).map_err(std::io::Error::other)?,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = image
        .pixels
        .iter()
        .flat_map(egui::Color32::to_srgba_unmultiplied)
        .collect();
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&bytes))
        .map_err(std::io::Error::other)
}

/// Riot's default player card, for a row whose player has no card of their own.
#[must_use]
pub fn default_card(ctx: &Context) -> Option<TextureHandle> {
    texture(
        ctx,
        "default-card",
        include_bytes!("../assets/default-card.png"),
    )
}

/// Some agent's portrait picked by `seed`, for the blacked out figure of a
/// player who has not picked yet, so five of them are not one shape.
#[must_use]
pub fn stand_in_portrait(ctx: &Context, seed: u64) -> Option<TextureHandle> {
    pick(ctx, "agent", &PORTRAITS, seed)
}

fn pick(ctx: &Context, kind: &str, table: &[(&str, &[u8])], seed: u64) -> Option<TextureHandle> {
    let count = u64::try_from(table.len()).ok()?.max(1);
    let (name, bytes) = table.get(usize::try_from(seed % count).ok()?)?;
    texture(ctx, &format!("{kind}:{name}"), bytes)
}

fn slug(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

fn texture(ctx: &Context, key: &str, bytes: &[u8]) -> Option<TextureHandle> {
    cached(ctx, key, || decode(bytes))
}

fn cached(
    ctx: &Context,
    key: &str,
    make: impl FnOnce() -> Option<egui::ColorImage>,
) -> Option<TextureHandle> {
    cached_with(ctx, key, TextureOptions::LINEAR, make)
}

fn cached_with(
    ctx: &Context,
    key: &str,
    options: TextureOptions,
    make: impl FnOnce() -> Option<egui::ColorImage>,
) -> Option<TextureHandle> {
    let id = egui::Id::new(("art", key));
    if let Some(handle) = ctx.data(|store| store.get_temp::<TextureHandle>(id)) {
        return Some(handle);
    }
    let handle = ctx.load_texture(key, make()?, options);
    ctx.data_mut(|store| store.insert_temp(id, handle.clone()));
    Some(handle)
}

/// One PNG as RGBA, or `None` for anything but 8 bit RGB or RGBA, which
/// callers draw as a fallback plate.
fn decode(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // The map strips are 64 colour palette images, 9 KB each instead of 300
    // as RGBA.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buffer.truncate(info.buffer_size());
    let size = [info.width as usize, info.height as usize];
    match info.color_type {
        png::ColorType::Rgba => Some(egui::ColorImage::from_rgba_unmultiplied(size, &buffer)),
        png::ColorType::Rgb => Some(egui::ColorImage::from_rgb(size, &buffer)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CARDS, GUNS, KILLFEED, Kind, MAPS, PORTRAITS, RANKS, SPIKE, agent, decode, save_png,
        set_fetched_dir, wanted,
    };

    /// A stand-in for Riot's 1024 pixel portrait: clear, with an opaque
    /// figure 400 wide and 800 tall off to one side.
    fn a_portrait() -> egui::ColorImage {
        let mut full = egui::ColorImage::filled([1024, 1024], egui::Color32::TRANSPARENT);
        for y in 100..900 {
            for x in 300..700 {
                full[(x, y)] = egui::Color32::from_rgb(200, 120, 40);
            }
        }
        full
    }

    #[test]
    fn a_new_agent_is_asked_for_once_and_drawn_once_fetched() {
        let dir = std::env::temp_dir().join(format!("overseer-art-{}", std::process::id()));
        set_fetched_dir(dir.clone());
        let ctx = egui::Context::default();
        assert!(agent(&ctx, "New/Comer").is_none());
        assert_eq!(wanted(), vec![(Kind::Agent, "newcomer".to_owned())]);
        assert!(agent(&ctx, "New/Comer").is_none());
        assert!(wanted().is_empty(), "asked for once");

        std::fs::create_dir_all(dir.join("agents")).unwrap();
        save_png(&dir.join("agents").join("newcomer.png"), &a_portrait()).unwrap();
        let later = egui::RawInput {
            time: Some(10.0),
            ..egui::RawInput::default()
        };
        let mut frame = ctx.run_ui(later, |_| {});
        frame.textures_delta.clear();
        let drawn = agent(&ctx, "New/Comer").map(|t| t.size());
        drop(std::fs::remove_dir_all(&dir));
        assert_eq!(drawn, Some([64, 64]));
    }

    #[test]
    fn every_bound_picture_decodes() {
        for table in [&PORTRAITS[..], &KILLFEED[..], &CARDS[..], &MAPS[..]] {
            for (name, bytes) in table {
                assert!(decode(bytes).is_some(), "{name} did not decode");
            }
        }
        for (tier, bytes) in RANKS {
            assert!(decode(bytes).is_some(), "tier {tier} did not decode");
        }
        assert!(decode(SPIKE).is_some(), "the Spike did not decode");
        for (gun, bytes) in GUNS {
            assert!(decode(bytes).is_some(), "the {gun} did not decode");
        }
    }
}
