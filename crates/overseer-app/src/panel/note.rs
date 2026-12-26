//! The box for your own note about somebody, and the tags offered for it.

use egui::{Align2, Rect, RichText, Sense, Ui, pos2, vec2};
use overseer_core::Player;
use overseer_ui::fonts::Face;
use overseer_ui::text::{caps_text, caps_width};
use overseer_ui::{colour, size, space};

use super::subheading;
use crate::board::{self, Side};
use crate::notes::{self, Notes};

pub(super) fn notes(ui: &mut Ui, player: &Player, store: &mut Notes, side: Side) -> bool {
    let Some(id) = player.puuid.as_deref() else {
        return false;
    };
    let opened = egui::Id::new(("note-open", id));
    let mut note = store.get(id);
    if note.is_empty() && !ui.data(|d| d.get_temp::<bool>(opened)).unwrap_or(false) {
        if invite(ui).clicked() {
            write_note(ui.ctx(), id);
            // The box has to be there in the frame that gives it the keyboard.
            ui.ctx().request_discard("a note was opened");
        }
        return false;
    }
    subheading(ui, "Your Notes", colour::TEXT_DIM);
    let mut text = note.text.clone();
    // The tag line keeps its raw text in egui's scratch space while it has
    // focus, because tidying "toxic," into "toxic" under the cursor eats the
    // comma that was just typed.
    let key = egui::Id::new(("tags", id));
    let mut tags = ui
        .data(|d| d.get_temp::<String>(key))
        // A file read late can have added some.
        .filter(|line| notes::parse_tags(line) == note.tags)
        .unwrap_or_else(|| notes::tags_line(&note.tags));
    let (mut touched, mut retagged) = (false, false);
    let (mut done, mut writing) = (false, false);
    ui.horizontal(|ui| {
        ui.add_space(space::LG);
        // To the same edge as the heading's rule, measured from where the
        // box starts rather than from what is left after the spacing.
        let width = (ui.max_rect().right() - space::LG - ui.cursor().left()).max(120.0);
        ui.vertical(|ui| {
            let prose = inset(
                ui,
                egui::TextEdit::multiline(&mut text)
                    .id(egui::Id::new(("note-text", id)))
                    .desired_width(width)
                    .desired_rows(2)
                    .font(Face::Body.at(size::BODY))
                    .hint_text(hint("What you want to remember about them")),
            );
            ui.add_space(space::SM);
            let labels = inset(
                ui,
                egui::TextEdit::singleline(&mut tags)
                    .id(egui::Id::new(("note-tags", id)))
                    .desired_width(width)
                    .font(Face::Body.at(size::MICRO))
                    .hint_text(hint("Tags, with commas. The first shows on their row")),
            );
            let have = notes::parse_tags(&tags);
            let (picked, choosing) = offers(ui, player, store, (&have, side));
            // A pick is saved at once, because the box it goes into may never
            // have had the keyboard, so it would never lose it and never
            // save.
            let picked_one = picked.is_some();
            if let Some(tag) = picked {
                let mut all = have;
                all.push(tag);
                tags = notes::tags_line(&all);
            }
            // An empty note shows as the invite, so without this clearing an
            // old one takes the box away in the middle of the edit.
            writing = prose.has_focus() || labels.has_focus() || choosing;
            retagged = labels.changed() || picked_one;
            touched = prose.changed() || retagged;
            done = prose.lost_focus() || labels.lost_focus() || picked_one;
        });
    });
    if touched || done {
        note.text = text;
        // A file read late can have brought in more than the line may hold.
        if retagged {
            note.tags = notes::parse_tags(&tags);
        }
        // A hidden name comes as their agent's or as Player 3, which says
        // less than a Riot ID already here.
        let name = player.display_name();
        if name.contains('#') || !note.name.contains('#') {
            name.clone_into(&mut note.name);
        }
        store.set(id, note);
    }
    ui.data_mut(|d| d.insert_temp(opened, writing));
    if done {
        ui.data_mut(|d| d.remove::<String>(key));
    } else if touched {
        ui.data_mut(|d| d.insert_temp(key, tags));
    }
    done
}

fn inset(ui: &mut Ui, edit: egui::TextEdit<'_>) -> egui::Response {
    let ground = ui.painter().add(egui::Shape::Noop);
    let response =
        ui.add(edit.frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6))));
    let rect = response.rect;
    ui.painter()
        .set(ground, egui::Shape::rect_filled(rect, 0, colour::BG_INSET));
    if response.has_focus() {
        ui.painter().rect_filled(
            Rect::from_min_size(
                pos2(rect.left(), rect.bottom() - 2.0),
                vec2(rect.width(), 2.0),
            ),
            0,
            colour::TEXT_STRONG,
        );
    }
    response
}

/// The tag picked, and whether the keyboard is on one of them.
fn offers(
    ui: &mut Ui,
    player: &Player,
    store: &Notes,
    (have, side): (&[String], Side),
) -> (Option<String>, bool) {
    let offers = offered(player, store, have);
    let (mut picked, mut choosing) = (None, false);
    if !offers.is_empty() {
        ui.add_space(space::SM);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(space::SM, space::SM);
            for offer in &offers {
                let read = player
                    .auto_tags
                    .iter()
                    .find(|t| t.tag.as_ref() == Some(offer));
                let chip = suggestion(ui, offer, read, side);
                choosing |= chip.has_focus();
                if chip.clicked() {
                    picked = Some(offer.clone());
                }
            }
        });
    }
    (picked, choosing)
}

/// The tags worth offering, less the ones they have.
fn offered(player: &Player, store: &Notes, have: &[String]) -> Vec<String> {
    if have.len() >= notes::MOST_TAGS {
        return Vec::new();
    }
    let mut seen = have.to_vec();
    player
        .auto_tags
        .iter()
        .filter_map(|t| t.tag.clone())
        .chain(store.common_tags(6))
        .filter(|tag| {
            let kept = notes::parse_tags(tag);
            let new = kept.iter().any(|t| !seen.contains(t));
            seen.extend(kept);
            new
        })
        .take(8)
        .collect()
}

fn suggestion(
    ui: &mut Ui,
    tag: &str,
    read: Option<&overseer_core::AutoTag>,
    side: Side,
) -> egui::Response {
    let font = Face::Display.at(size::MICRO);
    let label = format!("+ {tag}");
    let wide = 2.0f32.mul_add(space::MD, caps_width(ui.painter(), &label, font.clone()));
    let (rect, response) = ui.allocate_exact_size(vec2(wide, 18.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Add the tag {tag}"))
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.add(board::paint::slant(rect, false, true, colour::BG_HOVER));
        }
        board::paint::chip_outline(painter, rect, colour::TEXT_FAINT);
        let _drawn = caps_text(
            painter,
            pos2(rect.left() + space::MD - 1.0, rect.center().y),
            Align2::LEFT_CENTER,
            &label,
            font,
            if response.hovered() {
                colour::TEXT_STRONG
            } else {
                colour::TEXT_DIM
            },
        );
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    match read {
        Some(read) => {
            response.on_hover_ui(|ui| board::tip::auto(ui, read, board::paint::win(side)))
        }
        None => response.on_hover_text("One you have used before. A click adds it."),
    }
}

pub(crate) fn write_note(ctx: &egui::Context, id: &str) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(("note-open", id)), true));
    ctx.memory_mut(|m| m.request_focus(egui::Id::new(("note-text", id))));
}

fn invite(ui: &mut Ui) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), space::XL), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Write a note"));
    if ui.is_rect_visible(rect) {
        let tint = if response.hovered() {
            colour::TEXT_STRONG
        } else {
            colour::TEXT_DIM
        };
        ui.painter().text(
            pos2(rect.left() + space::LG, rect.center().y),
            Align2::LEFT_CENTER,
            "+ Write a Note",
            Face::Body.at(size::MICRO),
            tint,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn hint(text: &str) -> RichText {
    RichText::new(text)
        .color(colour::HINT)
        .font(Face::Body.at(size::MICRO))
}

#[cfg(test)]
mod tests {
    use crate::board::Side;
    use crate::notes::{Note, Notes};
    use egui::Ui;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;
    use overseer_core::Player;

    #[test]
    fn a_suggested_tag_can_be_picked_with_the_keyboard() {
        let player = Player {
            puuid: Some("a".to_owned()),
            auto_tags: vec![overseer_core::AutoTag {
                tag: Some("odin".to_owned()),
                ..overseer_core::AutoTag::default()
            }],
            ..Player::default()
        };
        let mut harness = Harness::builder()
            .with_size(egui::vec2(300.0, 500.0))
            .build_ui_state(
                |ui, (ready, store): &mut (bool, Notes)| {
                    if *ready {
                        let _done = super::notes(ui, &player, store, Side::Enemy);
                    }
                },
                (false, Notes::default()),
            );
        overseer_ui::fonts::install_fonts(&harness.ctx);
        harness.run();
        harness.state_mut().0 = true;
        super::write_note(&harness.ctx, "a");
        harness.run();
        harness.key_press(egui::Key::Tab);
        harness.run();
        harness.key_press(egui::Key::Tab);
        harness.run();
        assert!(harness.query_by_label("Add the tag odin").is_some());
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert_eq!(harness.state().1.get("a").tags, ["odin"]);
    }

    #[test]
    fn an_emptied_note_goes_back_to_the_invite() {
        let player = Player {
            puuid: Some("a".to_owned()),
            ..Player::default()
        };
        let mut store = Notes::default();
        store.set(
            "a",
            Note {
                text: "Smurf".to_owned(),
                ..Note::default()
            },
        );
        let mut harness = Harness::builder()
            .with_size(egui::vec2(300.0, 500.0))
            .build_ui_state(
                |ui, (ready, store): &mut (bool, Notes)| {
                    if *ready {
                        let _done = super::notes(ui, &player, store, Side::Enemy);
                    }
                },
                (false, store),
            );
        overseer_ui::fonts::install_fonts(&harness.ctx);
        harness.state_mut().0 = true;
        harness.run();
        let invited = |h: &Harness<'_, _>| h.query_by_label_contains("Write a note").is_some();
        let typing = |h: &Harness<'_, (bool, Notes)>| h.ctx.text_edit_focused();
        harness
            .ctx
            .memory_mut(|m| m.request_focus(egui::Id::new(("note-text", "a"))));
        harness.run();
        harness.state_mut().1.set("a", Note::default());
        harness.run();
        assert!(
            !invited(&harness) && typing(&harness),
            "still writing in it"
        );
        harness.key_press(egui::Key::Escape);
        harness.run();
        assert!(invited(&harness), "emptied and left");
        super::write_note(&harness.ctx, "a");
        harness.run();
        assert!(
            !invited(&harness) && typing(&harness),
            "opened with the keyboard"
        );
        harness.key_press(egui::Key::Escape);
        harness.run();
        harness.get_by_label_contains("Write a note").click();
        harness.run();
        assert!(typing(&harness), "a click on the invite does the same");
    }

    #[test]
    fn what_you_type_about_somebody_is_kept() {
        let player = Player {
            puuid: Some("p1".to_owned()),
            name: Some("Tenzei#0505".to_owned()),
            ..Player::default()
        };
        // More than the line may hold, as after a file that was read late.
        let tags: Vec<_> = (0..10).map(|n| format!("t{n}")).collect();
        let mut store = Notes::default();
        store.set(
            "p1",
            Note {
                tags: tags.clone(),
                ..Note::default()
            },
        );

        let mut harness = Harness::builder()
            .with_size(egui::vec2(320.0, 300.0))
            .build_ui_state(
                move |ui: &mut Ui, state: &mut (bool, Notes)| {
                    if state.0 {
                        super::notes(ui, &player, &mut state.1, Side::Enemy);
                    }
                },
                (false, store),
            );
        overseer_ui::fonts::install_fonts(&harness.ctx);
        harness
            .ctx
            .set_style_of(egui::Theme::Dark, overseer_ui::style());
        harness.run();
        harness.state_mut().0 = true;
        harness.run();

        harness.get_by_role(Role::MultilineTextInput).focus();
        harness.run();
        harness
            .get_by_role(Role::MultilineTextInput)
            .type_text("instalocks");
        harness.run();
        assert_eq!(harness.state().1.get("p1").text, "instalocks");
        assert_eq!(harness.state().1.get("p1").tags, tags);
    }

    #[test]
    fn offers_are_new_tags_there_is_room_for() {
        let player: Player = serde_json::from_value(serde_json::json!({
            "autoTags": [{ "tag": "Entry" }, { "tag": "OP" }, { "tag": "op" }]
        }))
        .expect("a player");
        let store = Notes::default();
        let have = |n: usize| (0..n).map(|i| format!("t{i}")).collect::<Vec<_>>();
        assert_eq!(
            super::offered(&player, &store, &["entry".to_owned()]),
            ["OP"]
        );
        assert_eq!(super::offered(&player, &store, &have(7)).len(), 2);
        assert!(super::offered(&player, &store, &have(8)).is_empty());
    }
}
