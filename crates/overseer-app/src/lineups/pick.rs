use egui::{Align2, Rect, Sense, Stroke, Ui, pos2, vec2};
use overseer_core::{Ability, Atlas, Kit, Lineup};
use overseer_ui::fonts::Face;
use overseer_ui::text::caps_text;
use overseer_ui::{art, colour, size, space};

use super::areas;
use super::draft::{Draft, Place};
use super::faces::face;
use super::side::words;
use crate::controls::{self, Tone};

pub(super) const ANY: &str = "Any Agent";
pub(super) const SPIKE: &str = "Spike";
/// Who a wallbang is for. Its ability is the gun's class.
pub(super) const GUNS: &str = "Guns";
/// The classes a wallbang can be for, and the gun drawn for each.
pub(super) const CLASSES: [(&str, &str); 3] =
    [("Sniper", "Operator"), ("LMG", "Odin"), ("Rifle", "Vandal")];

const TILE: f32 = 38.0;
const ICON: f32 = 14.0;
const FOUND: usize = 12;
const GUN_TILE: egui::Vec2 = vec2(112.0, 64.0);

pub(super) fn agent(
    ui: &mut Ui,
    atlas: &Atlas,
    draft: &mut Draft,
    (main, default): (Option<&str>, &mut DefaultAgent<'_>),
) {
    if draft.choosing || draft.lineup.agent.is_empty() {
        choose(ui, atlas, draft, main);
        return;
    }
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("Agent, {}", draft.lineup.agent),
        )
    });
    let portrait = Rect::from_min_size(rect.min + vec2(0.0, 2.0), vec2(40.0, 40.0));
    face(ui.painter(), portrait, &draft.lineup.agent, 1.0, main);
    let _name = caps_text(
        ui.painter(),
        pos2(portrait.right() + space::LG, rect.center().y),
        Align2::LEFT_CENTER,
        &draft.lineup.agent,
        Face::Heavy.at(18.0),
        colour::TEXT_STRONG,
    );
    let button = Rect::from_min_size(
        pos2(rect.right() - 86.0, rect.center().y - 12.0),
        vec2(86.0, 24.0),
    );
    if ui
        .put(button, |ui: &mut Ui| {
            controls::button(ui, "Change", Tone::Plain, true)
        })
        .clicked()
    {
        draft.choosing = true;
        draft.find.clear();
    }
    if draft.lineup.agent != default.0 {
        let make = Rect::from_min_size(button.min - vec2(126.0, 0.0), vec2(118.0, 24.0));
        if ui
            .put(make, |ui: &mut Ui| {
                controls::button(ui, "Make Default", Tone::Plain, true)
            })
            .clicked()
        {
            *default.1 = Some(draft.lineup.agent.clone());
        }
    }
}

pub(super) type DefaultAgent<'a> = (&'a str, &'a mut Option<String>);

fn choose(ui: &mut Ui, atlas: &Atlas, draft: &mut Draft, main: Option<&str>) {
    let wide = ui.available_width();
    let _find = controls::field(ui, &mut draft.find, "Find an agent", wide);
    let find = draft.find.trim().to_lowercase();
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        let names = [ANY, SPIKE, GUNS]
            .into_iter()
            .chain(atlas.agents.iter().map(|k| k.name.as_str()));
        for name in names.filter(|n| find.is_empty() || n.to_lowercase().contains(&find)) {
            if tile(ui, name, draft.lineup.agent == name, main) {
                picked = Some(name.to_owned());
            }
        }
    });
    if let Some(name) = picked {
        let keeps = name == draft.lineup.agent
            || draft
                .lineup
                .ability
                .as_deref()
                .and_then(|a| owner_of(atlas, a))
                .is_some_and(|(k, _)| name == ANY || k.name == name);
        if !keeps {
            change_ability(&mut draft.lineup, None);
        }
        if name != SPIKE && draft.lineup.stand.is_none() {
            draft.placing = Place::Stand;
        }
        draft.lineup.agent = name;
        draft.choosing = false;
        draft.find.clear();
    }
}

pub(super) fn tile(ui: &mut Ui, agent: &str, on: bool, main: Option<&str>) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(TILE, TILE), Sense::click());
    let lit = if on || response.hovered() { 1.0 } else { 0.62 };
    face(ui.painter(), rect.shrink(2.0), agent, lit, main);
    if on {
        ui.painter().rect_stroke(
            rect,
            0,
            Stroke::new(2.0, colour::TEXT_STRONG),
            egui::StrokeKind::Inside,
        );
    }
    let response = response
        .on_hover_text(agent)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, agent));
    response.clicked()
}

pub(super) fn utility(ui: &mut Ui, atlas: &Atlas, draft: &mut Draft) {
    let any = draft.lineup.agent == ANY;
    let list: Vec<(&Kit, &Ability)> = if any {
        let wide = ui.available_width();
        let _find = controls::field(
            ui,
            &mut draft.find_ability,
            "Find an ability or ult, like Incendiary",
            wide,
        );
        let find = draft.find_ability.trim().to_lowercase();
        if find.is_empty() {
            let Some(picked) = draft
                .lineup
                .ability
                .as_deref()
                .and_then(|a| owner_of(atlas, a))
            else {
                words(
                    ui,
                    "Type to find any ability or ult in the game.",
                    colour::TEXT_FAINT,
                );
                return;
            };
            vec![picked]
        } else {
            every(atlas)
                .filter(|(k, a)| {
                    k.name.to_lowercase().contains(&find)
                        || a.name
                            .as_deref()
                            .is_some_and(|n| n.to_lowercase().contains(&find))
                })
                .take(FOUND)
                .collect()
        }
    } else {
        every(atlas)
            .filter(|(k, _)| k.name == draft.lineup.agent)
            .collect()
    };
    if list.is_empty() {
        words(ui, "Nothing by that name.", colour::TEXT_FAINT);
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for (kit, ability) in list {
            let name = ability.name.clone().unwrap_or_default();
            let label = if any {
                format!("{} {} {name}", kit.name, ability.key)
            } else {
                format!("{} {name}", ability.key)
            };
            let icon = ability
                .icon
                .as_deref()
                .and_then(|path| art::file_near(ui.ctx(), path, ICON));
            let on = draft.lineup.ability.as_deref() == Some(name.as_str());
            if controls::chip_with(ui, icon.as_ref(), &label, on).clicked() {
                change_ability(&mut draft.lineup, (!on).then_some(name));
            }
        }
    });
}

/// The three guns a wallbang can be for, each a tile with its picture.
pub(super) fn gun(ui: &mut Ui, draft: &mut Draft) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        for (class, weapon) in CLASSES {
            let on = draft.lineup.ability.as_deref() == Some(class);
            let (rect, response) = ui.allocate_exact_size(GUN_TILE, Sense::click());
            if ui.is_rect_visible(rect) {
                let painter = ui.painter();
                let fill = if on {
                    colour::BG_SELECTED
                } else if response.hovered() {
                    colour::BG_HOVER
                } else {
                    colour::BG_INSET
                };
                painter.rect_filled(rect, 0, fill);
                let ink = if on || response.hovered() {
                    colour::TEXT_STRONG
                } else {
                    colour::TEXT_DIM
                };
                let picture = Rect::from_min_max(
                    rect.min + vec2(space::MD, space::SM),
                    pos2(rect.right() - space::MD, rect.bottom() - 22.0),
                );
                super::faces::gun(painter, picture, (weapon, false), (ink, 0.0));
                let _class = caps_text(
                    painter,
                    pos2(rect.center().x, rect.bottom() - 12.0),
                    Align2::CENTER_CENTER,
                    class,
                    Face::Display.at(size::LABEL),
                    ink,
                );
                if on {
                    painter.rect_stroke(
                        rect,
                        0,
                        Stroke::new(2.0, colour::TEXT_STRONG),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            let response = response
                .on_hover_text(weapon)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, class)
            });
            if response.clicked() {
                change_ability(&mut draft.lineup, (!on).then(|| class.to_owned()));
            }
        }
    });
}

/// Another ability's points mean something else, except between two that only
/// have more places they land.
fn change_ability(lineup: &mut Lineup, to: Option<String>) {
    let was = std::mem::replace(&mut lineup.ability, to);
    if [&was, &lineup.ability]
        .iter()
        .any(|a| areas::spots(a.as_deref()).is_none())
    {
        lineup.points.clear();
    }
}

fn every(atlas: &Atlas) -> impl Iterator<Item = (&Kit, &Ability)> {
    atlas
        .agents
        .iter()
        .flat_map(|k| k.abilities.iter().map(move |a| (k, a)))
}

fn owner_of<'a>(atlas: &'a Atlas, ability: &str) -> Option<(&'a Kit, &'a Ability)> {
    every(atlas).find(|(_, a)| a.name.as_deref() == Some(ability))
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_agent_after_the_spike_starts_with_where_you_stand() {
        use egui_kittest::kittest::Queryable as _;
        let atlas = overseer_core::Atlas {
            agents: vec![overseer_core::Kit {
                name: "Sova".to_owned(),
                ..overseer_core::Kit::default()
            }],
            ..overseer_core::Atlas::default()
        };
        let mut draft = super::Draft::new("Ascent", Some(super::SPIKE));
        draft.placing = super::Place::Land;
        let mut shot = egui_kittest::Harness::builder().build_ui_state(
            move |ui, (ready, draft): &mut (bool, super::Draft)| {
                if *ready {
                    super::choose(ui, &atlas, draft, None);
                }
            },
            (false, draft),
        );
        overseer_ui::fonts::install_fonts(&shot.ctx);
        shot.state_mut().0 = true;
        shot.run();
        shot.get_by_label("Sova").click();
        shot.run();
        assert_eq!(shot.state().1.lineup.agent, "Sova");
        assert_eq!(shot.state().1.placing, super::Place::Stand);
    }

    #[test]
    fn only_more_landings_outlive_a_change_of_ability() {
        let after = |was: &str, to: &str| {
            let mut lineup = overseer_core::Lineup {
                ability: Some(was.to_owned()),
                points: vec![[0.5, 0.4], [0.5, 0.6]],
                ..overseer_core::Lineup::default()
            };
            super::change_ability(&mut lineup, Some(to.to_owned()));
            lineup.points.len()
        };
        assert_eq!(after("Trapwire", "Sky Smoke"), 0);
        assert_eq!(after("Sky Smoke", "High Tide"), 0);
        assert_eq!(after("Sky Smoke", "Dark Cover"), 2);
    }
}
