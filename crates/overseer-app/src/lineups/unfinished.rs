//! What isn't saved in Lineups yet, kept in a file so that it comes back
//! after a close, a crash, or a power cut.

use std::collections::BTreeMap;

use overseer_core::{Drawing, Lineup};
use serde::{Deserialize, Serialize};

use super::draft::Draft;
use super::{Lineups, Mode};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Unfinished {
    forms: Vec<Form>,
    drawings: BTreeMap<String, Vec<Drawing>>,
}

/// A lineup's form with its words as typed, since a time or a link may still
/// be half written.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Form {
    lineup: Lineup,
    new_id: Option<String>,

    source: String,
    from: String,
    to: String,
    volume: f32,
    notes: String,
    description: String,
    cut: Option<(String, f64)>,
    opened: serde_json::Value,

    before: Option<Lineup>,
}

impl From<&Draft> for Form {
    fn from(draft: &Draft) -> Self {
        Self {
            lineup: draft.lineup.clone(),
            new_id: draft.new_id.clone(),

            source: draft.source.clone(),
            from: draft.from.clone(),
            to: draft.to.clone(),
            volume: draft.volume,
            notes: draft.notes.clone(),
            description: draft.description.clone(),
            cut: draft.cut.clone(),
            opened: draft.in_doubt(),

            before: draft.before.clone(),
        }
    }
}

impl From<Form> for Draft {
    fn from(form: Form) -> Self {
        Self {
            new_id: form.new_id,

            clip_open: !form.source.is_empty(),
            notes_open: !form.notes.is_empty(),
            choosing: form.lineup.agent.is_empty(),
            source: form.source,
            from: form.from,
            to: form.to,
            volume: form.volume,
            notes: form.notes,
            description: form.description,
            cut: form.cut,
            opened: form.opened,
            before: form.before,
            ..Self::of(&form.lineup)
        }
    }
}

/// What changes in Lineups without a key or a click.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OnItsWay {
    /// Whether a lineup was sent to be saved and isn't answered.
    pub(crate) lineup: bool,
    /// The request that is out, which most often keeps a drawing.
    pub(crate) request: Option<u64>,
    /// How many pictures the open form has.
    pub(crate) pictures: usize,
}

impl Lineups {
    /// The open form, saves that came back, a save the backend hasn't
    /// answered, and shapes it hasn't kept.
    pub(crate) fn unfinished(&self) -> Unfinished {
        let open = match &self.view.mode {
            Mode::Edit(draft) if draft.started() => Some(draft),
            Mode::Browse | Mode::Edit(_) | Mode::Draw(_) => None,
        };
        let forms = open
            .into_iter()
            .map(|draft| &**draft)
            .chain(&self.view.failed)
            .chain(self.view.saving.as_deref())
            .map(Form::from)
            .collect();
        let mut drawings = self.view.drawings.unsaved.clone();
        if let Some((map, shapes)) = &self.view.drawings.out {
            drawings
                .entry(map.clone())
                .or_insert_with(|| shapes.clone());
        }
        Unfinished { forms, drawings }
    }

    /// Takes back what [`Self::unfinished`] gave, and says whether there is a
    /// form in it. Each one opens in Lineups once no other is open.
    pub(crate) fn take_back(&mut self, left: Unfinished) -> bool {
        for (map, shapes) in left.drawings {
            // This can be read long after launch, when a newer one is kept.
            if self.view.drawings.since_launch.contains(&map) {
                let said = format!(
                    "Your new drawing of {map} was kept, and the one from last time was left out."
                );
                self.view.said = Some((said, false));
            } else {
                self.view.drawings.unsent(Some((map, shapes)));
            }
        }
        let some = !left.forms.is_empty();
        self.view.failed.extend(left.forms.into_iter().map(|form| {
            let mut draft = Draft::from(form);
            draft.refused = Some(
                "Overseer closed before this lineup was saved. Save it now, or cancel it."
                    .to_owned(),
            );
            draft
        }));
        some
    }

    pub(crate) fn on_its_way(&self) -> OnItsWay {
        let pictures = match &self.view.mode {
            Mode::Edit(draft) => draft.lineup.images.len(),
            Mode::Browse | Mode::Draw(_) => 0,
        };
        OnItsWay {
            lineup: self.view.saving.is_some(),
            request: self.view.pending.map(|(id, _)| id),
            pictures,
        }
    }

    /// Puts a picture or a clip that fills the window away.
    pub(crate) fn leave_fullscreen(&mut self) {
        self.view.viewing = None;
        if let Some(player) = &mut self.view.player {
            player.shrink();
        }
    }

    #[cfg(test)]
    pub(crate) fn view_picture(&mut self) {
        self.view.viewing = Some((vec!["a.png".to_owned()], 0));
    }
}

#[cfg(test)]
impl Unfinished {
    pub(crate) fn any(&self) -> bool {
        !self.forms.is_empty() || !self.drawings.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::{Draft, Lineups, Mode};

    #[test]
    fn every_form_and_drawing_comes_back() {
        let mut before = Lineups::default();
        assert!(!before.unfinished().any());
        let named = |title: &str| {
            let mut draft = Draft::new("Ascent", Some("Viper"));
            title.clone_into(&mut draft.lineup.title);
            draft.give_id();
            Box::new(draft)
        };
        let mut open = named("Open");
        "2:3".clone_into(&mut open.from);
        "https://localhost/clip".clone_into(&mut open.source);
        "jump throw".clone_into(&mut open.notes);
        before.view.mode = Mode::Edit(open);
        before.view.failed = vec![*named("Refused")];
        before.view.saving = Some(named("Saving"));
        before
            .view
            .drawings
            .unsent(Some(("Bind".to_owned(), vec![super::Drawing::default()])));

        let left = before.unfinished();
        let text = serde_json::to_string(&left).unwrap();
        let mut after = Lineups::default();
        assert!(after.take_back(left));
        let again = serde_json::to_string(&after.unfinished()).unwrap();
        assert_eq!(again, text, "with the ids they are saved under");
        for title in ["Open", "Refused", "Saving"] {
            after.view.reopen_failed();
            let Mode::Edit(draft) = std::mem::take(&mut after.view.mode) else {
                panic!("{title} didn't come back");
            };
            assert_eq!(draft.lineup.title, title);
            assert!(draft.refused.is_some());
        }
        assert_eq!(after.view.map.as_deref(), Some("Ascent"));
    }

    #[test]
    fn a_saved_lineup_that_was_changed_is_still_unfinished() {
        let mut draft = Draft::of(&overseer_core::Lineup {
            id: Some("a".to_owned()),
            stand: Some([0.4, 0.7]),
            ..overseer_core::Lineup::default()
        });
        draft.lineup.stand = Some([0.6, 0.7]);
        let mut before = Lineups::default();
        before.view.mode = Mode::Edit(Box::new(draft));
        let mut after = Lineups::default();
        assert!(after.take_back(before.unfinished()));
        after.view.reopen_failed();
        assert!(after.unfinished().any());
    }

    #[test]
    fn a_drawing_from_last_time_doesnt_replace_a_newer_one() {
        let mut before = Lineups::default();
        for map in ["Ascent", "Bind"] {
            before
                .view
                .drawings
                .drew(map.to_owned(), vec![super::Drawing::default()]);
        }
        let mut after = Lineups::default();
        after.view.drawings.drew("Ascent".to_owned(), Vec::new());
        after.view.drawings.unsaved.clear();
        after.take_back(before.unfinished());
        assert!(after.view.drawings.unsaved.keys().eq(["Bind"]));
        assert!(after.view.said.is_some());
    }

    #[test]
    fn a_picture_that_fills_the_window_is_put_away() {
        let mut screen = Lineups::default();
        screen.view_picture();
        assert!(screen.fullscreen());
        screen.leave_fullscreen();
        assert!(!screen.fullscreen());
    }
}
