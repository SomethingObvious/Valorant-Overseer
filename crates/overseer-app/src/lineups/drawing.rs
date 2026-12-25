//! The drawing that is open, and those on their way to the backend.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use overseer_core::{Atlas, Bridge, Drawing};

use super::request::Job;
use super::shapes::COLOURS;
use super::{Lineups, Mode, View, shapes};

const UNDO_STEPS: usize = 100;

/// What a press on the map is doing until it is let go.
#[derive(Debug, Clone, Default)]
pub(super) enum Held {
    #[default]
    Nothing,
    /// A new shape, from where the press started.
    Shape([f32; 2]),
    /// A freehand line, which always has a point.
    Stroke(Vec<[f32; 2]>),
    /// A shape by its dot, from where the press started, and as it was.
    Dot(usize, [f32; 2], Drawing),
    /// A shape by one of its squares, how far the press was from it, and the
    /// shape as it was.
    Grip(usize, usize, egui::Vec2, Drawing),
    /// A long touch that took a shape off. The rest of it does nothing.
    Spent,
}

impl Held {
    pub(super) const fn anything(&self) -> bool {
        !matches!(self, Self::Nothing)
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Sketch {
    pub(super) shapes: Vec<Drawing>,
    pub(super) kind: usize,
    pub(super) colour: usize,
    pub(super) spread: f32,
    pub(super) opacity: f32,
    pub(super) width: f32,
    pub(super) picked: Option<usize>,
    pub(super) held: Held,
    // Where a finger came down for this press. egui can go on counting a touch
    // Windows took away, so its own word would turn a slow mouse press into one.
    pub(super) finger: Option<egui::Pos2>,
    /// What the next label or text box says.
    pub(super) words: String,
    /// What the picked one says, as typed.
    pub(super) picked_words: String,
    /// Set when Words is for another shape than before, whose Ctrl+Z must not
    /// bring back what was typed for the last one.
    pub(super) other_words: bool,
    /// Set while nothing was typed yet into the picked text box.
    pub(super) untyped: bool,
    pub(super) confirm: Option<crate::controls::Armed>,
    pub(super) history: Vec<Vec<Drawing>>,
    /// The shapes as of the last change that finished, which the next one
    /// is measured against.
    pub(super) settled: Vec<Drawing>,
    pub(super) scratch: bool,
    pub(super) stamp: Option<String>,
}

impl Sketch {
    pub(super) fn drawing(&self, start: [f32; 2], end: [f32; 2]) -> Drawing {
        Drawing {
            kind: self.tool().to_owned(),
            colour: COLOURS
                .get(self.colour)
                .copied()
                .unwrap_or("#FF4655")
                .to_owned(),
            a: start,
            b: end,
            spread: self.spread,
            opacity: self.opacity,
            text: match self.tool() {
                "text" => self.label().to_owned(),
                "textbox" => self.words.trim_end().to_owned(),
                "stamp" => self.stamp.clone().unwrap_or_default(),
                _ => String::new(),
            },
            points: match &self.held {
                Held::Stroke(points) if self.tool() == "brush" => points.clone(),
                _ => Vec::new(),
            },
            width: self.width,
        }
    }

    pub(super) fn tool(&self) -> &'static str {
        if self.stamp.is_some() {
            return "stamp";
        }
        shapes::KINDS
            .get(self.kind)
            .map_or("brush", |(kind, _)| kind)
    }

    pub(super) fn lettering(&self) -> bool {
        self.tool() == "text"
    }

    pub(super) const fn stamping(&self) -> bool {
        self.stamp.is_some()
    }

    /// What a click with the Text tool puts down, which is what Words shows.
    pub(super) fn label(&self) -> &str {
        let picked = self.picked.and_then(|i| self.shapes.get(i));
        if picked.is_some_and(|s| s.kind == "text") {
            self.picked_words.trim()
        } else {
            self.words.trim()
        }
    }

    /// Makes what changed since the last step a step to undo.
    pub(super) fn remember(&mut self) {
        if self.shapes == self.settled {
            return;
        }
        let before = std::mem::replace(&mut self.settled, self.shapes.clone());
        self.history.push(before);
        if self.history.len() > UNDO_STEPS {
            self.history.remove(0);
        }
    }

    pub(super) fn choose(&mut self, kind: usize) {
        self.kind = kind;
        self.stamp = None;
        self.unpick();
        if self.tool() == "textbox" {
            // One is typed into once it is down.
            self.words.clear();
        }
    }

    pub(super) const fn unpick(&mut self) {
        self.picked = None;
        self.other_words = true;
        self.untyped = false;
    }

    pub(super) fn pick(&mut self, index: usize) {
        self.picked = Some(index);
        self.other_words = true;
        let Some(shape) = self.shapes.get(index) else {
            return;
        };
        self.untyped = shape.kind == "textbox" && shape.text.is_empty();
        if let Some(at) = COLOURS
            .iter()
            .position(|c| c.eq_ignore_ascii_case(&shape.colour))
        {
            self.colour = at;
        }
        self.opacity = shape.opacity;
        if shape.kind == "cone" {
            self.spread = shape.spread;
        }
        if matches!(shape.kind.as_str(), "text" | "textbox") {
            self.picked_words.clone_from(&shape.text);
        }
        if shape.kind == "brush" {
            self.width = shape.width;
        }
    }
}

/// The drawings the backend hasn't kept yet, by map.
#[derive(Debug, Default)]
pub(super) struct Drawings {
    pub(super) unsaved: BTreeMap<String, Vec<Drawing>>,
    /// The maps drawn on since launch.
    pub(super) since_launch: BTreeSet<String>,
    /// The one that was sent and isn't answered.
    pub(super) out: Option<(String, Vec<Drawing>)>,
    pub(super) again: Option<Instant>,
    /// The last map whose drawing was sent.
    last: Option<String>,
    /// The map whose drawing was last refused, and why.
    pub(super) refused: Option<(String, String)>,
}

impl Drawings {
    /// The next map whose drawing is to be sent. They take turns, so one that
    /// is always refused doesn't hold up the rest.
    fn next(&mut self) -> Option<(String, Vec<Drawing>)> {
        let after = self.last.as_ref();
        let map = self
            .unsaved
            .keys()
            .find(|map| Some(*map) > after)
            .or_else(|| self.unsaved.keys().next())?
            .clone();
        self.last = Some(map.clone());
        self.unsaved.remove_entry(&map)
    }

    pub(super) fn drew(&mut self, map: String, shapes: Vec<Drawing>) {
        self.since_launch.insert(map.clone());
        self.unsaved.insert(map, shapes);
    }

    pub(super) fn unsent(&mut self, drawing: Option<(String, Vec<Drawing>)>) {
        if let Some((map, shapes)) = drawing {
            self.unsaved.entry(map).or_insert(shapes);
        }
    }
}

impl View {
    pub(super) fn shapes<'a>(&'a self, atlas: &'a Atlas) -> &'a [Drawing] {
        let map = self.map.as_deref().unwrap_or_default();
        if let Mode::Draw(sketch) = &self.mode {
            return &sketch.shapes;
        }
        if let Some(shapes) = self.drawings.unsaved.get(map) {
            return shapes;
        }
        if let Some((changed, shapes)) = &self.drawings.out
            && changed == map
        {
            return shapes;
        }
        atlas.drawings.get(map).map_or(&[], Vec::as_slice)
    }
}

impl Lineups {
    pub(super) fn keep_shapes(&mut self, bridge: &Bridge, live: bool) {
        if !live || self.view.pending.is_some() || self.view.drawings.again.is_some() {
            return;
        }
        if let Some((map, shapes)) = self.view.drawings.next() {
            let id = bridge.ask(
                "lineup_drawing",
                serde_json::json!({ "map": &map, "shapes": &shapes }),
            );
            self.view.pending = Some((id, Job::Drawing));
            self.view.drawings.out = Some((map, shapes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Drawings;

    #[test]
    fn a_refused_drawing_lets_the_next_map_go_first() {
        let mut drawings = Drawings::default();
        for map in ["Abyss", "Bind"] {
            drawings.unsaved.insert(map.to_owned(), Vec::new());
        }
        let mut sent = Vec::new();
        for _ in 0..3 {
            let next = drawings.next();
            sent.extend(next.as_ref().map(|(map, _)| map.clone()));
            drawings.unsent(next.filter(|(map, _)| map == "Abyss"));
        }
        assert_eq!(sent, ["Abyss", "Bind", "Abyss"]);
    }
}
