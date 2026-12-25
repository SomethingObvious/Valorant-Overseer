use std::path::{Path, PathBuf};

use egui::{
    Align2, Color32, CursorIcon, Id, Key, Modifiers, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2,
};
use overseer_ui::fonts::Face;
use overseer_ui::{art, colour, size, space};

use super::player::icons::cross;

const ACROSS: usize = 3;

pub(super) const TALLEST: f32 = 0.6;

const KINDS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];

pub(super) const MOST: usize = 8;

const VIDEOS: [&str; 6] = ["mp4", "mov", "mkv", "webm", "avi", "m4v"];

fn is_one(path: &Path, kinds: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| kinds.contains(&e.to_ascii_lowercase().as_str()))
}

/// Adds what was dropped or chosen to a lineup's pictures, and returns what to
/// say about anything left out.
pub(super) fn add(images: &mut Vec<String>, files: Vec<Result<PathBuf, String>>) -> Option<String> {
    let (mut said, mut videos, mut others, mut over) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for file in files {
        let path = match file {
            Ok(path) => path,
            Err(why) => {
                said.push(format!("Windows couldn't hand over the pictures. {why}"));
                continue;
            }
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if is_one(&path, &VIDEOS) {
            videos.push(name.into_owned());
        } else if !is_one(&path, &KINDS) {
            others.push(name.into_owned());
        } else if images.len() >= MOST {
            over.push(name.into_owned());
        } else {
            images.push(path.to_string_lossy().into_owned());
        }
    }
    let full = format!("since a lineup holds up to {MOST} pictures.");
    for (names, one, many) in [
        (
            videos,
            "since it's a video. Put its path under Add a Clip.",
            "since they're videos. Put one's path under Add a Clip.",
        ),
        (
            others,
            "since it isn't a picture Overseer can use. Save it as a PNG or JPEG first.",
            "since they aren't pictures Overseer can use. Save them as PNG or JPEG first.",
        ),
        (over, &full, &full),
    ] {
        match names.as_slice() {
            [] => {}
            [name] => said.push(format!("{name} wasn't added, {one}")),
            [a, b] => said.push(format!("{a} and {b} weren't added, {many}")),
            [most @ .., last] => said.push(format!(
                "{}, and {last} weren't added, {many}",
                most.join(", ")
            )),
        }
    }
    (!said.is_empty()).then(|| said.join(" "))
}

pub(super) fn thumbnails(
    ui: &mut Ui,
    pictures: &[String],
    removable: bool,
) -> (Option<usize>, Option<usize>) {
    let gap = space::SM;
    let tile = gap.mul_add(-(ACROSS as f32 - 1.0), ui.available_width()) / ACROSS as f32;
    let (mut opened, mut removed) = (None, None);
    for (row, chunk) in pictures.chunks(ACROSS).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (column, path) in chunk.iter().enumerate() {
                let index = row * ACROSS + column;
                let (rect, response) =
                    ui.allocate_exact_size(vec2(tile, tile * 0.62), Sense::click());
                let response = response.on_hover_cursor(CursorIcon::PointingHand);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("Open picture {}", index + 1),
                    )
                });
                if ui.is_rect_visible(rect) {
                    tile_picture(ui, rect, path, response.hovered());
                }
                if removable {
                    let spot = Rect::from_center_size(
                        rect.right_top() + vec2(-14.0, 14.0),
                        vec2(24.0, 24.0),
                    );
                    let x = ui
                        .interact(
                            spot,
                            ui.id().with(("picture-remove", index)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    x.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            true,
                            format!("Remove picture {}", index + 1),
                        )
                    });
                    cross(ui.painter(), spot, x.hovered());
                    if x.clicked() {
                        removed = Some(index);
                    }
                }
                if response.clicked() && removed.is_none() {
                    opened = Some(index);
                }
            }
        });
    }
    (opened, removed)
}

pub(super) fn aspect(ctx: &egui::Context, path: &str) -> Option<f32> {
    art::file(ctx, path).map(|t| {
        let size = t.size_vec2();
        size.x / size.y.max(1.0)
    })
}

pub(super) fn column(ui: &mut Ui, pictures: &[String]) -> Option<usize> {
    let wide = ui.available_width();
    let tallest = ui.ctx().content_rect().height() * TALLEST;
    let mut opened = None;
    for (index, path) in pictures.iter().enumerate() {
        let shape = aspect(ui.ctx(), path).unwrap_or(16.0 / 9.0);
        let high = (wide / shape).min(tallest);
        let (row, response) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
        let rect = Rect::from_center_size(row.center(), vec2(high * shape, high));
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Open the picture")
        });
        if ui.is_rect_visible(rect) {
            tile_picture(ui, rect, path, response.hovered());
        }
        if response.clicked() {
            opened = Some(index);
        }
    }
    opened
}

/// Why a picture isn't drawn. Only a PNG can be, and saving makes one of any
/// other kind.
pub(super) fn absent(path: &str) -> &'static str {
    let file = Path::new(path);
    let png = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    match (file.is_file(), png) {
        (true, false) => "Shows Once Saved",
        (true, true) => "Can't Be Read",
        (false, _) => "Missing",
    }
}

fn tile_picture(ui: &Ui, rect: Rect, path: &str, hot: bool) {
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, colour::BG_INSET);
    match art::file(ui.ctx(), path) {
        Some(texture) => {
            painter.image(
                texture.id(),
                rect,
                cover(texture.size_vec2(), rect.size()),
                Color32::WHITE,
            );
        }
        None => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                absent(path),
                Face::Body.at(size::MICRO),
                colour::TEXT_FAINT,
            );
        }
    }
    if hot {
        painter.rect_stroke(
            rect,
            2.0,
            Stroke::new(1.5, colour::TEXT_STRONG),
            egui::StrokeKind::Inside,
        );
    }
}

fn cover(size: Vec2, tile: Vec2) -> Rect {
    let picture = size.x / size.y.max(1.0);
    let wanted = tile.x / tile.y.max(1.0);
    if picture > wanted {
        let share = wanted / picture;
        Rect::from_min_max(
            pos2((1.0 - share) / 2.0, 0.0),
            pos2(f32::midpoint(1.0, share), 1.0),
        )
    } else {
        let share = picture / wanted;
        Rect::from_min_max(
            pos2(0.0, (1.0 - share) / 2.0),
            pos2(1.0, f32::midpoint(1.0, share)),
        )
    }
}

/// The picture at `at` of `pictures` big in the middle of the window, with
/// an X in its corner and, when there are more, arrows either side and the
/// arrow keys to go between them. The X, a click on the backdrop or Escape
/// close it. Returns which one to show next frame, or nothing once closed.
pub(super) fn viewer(ctx: &egui::Context, pictures: &[String], at: usize) -> Option<usize> {
    let count = pictures.len();
    if count == 0 {
        return None;
    }
    let mut at = at.min(count - 1);
    let (back, on) = ctx.input_mut(|i| {
        (
            i.consume_key(Modifiers::NONE, Key::ArrowLeft),
            i.consume_key(Modifiers::NONE, Key::ArrowRight),
        )
    });
    if back {
        at = (at + count - 1) % count;
    }
    if on {
        at = (at + 1) % count;
    }
    let room = ctx.content_rect().shrink(48.0);
    let mut close = false;
    let shown = egui::Modal::new(Id::new("lineup-picture"))
        .frame(egui::Frame::NONE)
        .backdrop_color(Color32::from_black_alpha(220))
        .show(ctx, |ui| {
            let texture = pictures.get(at).and_then(|p| art::file(ui.ctx(), p));
            let size = texture
                .as_ref()
                .map_or(vec2(16.0, 9.0), egui::TextureHandle::size_vec2);
            let scale = (room.width() / size.x).min(room.height() / size.y);
            let (rect, _) = ui.allocate_exact_size(size * scale, Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 0, Color32::BLACK);
            if let Some(texture) = &texture {
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(texture.id(), rect, whole, Color32::WHITE);
            } else if let Some(path) = pictures.get(at) {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    absent(path),
                    Face::Body.at(size::BODY),
                    colour::TEXT_DIM,
                );
            }
            let spot =
                Rect::from_center_size(rect.right_top() + vec2(-26.0, 26.0), vec2(34.0, 34.0));
            let x = ui
                .interact(spot, Id::new("lineup-picture-close"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            x.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close the picture")
            });
            cross(ui.painter(), spot, x.hovered());
            close = x.clicked();
            if count > 1 {
                at = arrows(ui, rect, (at, count));
            }
        });
    (!(close || shown.should_close())).then_some(at)
}

/// The arrows either side of a picture in `rect`, and which of them it is,
/// like 2 / 5, under it. Returns which picture to show after a click.
fn arrows(ui: &Ui, rect: Rect, (at, count): (usize, usize)) -> usize {
    let mut next = at;
    for (left, step) in [(true, count - 1), (false, 1)] {
        let x = if left {
            rect.left() + 32.0
        } else {
            rect.right() - 32.0
        };
        let spot = Rect::from_center_size(pos2(x, rect.center().y), vec2(44.0, 44.0));
        let arrow = ui
            .interact(spot, Id::new(("lineup-picture-step", left)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        arrow.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                if left {
                    "Previous picture"
                } else {
                    "Next picture"
                },
            )
        });
        chevron(ui.painter(), spot, left, arrow.hovered());
        if arrow.clicked() {
            next = (at + step) % count;
        }
    }
    let label = pos2(rect.center().x, rect.bottom() - 18.0);
    ui.painter().text(
        label,
        Align2::CENTER_CENTER,
        format!("{} / {count}", at + 1),
        Face::Body.at(size::BODY),
        colour::TEXT_STRONG,
    );
    next
}

fn chevron(painter: &egui::Painter, rect: Rect, left: bool, hot: bool) {
    painter.circle_filled(
        rect.center(),
        rect.width() / 2.0,
        Color32::from_black_alpha(if hot { 230 } else { 160 }),
    );
    let ink = if hot {
        colour::TEXT_STRONG
    } else {
        colour::TEXT
    };
    let c = rect.center();
    let point = if left { -1.0 } else { 1.0 };
    let stroke = Stroke::new(2.5, ink);
    painter.line_segment(
        [c + vec2(-4.0 * point, -8.0), c + vec2(4.0 * point, 0.0)],
        stroke,
    );
    painter.line_segment(
        [c + vec2(4.0 * point, 0.0), c + vec2(-4.0 * point, 8.0)],
        stroke,
    );
}

#[cfg(test)]
mod tests {
    use super::{MOST, add};

    #[test]
    fn every_file_left_out_is_named() {
        let files = |names: &[&str]| names.iter().map(|n| Ok((*n).into())).collect();
        let mut images = Vec::new();
        assert_eq!(add(&mut images, files(&["a.png", "b.JPG"])), None);
        assert_eq!(images, ["a.png", "b.JPG"]);
        let said = add(&mut images, files(&["1.heic", "2.heic", "3.heic", "c.mp4"])).unwrap();
        assert!(
            said.contains("1.heic, 2.heic, and 3.heic weren't added"),
            "{said}"
        );
        assert!(
            said.contains("c.mp4 wasn't added, since it's a video"),
            "{said}"
        );
        images.resize(MOST, String::new());
        assert!(add(&mut images, files(&["d.png"])).is_some());
        assert_eq!(images.len(), MOST);
        let refused = add(&mut images, vec![Err("No path.".to_owned())]).unwrap();
        assert!(refused.ends_with("No path."), "{refused}");
    }
}
