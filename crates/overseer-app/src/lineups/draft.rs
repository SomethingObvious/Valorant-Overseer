//! The form that adds or edits a lineup.

use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};

use overseer_core::Lineup;

use super::clip::{clock, length};
use super::form;
use super::pick::{GUNS, SPIKE};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Place {
    #[default]
    Stand,
    Land,
    More,
    Point(usize),
}

/// Where a lineup's pins are.
#[derive(Debug, Clone)]
pub(super) struct Pins {
    stand: Option<[f32; 2]>,
    land: Option<[f32; 2]>,
    points: Vec<[f32; 2]>,
}

impl Pins {
    pub(super) fn of(lineup: &Lineup) -> Self {
        Self {
            stand: lineup.stand,
            land: lineup.land,
            points: lineup.points.clone(),
        }
    }

    pub(super) fn put(&self, lineup: &mut Lineup) {
        (lineup.stand, lineup.land) = (self.stand, self.land);
        lineup.points.clone_from(&self.points);
    }
}

/// A pin being dragged.
#[derive(Debug, Clone)]
pub(super) struct Hold {
    pub(super) place: Place,
    /// Where the pins were as the drag began. Every frame starts from these,
    /// so an ability's limits never add up over a drag.
    pub(super) base: Pins,
    /// Where the pins were before the press, for one that is cut off.
    pub(super) before: Pins,
    /// How far from the press the middle of the pin is, so that taking hold
    /// of it doesn't move it.
    pub(super) off: egui::Vec2,
    /// Whether it is a new throw and not a pin being moved.
    pub(super) thrown: bool,
}

static FORMS: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Default)]
pub(super) struct Draft {
    /// Tells this form apart from every other one opened since launch.
    pub(super) form: u64,
    pub(super) lineup: Lineup,
    /// The id a new lineup is saved under, kept so that saving it again
    /// after a lost answer replaces it.
    pub(super) new_id: Option<String>,

    /// Why the last save of it was refused.
    pub(super) refused: Option<String>,
    pub(super) placing: Place,
    pub(super) grab: Option<Hold>,
    pub(super) source: String,
    pub(super) from: String,
    pub(super) to: String,
    pub(super) volume: f32,
    pub(super) notes: String,
    pub(super) description: String,
    pub(super) find: String,
    pub(super) find_ability: String,
    pub(super) choosing: bool,
    pub(super) clip_open: bool,
    pub(super) notes_open: bool,
    pub(super) measure: Measure,
    pub(super) cut: Option<(String, f64)>,
    /// The clip the backend has, as typed, or null for none. Only its link is
    /// left once a save came back.
    pub(super) opened: serde_json::Value,
    /// A saved lineup as it was when its form opened.
    pub(super) before: Option<Lineup>,
    pub(super) discard: Option<crate::controls::Armed>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Measure {
    pub(super) length: Option<f64>,
    pub(super) of: String,
    pub(super) asking: bool,
    pub(super) failed: Option<String>,
    pub(super) wanted: bool,
    pub(super) held: Option<((f64, f64), f32)>,
    pub(super) last: Option<f64>,
    pub(super) file: Option<String>,
    pub(super) fetching: bool,
}

impl Measure {
    /// Asks again for what was still on its way when its form was closed.
    pub(super) fn resume(&mut self) {
        if self.asking {
            *self = Self {
                wanted: true,
                ..Self::default()
            };
        }
        self.fetching = false;
    }
}

impl Draft {
    pub(super) fn new(map: &str, agent: Option<&str>) -> Self {
        Self {
            form: FORMS.fetch_add(1, Ordering::Relaxed),
            lineup: Lineup {
                map: map.to_owned(),
                agent: agent.unwrap_or_default().to_owned(),
                side: Some("attack".to_owned()),
                ..Lineup::default()
            },
            volume: 100.0,
            choosing: agent.is_none(),
            ..Self::default()
        }
    }

    /// Whether leaving the form would lose something.
    pub(super) fn started(&self) -> bool {
        if let Some(before) = &self.before {
            let clip = self.clip();
            return self.sent() != *before || !(clip.is_null() || clip == self.opened);
        }
        self.lineup.stand.is_some()
            || self.lineup.land.is_some()
            || !self.lineup.images.is_empty()
            || [
                &self.lineup.title,
                &self.notes,
                &self.source,
                &self.description,
            ]
            .iter()
            .any(|t| !t.trim().is_empty())
    }

    pub(super) fn of(lineup: &Lineup) -> Self {
        let clip = lineup.clip.clone().unwrap_or_default();
        let cut = clip
            .file
            .clone()
            .map(|file| (file, length(&clip).unwrap_or(form::LONGEST)));
        let mut draft = Self {
            form: FORMS.fetch_add(1, Ordering::Relaxed),
            lineup: Lineup {
                clip: None,
                notes: None,
                ..lineup.clone()
            },
            placing: if lineup.stand.is_some() {
                Place::Land
            } else {
                Place::Stand
            },
            source: clip.source.unwrap_or_default(),
            from: clip.from.map(clock).unwrap_or_default(),
            to: clip.to.map(clock).unwrap_or_default(),
            volume: clip.volume.map_or(100.0, |v| v as f32),
            notes: lineup.notes.clone().unwrap_or_default(),
            description: lineup.description.clone().unwrap_or_default(),
            clip_open: lineup.clip.is_some(),
            notes_open: lineup.notes.is_some(),
            cut,
            ..Self::default()
        };
        draft.opened = draft.clip();
        draft.before = Some(draft.sent());
        draft
    }

    /// The id it is saved under, which a new one has once it was sent.
    pub(super) fn id(&self) -> Option<&String> {
        self.lineup.id.as_ref().or(self.new_id.as_ref())
    }

    pub(super) fn sent(&self) -> Lineup {
        let notes = self.notes.trim();
        let description = self.description.trim();
        let title = self.lineup.title.trim();
        Lineup {
            id: self.id().cloned(),
            notes: (!notes.is_empty()).then(|| notes.to_owned()),
            description: (!description.is_empty()).then(|| description.to_owned()),
            title: if title.is_empty() {
                self.named()
            } else {
                title.to_owned()
            },
            ..self.lineup.clone()
        }
    }

    pub(super) fn give_id(&mut self) {
        if self.id().is_none() {
            let words = format!("{} {}", self.lineup.agent, self.sent().title).to_lowercase();
            let name: Vec<&str> = words
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect();
            let name: String = name.join("-").chars().take(48).collect();
            let random = RandomState::new().hash_one(self.form);
            self.new_id = Some(format!("{name}-{random:016x}"));
        }
    }

    pub(super) fn named(&self) -> String {
        let what = if self.lineup.agent == SPIKE {
            "Spike Plant".to_owned()
        } else if self.lineup.agent == GUNS {
            self.lineup
                .ability
                .as_ref()
                .map_or_else(|| "Wallbang".to_owned(), |gun| format!("{gun} Wallbang"))
        } else {
            self.lineup
                .ability
                .clone()
                .unwrap_or_else(|| format!("{} Lineup", self.lineup.agent))
        };
        match self.lineup.site.as_deref() {
            Some(site) => format!("{site} Site {what}"),
            None => what,
        }
    }

    pub(super) fn missing(&self) -> Option<&'static str> {
        if self.lineup.agent == SPIKE {
            return self
                .lineup
                .land
                .is_none()
                .then_some("Click the map where the Spike is planted.");
        }
        match (
            self.lineup.agent.is_empty(),
            self.lineup.stand.is_some(),
            self.lineup.land.is_some(),
        ) {
            (_, false, _) => Some("Click the map where you stand to throw it."),
            (_, true, false) => Some("Click the map where it lands."),
            (true, true, true) => Some("Pick the agent who throws it, or Any Agent."),
            (false, true, true) => None,
        }
    }

    /// The clip as typed. One with no source asks the backend to take the
    /// clip off.
    pub(super) fn typed_clip(&self) -> serde_json::Value {
        if self.source.trim().is_empty() {
            return serde_json::json!({ "source": "" });
        }
        serde_json::json!({
            "source": self.source.trim(),
            "from": self.from.trim(),
            "to": self.to.trim(),
            "volume": self.volume.round(),
        })
    }

    /// Whether saving it has a clip cut.
    pub(super) fn cuts(&self) -> bool {
        !self.source.trim().is_empty() && (self.cut.is_none() || self.typed_clip() != self.opened)
    }

    /// Whether saving it cuts a clip that `saved` doesn't have. After a refused
    /// save the form itself no longer knows which clip is saved.
    pub(super) fn cuts_anew(&self, saved: &Lineup) -> bool {
        self.cuts() && (self.cut.is_none() || self.typed_clip() != Self::of(saved).typed_clip())
    }

    /// The title it is saved with, to put in a sentence.
    pub(super) fn called(&self) -> String {
        in_a_message(&self.sent().title)
    }

    /// The clip to send, or null to leave the one on disk alone.
    pub(super) fn clip(&self) -> serde_json::Value {
        let taken_off = self.source.trim().is_empty() && self.opened.is_object();
        if taken_off || self.cuts() {
            self.typed_clip()
        } else {
            serde_json::Value::Null
        }
    }

    /// What stays of `opened` once a save went out, since the backend may have
    /// written it even when no answer came.
    pub(super) fn in_doubt(&self) -> serde_json::Value {
        serde_json::json!({ "source": self.opened.get("source") })
    }

    pub(super) fn same_source(&self) -> bool {
        self.opened
            .get("source")
            .and_then(serde_json::Value::as_str)
            == Some(self.source.trim())
    }
}

/// A title to put in a sentence. One read from the right is kept on one line,
/// since a wrap inside it would put its end first.
pub(super) fn in_a_message(title: &str) -> String {
    let set = overseer_ui::bidi::in_order(title);
    if set == title {
        set
    } else {
        set.replace(' ', "\u{a0}")
    }
}

#[cfg(test)]
mod tests {
    use super::Draft;
    use overseer_core::{Clip, Lineup};

    #[test]
    fn a_title_from_the_right_stays_on_one_line() {
        let (first, second) = ("\u{05E9}\u{05DC}", "\u{05D0}\u{05D1}");
        assert_eq!(
            super::in_a_message(&format!("{first} {second}")),
            format!("{second}\u{a0}{first}")
        );
        assert_eq!(super::in_a_message("A Main"), "A Main");
    }

    #[test]
    fn a_new_lineup_is_saved_again_under_the_same_id() {
        let mut draft = Draft::new("Ascent", Some("KAY/O"));
        draft.lineup.title = "A Main \u{e9}!".to_owned();
        draft.give_id();
        let id = draft.sent().id.unwrap();
        assert!(id.starts_with("kay-o-a-main-"), "{id}");
        assert!(
            id.len() <= 81
                && id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        );
        draft.lineup.title = "B Main".to_owned();
        draft.give_id();
        assert_eq!(draft.sent().id, Some(id));
        let mut other = Draft::new("Ascent", Some("KAY/O"));
        other.lineup.title = "B Main".to_owned();
        other.give_id();
        assert_ne!(other.sent().id, draft.sent().id);
    }

    #[test]
    fn an_untouched_form_is_nothing_to_lose() {
        let saved = Lineup {
            id: Some("a".to_owned()),
            title: "A Main".to_owned(),
            stand: Some([0.4, 0.7]),
            clip: Some(Clip {
                source: Some("https://localhost/v".to_owned()),
                from: Some(1.0),
                to: Some(5.0),
                ..Clip::default()
            }),
            ..Lineup::default()
        };
        let mut draft = Draft::of(&saved);
        assert!(!draft.started());
        draft.notes = "Jump throw".to_owned();
        assert!(draft.started());
        draft.notes.clear();
        draft.source.clear();
        assert!(draft.started(), "the clip was taken off");
    }
}
