//! The Lineups screen's data, typed, both ways.
//!
//! This is what `handle_data_request("lineups")` in `backend/app.py` sends,
//! and the lineup the window sends back to be saved. Points are on the
//! minimap, from 0 at its top left to 1 at its bottom right.

use std::collections::{BTreeSet, HashMap};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::board::number;

/// Reads a list one entry at a time and leaves out the ones that don't read,
/// so one file edited by hand can't take the rest of the screen with it.
fn each<'de, T: DeserializeOwned, D: Deserializer<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<serde_json::Value>>::deserialize(d)?
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}

fn each_map<'de, D: Deserializer<'de>>(d: D) -> Result<HashMap<String, Vec<Drawing>>, D::Error> {
    Ok(HashMap::<String, serde_json::Value>::deserialize(d)?
        .into_iter()
        .filter_map(|(map, shapes)| Some((map, each(shapes).ok()?)))
        .collect())
}

/// Everything the screen draws from.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Atlas {
    /// Every map with bomb sites, by name.
    #[serde(deserialize_with = "each")]
    pub maps: Vec<Plan>,
    /// Every agent and the abilities a lineup can be for.
    #[serde(deserialize_with = "each")]
    pub agents: Vec<Kit>,
    /// Every saved lineup, on every map.
    #[serde(deserialize_with = "each")]
    pub lineups: Vec<Lineup>,
    /// The shapes drawn on each map, by map name.
    #[serde(deserialize_with = "each_map")]
    pub drawings: HashMap<String, Vec<Drawing>>,
    /// The maps whose drawing has a shape that didn't read, by name.
    #[serde(skip)]
    pub unread: BTreeSet<String>,
    /// Which of the programs a clip needs are installed.
    pub tools: Tools,
    /// The agent you play most, from your recorded matches, for when no
    /// lobby is on the board to say.
    pub main: Option<String>,
}

impl Atlas {
    /// Reads what the backend sent, and notes the drawings with a shape left out.
    ///
    /// # Errors
    ///
    /// When it isn't an atlas at all.
    pub fn read(sent: &serde_json::Value) -> serde_json::Result<Self> {
        let mut atlas = Self::deserialize(sent)?;
        let drawings = sent.get("drawings").and_then(serde_json::Value::as_object);
        for (map, shapes) in drawings.into_iter().flatten() {
            let read = atlas.drawings.get(map).map_or(0, Vec::len);
            if shapes.as_array().is_none_or(|all| all.len() != read) {
                atlas.unread.insert(map.clone());
            }
        }
        Ok(atlas)
    }
}

/// One map as the screen draws it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Plan {
    /// Ascent, Bind, Haven.
    pub name: String,
    /// The minimap on disk, once the backend has it.
    pub minimap: Option<String>,
    /// The site letters, A and B, or A, B and C.
    pub sites: Vec<String>,
    /// The places the game names, like A Main.
    pub callouts: Vec<Callout>,
    /// How much of the minimap's width one game unit is, a hundredth of a
    /// metre.
    pub scale: Option<f32>,
    /// Where the attackers start, on the minimap.
    pub attack: Option<[f32; 2]>,
    /// Where the defenders start.
    pub defend: Option<[f32; 2]>,
    /// When a game update last redrew its minimap, in seconds since 1970.
    pub changed: Option<f64>,
}

/// A place on a map with the name players call it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Callout {
    /// A Main, Mid Courtyard.
    pub name: String,
    /// Where it is on the minimap.
    pub at: [f32; 2],
}

/// An agent and their abilities.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Kit {
    /// Brimstone, Viper.
    pub name: String,
    /// In key order: C, Q, E and X.
    pub abilities: Vec<Ability>,
}

/// One of an agent's abilities.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Ability {
    /// The key it is on by default: C, Q, E or X.
    pub key: String,
    /// Incendiary, Snake Bite.
    pub name: Option<String>,
    /// Its icon on disk, white on clear.
    pub icon: Option<String>,
}

/// One lineup: where to stand, where it lands, and the clip of the throw.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Lineup {
    /// Its file name, set by the backend when it is first saved.
    pub id: Option<String>,
    /// The map it is on.
    pub map: String,
    /// Who throws it.
    pub agent: String,
    /// Which ability, by name.
    pub ability: Option<String>,
    /// `attack` or `defense`.
    pub side: Option<String>,
    /// The site letter it is for.
    pub site: Option<String>,
    /// What it is called, like A Main to Default.
    pub title: String,
    /// How to throw it, in the author's words.
    pub notes: Option<String>,
    /// Everything else about it, as long as it needs.
    pub description: Option<String>,
    /// Pictures of it, as files on this PC.
    pub images: Vec<String>,
    /// Where to stand.
    pub stand: Option<[f32; 2]>,
    /// Where it lands.
    pub land: Option<[f32; 2]>,
    /// What its ability needs past those two: the other places a smoke put
    /// down from afar lands, a trip wire's two ends, or the point a bent
    /// wall goes through halfway along.
    pub points: Vec<[f32; 2]>,
    /// The clip of the throw.
    pub clip: Option<Clip>,
    /// When it was last saved, in seconds since 1970, from its file.
    #[serde(skip_serializing)]
    pub saved: Option<f64>,
}

/// A clip, and where it was cut from.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Clip {
    /// The link or the file it was cut from.
    pub source: Option<String>,
    /// Where it starts in the source, in seconds.
    pub from: Option<f64>,
    /// Where it ends in the source, in seconds.
    pub to: Option<f64>,
    /// Its volume as a percentage of the source's.
    #[serde(deserialize_with = "number::whole")]
    pub volume: Option<u32>,
    /// The cut clip on disk.
    pub file: Option<String>,
    /// Where the clip on disk starts in its source, when the last cut failed
    /// and it is still the one from before.
    #[serde(skip_serializing)]
    pub cut_from: Option<f64>,
    /// Where the clip on disk ends in its source, when that isn't `to`.
    #[serde(skip_serializing)]
    pub cut_to: Option<f64>,
    /// Why the clip couldn't be cut, when it couldn't.
    #[serde(skip_serializing)]
    pub failed: Option<String>,
}

/// A shape drawn on a map, to show a range or an area.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Drawing {
    /// `rect`, `circle`, `oval`, `cone`, `triangle`, `text`, `textbox` or
    /// `brush`.
    pub kind: String,
    /// Its colour, like `#FF4655`.
    pub colour: String,
    /// Where the drag that drew it started: a corner, a centre or a
    /// cone's tip.
    pub a: [f32; 2],
    /// Where it ended: the other corner, a point on the edge, or the
    /// middle of a cone's far edge.
    pub b: [f32; 2],
    /// How wide a cone opens, in degrees.
    pub spread: f32,
    /// How solid it is, from 0.1 to 1.
    pub opacity: f32,
    /// What a `text` label or a `textbox` says.
    pub text: String,
    /// A brush stroke's points, on the minimap, in the order drawn.
    pub points: Vec<[f32; 2]>,
    /// How thick a brush stroke is, in widths of the minimap.
    pub width: f32,
}

impl Default for Drawing {
    fn default() -> Self {
        Self {
            kind: String::new(),
            colour: String::new(),
            a: [0.0; 2],
            b: [0.0; 2],
            spread: 0.0,
            opacity: 1.0,
            text: String::new(),
            points: Vec::new(),
            width: 0.0,
        }
    }
}

/// Which of the programs a clip needs are installed.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tools {
    /// yt-dlp, for a clip from a link.
    pub ytdlp: bool,
    /// ffmpeg, for cutting a clip and setting its volume.
    pub ffmpeg: bool,
}

#[cfg(test)]
mod tests {
    use super::{Atlas, Lineup};

    #[test]
    fn a_bad_entry_leaves_the_rest() {
        let atlas: Atlas = serde_json::from_str(
            r#"{"lineups":[{"id":"a","title":null},{"id":"b","title":"B"},7],
                "drawings":{"Ascent":[{"kind":"rect"},{"kind":3}],"Bind":null,"Haven":5}}"#,
        )
        .unwrap();
        let ids: Vec<_> = atlas.lineups.iter().map(|l| l.id.as_deref()).collect();
        assert_eq!(ids, [Some("b")]);
        assert_eq!(atlas.drawings.get("Ascent").map(Vec::len), Some(1));
    }

    #[test]
    fn a_drawing_with_a_shape_left_out_is_noted() {
        let atlas = Atlas::read(&serde_json::json!({ "drawings": {
            "Ascent": [{ "kind": "rect" }, { "kind": "rect", "opacity": null }],
            "Bind": [{ "kind": "rect" }],
            "Haven": 5,
            "Split": [],
        }}))
        .unwrap();
        let unread: Vec<_> = atlas.unread.iter().map(String::as_str).collect();
        assert_eq!(unread, ["Ascent", "Haven"]);
    }

    #[test]
    fn an_atlas_reads_and_a_lineup_goes_back() {
        let atlas: Atlas = serde_json::from_str(
            r##"{"maps":[{"name":"Ascent","minimap":"C:/m/ascent.png","sites":["A","B"],
                 "callouts":[{"name":"A Main","at":[0.62,0.41]}]}],
                "agents":[{"name":"Brimstone","abilities":[{"slot":"Ability1","key":"Q",
                 "name":"Incendiary","icon":null}]}],
                "lineups":[{"id":"b-1","map":"Ascent","agent":"Brimstone","title":"A Main",
                 "stand":[0.6,0.5],"land":[0.3,0.1],
                 "clip":{"source":"https://example.com","from":70.0,"to":77.0,"volume":60.0}}],
                "drawings":{"Ascent":[{"kind":"cone","colour":"#18E5A7","a":[0.2,0.2],
                 "b":[0.3,0.3],"spread":60.0}]},
                "tools":{"ytdlp":true,"ffmpeg":true,"ffplay":false}}"##,
        )
        .unwrap();
        assert_eq!(atlas.maps.first().unwrap().sites, ["A", "B"]);
        assert!(atlas.tools.ytdlp && atlas.tools.ffmpeg);
        let cone = atlas.drawings.get("Ascent").unwrap().first().unwrap();
        assert_eq!((cone.kind.as_str(), cone.spread), ("cone", 60.0));
        assert!(
            (cone.opacity - 1.0).abs() < f32::EPSILON,
            "a shape kept without an opacity is solid"
        );
        let lineup = atlas.lineups.first().unwrap();
        assert_eq!(lineup.clip.as_ref().unwrap().volume, Some(60));
        let sent = serde_json::to_value(lineup).unwrap();
        assert_eq!(
            sent.get("stand").unwrap(),
            &serde_json::json!([0.6_f32, 0.5_f32])
        );
        assert_eq!(sent.pointer("/clip/from").unwrap(), 70.0);
        let back: Lineup = serde_json::from_value(sent).unwrap();
        assert_eq!(&back, lineup);
    }
}
