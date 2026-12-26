//! Notes on players, the things no API knows, like "instalocks Reyna", and
//! on your own games.
//!
//! A player's notes are kept by account id because names change and repeat,
//! and a game's by its match id. Both are plain JSON in the install's own
//! directory, so they can be read and deleted by hand.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Note {
    pub(crate) text: String,
    pub(crate) tags: Vec<String>,
    pub(crate) name: String,
}

impl Note {
    pub(crate) fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.tags.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Notes {
    entries: BTreeMap<String, Note>,
}

impl Notes {
    pub(crate) fn get(&self, puuid: &str) -> Note {
        self.entries.get(puuid).cloned().unwrap_or_default()
    }

    pub(crate) fn text(&self, puuid: &str) -> Option<&str> {
        self.entries
            .get(puuid)
            .map(|n| n.text.trim())
            .filter(|t| !t.is_empty())
    }

    pub(crate) fn tag(&self, puuid: &str) -> Option<&str> {
        self.entries
            .get(puuid)
            .and_then(|n| n.tags.first())
            .map(String::as_str)
    }

    pub(crate) fn common_tags(&self, limit: usize) -> Vec<String> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for tag in self.entries.values().flat_map(|n| n.tags.iter()) {
            *counts.entry(tag.as_str()).or_default() += 1;
        }
        let mut counts: Vec<_> = counts.into_iter().collect();
        counts.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        counts
            .into_iter()
            .take(limit)
            .map(|(t, _)| t.to_owned())
            .collect()
    }

    pub(crate) fn has(&self, puuid: &str) -> bool {
        self.entries.get(puuid).is_some_and(|n| !n.is_empty())
    }

    pub(crate) fn set(&mut self, puuid: &str, note: Note) {
        if note.is_empty() {
            self.entries.remove(puuid);
        } else {
            self.entries.insert(puuid.to_owned(), note);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum About {
    Players,
    Games,
}

pub(crate) fn path(root: &Path, about: About) -> PathBuf {
    root.join(".overseer").join(match about {
        About::Players => "notes.json",
        About::Games => "game-notes.json",
    })
}

pub(crate) fn load(root: &Path, about: About) -> Notes {
    crate::settings::read_or_set_aside(&path(root, about))
}

/// Reads the file again if it couldn't be read before, under what was
/// written since, and says whether it did. Where both have a note on the
/// same player, both are kept, with the old one last so that the cursor in an
/// open box stays where it is. One that was read at launch already has been
/// open to change since, so the file's copy of it is left out.
pub(crate) fn read_again(root: &Path, about: About, notes: &mut Notes) -> bool {
    let Some((used, read)) = crate::settings::read_again::<Notes>(&path(root, about)) else {
        return false;
    };
    for (id, mut old) in read.entries {
        if used.entries.contains_key(&id) {
            continue;
        }
        if let Some(new) = notes.entries.get_mut(&id) {
            if !old.text.is_empty() && old.text != new.text {
                if !new.text.is_empty() {
                    new.text.push('\n');
                }
                new.text.push_str(&old.text);
            }
            old.tags.retain(|tag| !new.tags.contains(tag));
            new.tags.append(&mut old.tags);
        } else {
            notes.entries.insert(id, old);
        }
    }
    true
}

pub(crate) fn save(root: &Path, about: About, notes: &Notes) -> bool {
    crate::settings::write(&path(root, about), notes)
}

pub(crate) const MOST_TAGS: usize = 8;

/// Splits a line of comma separated tags, lowercased and trimmed so
/// "Instalock" and "instalock " are one tag, and keeps the first 8.
pub(crate) fn parse_tags(line: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in line.split(',') {
        let tag = raw.trim().to_lowercase();
        if tag.is_empty() || out.iter().any(|t| t == &tag) {
            continue;
        }
        out.push(tag);
        if out.len() == MOST_TAGS {
            break;
        }
    }
    out
}

pub(crate) fn tags_line(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| shown_tag(tag))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn shown_tag(tag: &str) -> String {
    tag.split(' ')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                if overseer_ui::text::no_capital(first) {
                    return word.to_owned();
                }
                let upper: String = first.to_uppercase().collect();
                if upper.to_lowercase() == first.to_string() {
                    upper + letters.as_str()
                } else {
                    word.to_owned()
                }
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{About, Note, Notes, load, read_again, save};

    #[test]
    fn tags_alone_are_worth_keeping() {
        let mut notes = Notes::default();
        notes.set(
            "p1",
            Note {
                tags: vec!["duo".to_owned()],
                ..Note::default()
            },
        );
        assert!(notes.has("p1"));
    }

    #[test]
    fn notes_held_at_launch_come_back_under_the_new_ones() {
        let root = std::env::temp_dir().join(format!("overseer-notes-held-{}", std::process::id()));
        let file = root.join(".overseer").join("notes.json");
        let one = |text: &str| Note {
            text: text.to_owned(),
            ..Note::default()
        };
        let mut old = Notes::default();
        old.set("both", one("instalocks Reyna"));
        old.set("old", one("good calls"));
        assert!(save(&root, About::Players, &old));

        let mut options = std::fs::OpenOptions::new();
        std::os::windows::fs::OpenOptionsExt::share_mode(options.read(true), 0);
        let scanner = options.open(&file).unwrap();
        let mut notes = load(&root, About::Players);
        assert!(save(&root, About::Players, &notes), "nothing was written");
        notes.set("both", one("plays Jett now"));
        read_again(&root, About::Players, &mut notes);
        assert!(!save(&root, About::Players, &notes));
        drop(scanner);
        read_again(&root, About::Players, &mut notes);
        assert_eq!(notes.get("both").text, "plays Jett now\ninstalocks Reyna");
        assert_eq!(notes.get("old").text, "good calls");
        assert!(save(&root, About::Players, &notes));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn notes_read_from_a_broken_file_are_not_read_twice() {
        let root =
            std::env::temp_dir().join(format!("overseer-notes-twice-{}", std::process::id()));
        let file = root.join(".overseer").join("notes.json");
        std::fs::create_dir_all(root.join(".overseer")).unwrap();
        std::fs::write(
            &file,
            r#"{"a": {"text": "gone"}, "c": {"text": "old"}, "bad": 1}"#,
        )
        .unwrap();
        let mut options = std::fs::OpenOptions::new();
        std::os::windows::fs::OpenOptionsExt::share_mode(options.read(true), 1);
        let editor = options.open(&file).unwrap();
        let mut notes = load(&root, About::Players);
        assert_eq!(notes.len(), 2);
        notes.set("a", Note::default());
        notes.set(
            "c",
            Note {
                text: "new".to_owned(),
                ..Note::default()
            },
        );
        drop(editor);
        assert!(read_again(&root, About::Players, &mut notes));
        assert!(!notes.has("a"), "a deleted note came back");
        assert_eq!(notes.get("c").text, "new");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_tag_whose_capital_has_no_face_stays_as_typed() {
        assert_eq!(super::shown_tag("one trick"), "One Trick");
        assert_eq!(super::shown_tag("\u{026A}nsta"), "\u{026A}nsta");
    }

    #[test]
    fn notes_survive_the_disk_and_a_broken_file_does_not_bite() {
        let root = std::env::temp_dir().join(format!("overseer-notes-test-{}", std::process::id()));
        let dir = root.join(".overseer");
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&dir).unwrap();

        let mut notes = Notes::default();
        notes.set(
            "p1",
            Note {
                text: "instalocks Reyna".to_owned(),
                tags: vec!["instalock".to_owned()],
                name: "Tenzei#0505".to_owned(),
            },
        );
        assert!(save(&root, About::Players, &notes));
        assert!(save(&root, About::Games, &Notes::default()));
        assert!(!load(&root, About::Games).has("p1"));
        let read = load(&root, About::Players);
        assert_eq!(read.get("p1").text, "instalocks Reyna");
        assert_eq!(read.get("p1").tags, vec!["instalock"]);
        assert!(!read.has("nobody"));

        std::fs::write(dir.join("notes.json"), "{ not json").unwrap();
        let empty = load(&root, About::Players);
        assert_eq!(empty.len(), 0);
        assert!(save(&root, About::Players, &empty));
        let kept: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|file| {
                file.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("notes.json.unreadable-"))
            })
            .map(|file| std::fs::read_to_string(file).unwrap())
            .collect();
        assert_eq!(kept, vec!["{ not json"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
