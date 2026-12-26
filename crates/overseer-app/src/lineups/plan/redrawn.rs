//! What to say and forget once a game update redraws a map.

use egui::{Align2, Sense, Ui, pos2, vec2};
use overseer_core::{Atlas, Plan};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{art, colour, size, space};

use crate::controls;
use crate::lineups::{Mode, View};

/// Which drawing of its minimap a map has. A game update can redraw one
/// under the same path.
pub(super) fn drawn(plan: &Plan) -> (Option<&str>, Option<u64>) {
    (plan.minimap.as_deref(), plan.changed.map(f64::to_bits))
}

/// What the picture of a minimap's plantable ground is kept as.
pub(super) const PLANTABLE: &str = "plantable";

/// Lets go of a minimap's kept picture once the file behind it is redrawn.
pub(super) fn drop_old(ctx: &egui::Context, plan: &Plan) {
    let (Some(path), now) = drawn(plan) else {
        return;
    };
    let id = egui::Id::new(("minimap-drawn", path));
    let was = ctx.data(|store| store.get_temp::<Option<u64>>(id));
    if was == Some(now) {
        return;
    }
    ctx.data_mut(|store| store.insert_temp(id, now));
    if was.is_some() {
        art::forget(ctx, path, PLANTABLE);
    }
}

pub(super) fn notice(ui: &mut Ui, atlas: &Atlas, view: &mut View, plan: &Plan) {
    let Some((key, said)) = redrawn_notice(atlas, view, plan) else {
        return;
    };
    ui.add_space(space::MD);
    let wide = 2.0f32.mul_add(-space::XL, ui.available_width()).max(240.0);
    ui.horizontal(|ui| {
        ui.add_space(space::XL);
        ui.vertical(|ui| {
            ui.set_width(wide);
            let (band, _) = ui.allocate_exact_size(vec2(wide, 30.0), Sense::hover());
            let painter = ui.painter();
            painter.add(crate::board::paint::slant(band, false, true, colour::WARN));
            let _drawn = caps_text(
                painter,
                pos2(band.left() + space::LG, band.center().y),
                Align2::LEFT_CENTER,
                &format!("{} Changed in a Game Update", plan.name),
                Face::Heavy.at(size::TITLE),
                colour::BG,
            );
            ui.add_space(space::SM);
            ui.label(
                egui::RichText::new(said)
                    .font(Face::Body.at(size::BODY))
                    .color(colour::TEXT_STRONG),
            );
            ui.add_space(space::SM);
            if controls::chip(ui, "Got It", true).clicked() {
                view.redraw_seen = Some(key);
            }
        });
    });
}

fn redrawn_notice(atlas: &Atlas, view: &View, plan: &Plan) -> Option<(String, String)> {
    if matches!(&view.mode, Mode::Draw(sketch) if sketch.scratch) {
        return None;
    }
    let at = plan.changed?;
    let key = format!("{} {at:.0}", plan.name);
    if view.redraws.redraws_seen.contains(&key) || view.redraw_seen.as_ref() == Some(&key) {
        return None;
    }
    let old: Vec<String> = atlas
        .lineups
        .iter()
        .filter(|l| l.map == plan.name && l.saved.is_some_and(|saved| saved < at))
        .map(|l| crate::lineups::draft::in_a_message(&l.title))
        .collect();
    let old: Vec<&str> = old.iter().map(String::as_str).collect();
    Some((key, redrawn_words(&plan.name, &old)?))
}

fn redrawn_words(map: &str, old: &[&str]) -> Option<String> {
    let named = match old {
        [] => return None,
        [one] => {
            return Some(format!(
                "Your lineup {one} was saved before {map} changed.\nCheck it still lands where it should."
            ));
        }
        [rest @ .., last] if old.len() <= 4 => format!("{} and {last}", rest.join(", ")),
        _ => format!(
            "{} and {} more",
            old.get(..3).unwrap_or(old).join(", "),
            old.len() - 3
        ),
    };
    Some(format!(
        "These {} lineups were saved before {map} changed: {named}.\nCheck each still lands where it should.",
        old.len()
    ))
}

#[cfg(test)]
mod tests {
    use crate::lineups::plan::View;
    use overseer_core::{Atlas, Lineup, Plan};

    #[test]
    fn a_title_written_from_the_right_reads_in_order() {
        let title = "\u{5d0}\u{5d1} \u{5d2}\u{5d3}";
        let atlas = Atlas {
            lineups: vec![Lineup {
                title: title.to_owned(),
                saved: Some(1.0),
                ..Lineup::default()
            }],
            ..Atlas::default()
        };
        let plan = Plan {
            changed: Some(2.0),
            ..Plan::default()
        };
        let (_, said) = super::redrawn_notice(&atlas, &View::default(), &plan).unwrap();
        assert!(
            said.contains("\u{5d2}\u{5d3}\u{a0}\u{5d0}\u{5d1}"),
            "{said}"
        );
    }
}
