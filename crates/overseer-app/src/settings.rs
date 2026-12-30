use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::overlay::Corner;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Quality {
    #[default]
    Auto,
    Efficient,
    /// Settings calls it Full, so that is what somebody writes by hand.
    #[serde(alias = "full")]
    Rich,
}

impl Quality {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Efficient => "Efficient",
            Self::Rich => "Full",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Welcome {
    #[default]
    Due,
    Seen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Discord {
    #[default]
    Off,
    On,
}

/// How each team's average K/D on the scoreboard plate is calculated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TeamKd {
    /// Caps small-sample players by deaths so 1–4 game outliers do not skew the team.
    #[default]
    Weighted,
    /// Plain unweighted mean of every player's K/D on the team.
    Raw,
}

impl TeamKd {
    pub(crate) const ALL: [Self; 2] = [Self::Weighted, Self::Raw];

    pub(crate) const fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Weighted => (
                "Weighted by Games",
                "Caps small-sample players by deaths so 1 to 4 game outliers don't skew the team average",
            ),
            Self::Raw => (
                "Raw Average",
                "The old plain average of each player's K/D, regardless of how many games they played",
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Pc {
    #[default]
    Auto,
    Fast,
    /// Clips cut at 720p, which takes about a quarter less to play.
    Slow,
}

impl Pc {
    pub(crate) const ALL: [Self; 3] = [Self::Auto, Self::Fast, Self::Slow];

    pub(crate) const fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Auto => (
                "Auto",
                "Decide from this PC's memory, processor and graphics",
            ),
            Self::Fast => ("Fast PC", "Clips cut at full quality"),
            Self::Slow => (
                "Slow PC",
                "Clips cut at 720p, which takes about a quarter less to play",
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MapTurn {
    #[default]
    Attack,
    Defend,
    Drawn,
}

impl MapTurn {
    pub(crate) const ALL: [Self; 3] = [Self::Attack, Self::Defend, Self::Drawn];

    pub(crate) const fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Attack => (
                "Attackers at the Bottom",
                "Turn each map so the attackers' spawn is at the bottom",
            ),
            Self::Defend => (
                "Defenders at the Bottom",
                "Turn each map so the defenders' spawn is at the bottom",
            ),
            Self::Drawn => (
                "As Riot Draws It",
                "Leave each map the way the game's own minimap is drawn",
            ),
        }
    }
}

/// Which saved lineups the map shows: utility and plants, wallbangs, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Showing {
    #[default]
    Both,
    Lineups,
    Wallbangs,
}

impl Showing {
    pub(crate) const ALL: [Self; 3] = [Self::Both, Self::Lineups, Self::Wallbangs];

    pub(crate) const fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Both => (
                "Lineups and Wallbangs",
                "Start with both on the map. The button beside Turn switches it until you leave Lineups",
            ),
            Self::Lineups => (
                "Lineups Only",
                "Start with only utility lineups and Spike plants on the map",
            ),
            Self::Wallbangs => ("Wallbangs Only", "Start with only wallbangs on the map"),
        }
    }

    /// The button on the map's words, and what it says on hover.
    pub(crate) const fn chip(self) -> (&'static str, &'static str) {
        match self {
            Self::Both => (
                "Both",
                "Showing lineups and wallbangs. Click for lineups only",
            ),
            Self::Lineups => ("Lineups", "Showing lineups only. Click for wallbangs only"),
            Self::Wallbangs => ("Wallbangs", "Showing wallbangs only. Click for both"),
        }
    }

    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Both => Self::Lineups,
            Self::Lineups => Self::Wallbangs,
            Self::Wallbangs => Self::Both,
        }
    }

    pub(crate) const fn keeps(self, wallbang: bool) -> bool {
        match self {
            Self::Both => true,
            Self::Lineups => !wallbang,
            Self::Wallbangs => wallbang,
        }
    }
}

pub(crate) const GAMES_READ: [u16; 3] = [5, 10, 20];
/// The choices for how many days back those games may go, 0 for any age.
pub(crate) const GAMES_WITHIN: [u16; 5] = [7, 14, 30, 90, 0];

/// How many days your party's games stay on disk, 0 for not at all.
pub(crate) const PARTY_KEPT: [u16; 4] = [0, 7, 14, 30];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) quality: Quality,
    pub(crate) pc: Pc,
    pub(crate) hidden_columns: Vec<String>,
    pub(crate) panel: bool,
    pub(crate) panel_width: Option<f32>,
    /// Whether the window minimizes itself when agent select ends. VALORANT
    /// minimizes when it loses the focus, so without this, closing a
    /// browser opened over the game can bring this window up instead.
    pub(crate) minimize_in_matches: bool,
    #[serde(flatten)]
    pub(crate) overlay: OverlaySettings,
    pub(crate) enemies_first: bool,
    pub(crate) games_read: u16,
    pub(crate) games_within: u16,
    pub(crate) party_kept: u16,
    pub(crate) team_kd: TeamKd,
    pub(crate) discord: Discord,
    #[serde(flatten)]
    pub(crate) lineups: LineupSettings,
    #[serde(flatten)]
    pub(crate) updates: UpdateSettings,
    pub(crate) welcome: Welcome,
    pub(crate) tags: TagSettings,
    pub(crate) tendencies: TendencySettings,
}

pub(crate) const TAG_KINDS: [(&str, &[&str]); 10] = [
    // The gun they're likely to hold, in agent select and the first two
    // rounds of each half. Its words are guns and odds, so there is no list.
    ("Likely Buy", &[]),
    (
        "Weapon",
        &[
            "op", "outlaw", "marshal", "judge", "bucky", "odin", "ares", "spectre", "sheriff",
        ],
    ),
    ("Economy", &["forces", "saves"]),
    ("Agent", &["one-trick", "off main"]),
    ("Rank", &["leaderboard", "deranked"]),
    ("Duels", &["entry", "clutch", "aced", "planter"]),
    (
        "Tendency",
        &[
            "aggressive",
            "passive",
            "fights first",
            "waits",
            "first bloods",
            "few first bloods",
            "dies first",
            "rarely dies first",
            "fast attack",
            "slow attack",
            "fast defense",
            "slow defense",
            "dies early",
            "dies late",
            "long range",
            "close range",
            "plays apart",
            "plays close",
            "plants",
            "rarely plants",
            "heavy util",
            "light util",
            "frequent ult",
            "holds ult",
        ],
    ),
    ("Form", &["hot", "cold"]),
    ("History", &["rival", "teammate"]),
    ("Map", &["strong map"]),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TagSettings {
    pub(crate) order: Vec<String>,
    pub(crate) hidden_kinds: Vec<String>,
    pub(crate) hidden: Vec<String>,
}

impl Default for TagSettings {
    fn default() -> Self {
        Self {
            order: TAG_KINDS
                .iter()
                .map(|(kind, _)| (*kind).to_owned())
                .collect(),
            hidden_kinds: Vec::new(),
            hidden: Vec::new(),
        }
    }
}

impl TagSettings {
    pub(crate) fn kinds(&self) -> Vec<&'static str> {
        let mut kinds: Vec<&'static str> = self
            .order
            .iter()
            .filter_map(|o| {
                TAG_KINDS
                    .iter()
                    .map(|(kind, _)| *kind)
                    .find(|kind| kind.eq_ignore_ascii_case(o))
            })
            .fold(Vec::new(), |mut out, kind| {
                if !out.contains(&kind) {
                    out.push(kind);
                }
                out
            });
        for (at, (kind, _)) in TAG_KINDS.into_iter().enumerate() {
            if kinds.contains(&kind) {
                continue;
            }
            // An order saved before Likely Buy existed still gets it first,
            // where it is by default. Any other missing kind goes last.
            if at == 0 {
                kinds.insert(0, kind);
            } else {
                kinds.push(kind);
            }
        }
        kinds
    }

    pub(crate) fn shift(&mut self, kind: &str, later: bool) {
        let mut kinds = self.kinds();
        if let Some(at) = kinds.iter().position(|k| *k == kind) {
            let to = if later { at + 1 } else { at.wrapping_sub(1) };
            if to < kinds.len() {
                kinds.swap(at, to);
            }
        }
        self.order = kinds.into_iter().map(str::to_owned).collect();
    }

    pub(crate) fn hides_kind(&self, kind: &str) -> bool {
        self.hidden_kinds
            .iter()
            .any(|k| k.eq_ignore_ascii_case(kind))
    }

    pub(crate) fn hides_word(&self, word: &str) -> bool {
        let word = if word.starts_with('#') {
            "leaderboard"
        } else {
            word
        };
        self.hidden.iter().any(|w| w.eq_ignore_ascii_case(word))
    }

    pub(crate) fn flip(list: &mut Vec<String>, name: &str) {
        if list.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            list.retain(|n| !n.eq_ignore_ascii_case(name));
        } else {
            list.push(name.to_owned());
        }
    }

    pub(crate) fn applied(&self, tags: &[overseer_core::AutoTag]) -> Vec<overseer_core::AutoTag> {
        let kinds = self.kinds();
        let place = |kind: Option<&str>| {
            let at = kind
                .and_then(|kind| kinds.iter().position(|k| k.eq_ignore_ascii_case(kind)))
                .unwrap_or(kinds.len());
            u8::try_from(at).unwrap_or(u8::MAX)
        };
        let mut shown: Vec<overseer_core::AutoTag> = tags
            .iter()
            .filter(|t| {
                !t.kind.as_deref().is_some_and(|k| self.hides_kind(k))
                    && !t.tag.as_deref().is_some_and(|w| self.hides_word(w))
            })
            .map(|t| overseer_core::AutoTag {
                order: Some(place(t.kind.as_deref())),
                ..t.clone()
            })
            .collect();
        shown.sort_by_key(|t| t.order);
        shown
    }
}

/// How many habits the Tendencies section shows below pace; 0 means all.
pub(crate) const TENDENCY_LIMITS: [u8; 4] = [2, 3, 5, 0];

/// One tendency category with its `(read_key, chip_label)` entries.
pub(crate) type TendencyGroup = (&'static str, &'static [(&'static str, &'static str)]);

/// Tendency reads grouped by category, each entry as `(read_key, chip_label)`.
pub(crate) const TENDENCY_GROUPS: [TendencyGroup; 5] = [
    (
        "Pace & Timing",
        &[
            ("pace", "overall pace"),
            ("first_lethal_attack", "attack timing"),
            ("first_lethal_defense", "defense timing"),
            ("death_t", "death timing"),
        ],
    ),
    (
        "Opening Fights",
        &[
            ("open_all", "first fights"),
            ("open_kill_rate", "first bloods"),
            ("open_death_rate", "first deaths"),
        ],
    ),
    (
        "Combat & Position",
        &[
            ("kill_dist_mean", "fight range"),
            ("separation", "team spacing"),
            ("plant_rate", "spike plants"),
        ],
    ),
    (
        "Utility & Ult",
        &[
            ("casts_c", "c ability"),
            ("casts_q", "q ability"),
            ("casts_e", "e ability"),
            ("casts_x", "ultimate"),
        ],
    ),
    (
        "Buys & Gear",
        &[("main", "standout gear"), ("buy", "round buys")],
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TendencySettings {
    pub(crate) limit: u8,
    pub(crate) hidden_groups: Vec<String>,
    pub(crate) hidden: Vec<String>,
}

impl Default for TendencySettings {
    fn default() -> Self {
        Self {
            limit: 3,
            hidden_groups: Vec::new(),
            hidden: Vec::new(),
        }
    }
}

impl TendencySettings {
    pub(crate) fn hides_group(&self, group: &str) -> bool {
        self.hidden_groups
            .iter()
            .any(|g| g.eq_ignore_ascii_case(group))
    }

    pub(crate) fn hides_item(&self, key: &str) -> bool {
        self.hidden.iter().any(|k| k.eq_ignore_ascii_case(key))
    }

    pub(crate) fn shows(&self, key: &str) -> bool {
        let group = TENDENCY_GROUPS
            .iter()
            .find(|(_, items)| items.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)))
            .map(|(name, _)| *name);
        !group.is_some_and(|g| self.hides_group(g)) && !self.hides_item(key)
    }

    pub(crate) fn hides_all(&self) -> bool {
        TENDENCY_GROUPS.iter().all(|(group, items)| {
            self.hides_group(group) || items.iter().all(|(k, _)| self.hides_item(k))
        })
    }

    pub(crate) fn show_all(&mut self) {
        self.hidden_groups.clear();
        self.hidden.clear();
    }

    pub(crate) fn clear_all(&mut self) {
        self.hidden_groups.clear();
        self.hidden = TENDENCY_GROUPS
            .iter()
            .flat_map(|(_, items)| items.iter().map(|(k, _)| (*k).to_owned()))
            .collect();
    }

    /// Filters habits by the user's chosen categories and reads, up to `limit`.
    pub(crate) fn pick_habits<'a>(
        &self,
        habits: &'a [overseer_core::TendencyFinding],
    ) -> Vec<&'a overseer_core::TendencyFinding> {
        let is_basic_util = |h: &overseer_core::TendencyFinding| {
            matches!(h.read.as_deref(), Some("casts_c" | "casts_q" | "casts_e"))
        };
        let allowed: Vec<&overseer_core::TendencyFinding> = habits
            .iter()
            .filter(|h| h.read.as_deref().is_none_or(|r| self.shows(r)))
            .collect();
        if self.limit == 0 {
            return allowed;
        }
        let cap = usize::from(self.limit);
        let mut kept: Vec<usize> = Vec::with_capacity(cap.min(allowed.len()));
        let mut extras: Vec<usize> = Vec::new();
        let mut has_util = false;
        for (at, habit) in allowed.iter().enumerate() {
            if is_basic_util(habit) {
                if has_util {
                    extras.push(at);
                    continue;
                }
                has_util = true;
            }
            if kept.len() < cap {
                kept.push(at);
            }
        }
        for at in extras {
            if kept.len() >= cap {
                break;
            }
            kept.push(at);
        }
        kept.sort_unstable();
        kept.into_iter()
            .filter_map(|at| allowed.get(at).copied())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct UpdateSettings {
    pub(crate) check_updates: bool,
    pub(crate) update_checked_at: Option<i64>,
    pub(crate) newest_release: Option<String>,
    pub(crate) update_light: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check_updates: true,
            update_checked_at: None,
            newest_release: None,
            update_light: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct OverlaySettings {
    #[serde(rename = "overlay")]
    pub(crate) auto: bool,
    pub(crate) corner: Corner,
    #[serde(rename = "overlay_key")]
    pub(crate) key: crate::hotkey::Binding,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            auto: true,
            corner: Corner::default(),
            key: crate::hotkey::Binding::DEFAULT,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LineupSettings {
    pub(crate) clip_speed: f32,
    pub(crate) clip_volume: f32,
    pub(crate) clip_autoplay: bool,
    pub(crate) clip_loop: bool,
    pub(crate) clip_size: f32,
    pub(crate) map_turn: MapTurn,
    pub(crate) names_on_map: bool,
    pub(crate) shown_on_map: Showing,
    pub(crate) area_colour: Option<String>,
    pub(crate) default_agent: String,
    #[serde(flatten)]
    pub(crate) redraws: RedrawSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RedrawSettings {
    pub(crate) redraws_seen: Vec<String>,
    pub(crate) mark_redrawn: bool,
}

impl Default for RedrawSettings {
    fn default() -> Self {
        Self {
            redraws_seen: Vec::new(),
            mark_redrawn: true,
        }
    }
}

impl Default for LineupSettings {
    fn default() -> Self {
        Self {
            clip_speed: 1.25,
            clip_volume: 0.0,
            clip_autoplay: true,
            clip_loop: true,
            clip_size: 0.63,
            map_turn: MapTurn::Attack,
            names_on_map: true,
            shown_on_map: Showing::Both,
            area_colour: None,
            default_agent: "Brimstone".to_owned(),
            redraws: RedrawSettings::default(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            quality: Quality::Auto,
            pc: Pc::Auto,
            hidden_columns: Vec::new(),
            panel: true,
            panel_width: None,
            minimize_in_matches: false,
            overlay: OverlaySettings::default(),
            enemies_first: true,
            // Two sessions' worth, and one page of Riot's history.
            games_read: 20,
            games_within: 30,
            party_kept: 14,
            team_kd: TeamKd::Weighted,
            // Off, since Discord shows it to everyone who can see your
            // profile, and that is for you to decide.
            discord: Discord::Off,
            lineups: LineupSettings::default(),
            updates: UpdateSettings::default(),
            welcome: Welcome::Due,
            tags: TagSettings::default(),
            tendencies: TendencySettings::default(),
        }
    }
}

impl Settings {
    pub(crate) const fn clip(&self) -> crate::lineups::Prefs {
        let lineups = &self.lineups;
        crate::lineups::Prefs {
            speed: lineups.clip_speed,
            volume: lineups.clip_volume,
            autoplay: lineups.clip_autoplay,
            looping: lineups.clip_loop,
            size: lineups.clip_size,
        }
    }
}

pub(crate) fn path(root: &Path) -> PathBuf {
    root.join(".overseer").join("app.json")
}

pub(crate) fn load(root: &Path) -> Settings {
    read_or_set_aside(&path(root))
}

/// The files that may not be saved over, each with what was used in its place
/// at launch, so only what changed since counts as unsaved.
static UNREAD: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

fn unread() -> std::sync::MutexGuard<'static, Vec<(PathBuf, String)>> {
    UNREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Reads the settings if they couldn't be read before, and keeps what was
/// changed since launch.
pub(crate) fn load_again(root: &Path, now: &Settings) -> Option<Settings> {
    let (used, read) = read_again::<Settings>(&path(root))?;
    let [Ok(used), Ok(read), Ok(now)] = [&used, &read, now].map(serde_json::to_value) else {
        return Some(read);
    };
    serde_json::from_value(changed_over(&used, read, now)).ok()
}

/// `read` with every entry of `now` that isn't as it was in `used`. Of a list
/// of names, only the ones that were added or taken away.
fn changed_over(
    used: &serde_json::Value,
    mut read: serde_json::Value,
    now: serde_json::Value,
) -> serde_json::Value {
    if let (Some(fields), serde_json::Value::Object(now)) = (read.as_object_mut(), now) {
        for (key, value) in now {
            let used = used.get(&key).unwrap_or(&serde_json::Value::Null);
            if *used == value {
                continue;
            }
            let merged = match (fields.remove(&key), used, value) {
                (Some(read), _, value) if key == "tags" || key == "tendencies" => {
                    changed_over(used, read, value)
                }
                (
                    Some(serde_json::Value::Array(mut read)),
                    serde_json::Value::Array(used),
                    serde_json::Value::Array(now),
                ) if key != "order" => {
                    read.retain(|name| now.contains(name) || !used.contains(name));
                    let new = |name: &serde_json::Value| !used.contains(name);
                    let added: Vec<_> = now
                        .into_iter()
                        .filter(|name| new(name) && !read.contains(name))
                        .collect();
                    read.extend(added);
                    read.into()
                }
                (_, _, value) => value,
            };
            fields.insert(key, merged);
        }
    }
    read
}

/// Whether the settings in use may not be the ones in the file.
pub(crate) fn unsure(root: &Path) -> bool {
    !may_write(&path(root))
}

pub(crate) fn may_write(file: &Path) -> bool {
    !unread().iter().any(|(other, _)| other == file)
}

fn keep_off<T: Serialize>(file: &Path, used: &T) {
    let used = serde_json::to_string_pretty(used).unwrap_or_default();
    unread().push((file.to_path_buf(), used));
}

/// What went wrong with each file read at launch, for the footer to say.
static TROUBLE: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn trouble() -> Vec<(String, String)> {
    TROUBLE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .map(|(file, about)| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            (name.into_owned(), about.clone())
        })
        .collect()
}

fn cleared(file: &Path) {
    TROUBLE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|(told, _)| told != file);
}

fn tell(file: &Path, about: String) {
    let mut told = TROUBLE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, said)) = told.iter_mut().find(|(other, _)| other == file) {
        if *said != about {
            println!("{}: {about}", file.display());
            *said = about;
        }
    } else {
        println!("{}: {about}", file.display());
        told.push((file.to_path_buf(), about));
    }
}

/// Whether a file is still being kept off, for [`read_again`].
pub(crate) fn kept_off() -> bool {
    !unread().is_empty()
}

/// Reads a file that couldn't be read before, once it can be, and lets it be
/// saved to again. Gives what was used in its place too.
///
/// A virus scanner or a sync tool often has a file open for a moment as
/// Overseer starts.
pub(crate) fn read_again<T>(file: &Path) -> Option<(T, T)>
where
    T: DeserializeOwned + Default + Serialize,
{
    let used = {
        let mut unread = unread();
        let at = unread.iter().position(|(other, _)| other == file)?;
        unread.swap_remove(at).1
    };
    let read = read_in(file);
    if let Some((_, now)) = unread().iter_mut().find(|(other, _)| other == file) {
        // Read now, but still not to be written to.
        if read.is_none() || *now == used {
            *now = used;
            return None;
        }
    }
    let used = serde_json::from_str(&used).unwrap_or_default();
    Some((used, read.unwrap_or_default()))
}

/// Whether `value` reads, once every entry and item in it that doesn't read
/// by itself is taken out.
fn mend(value: &mut serde_json::Value, reads: &dyn Fn(&serde_json::Value) -> bool) -> bool {
    if reads(value) {
        return true;
    }
    match value {
        serde_json::Value::Array(items) => {
            items.retain(|item| reads(&vec![item.clone()].into()));
        }
        serde_json::Value::Object(fields) => fields.retain(|key, value| {
            mend(value, &|value| {
                let alone = serde_json::Map::from_iter([(key.clone(), value.clone())]);
                reads(&alone.into())
            })
        }),
        _ => return false,
    }
    reads(value)
}

/// What can be read of a JSON object, so one bad value costs that value and
/// not the file. Nothing when it isn't one.
fn salvaged<T: DeserializeOwned>(raw: &[u8]) -> Option<T> {
    let mut whole: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let reads = |value: &serde_json::Value| T::deserialize(value).is_ok();
    if !whole.is_object() || !mend(&mut whole, &reads) {
        return None;
    }
    serde_json::from_value(whole).ok()
}

pub(crate) fn read_or_set_aside<T>(file: &Path) -> T
where
    T: DeserializeOwned + Default + Serialize,
{
    read_in(file).unwrap_or_default()
}

/// Nothing when the file is there and can't be read.
fn read_in<T>(file: &Path) -> Option<T>
where
    T: DeserializeOwned + Default + Serialize,
{
    let raw = match std::fs::read(file) {
        Ok(raw) => raw,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
            cleared(file);
            return Some(T::default());
        }
        Err(why) => {
            keep_off(file, &T::default());
            tell(
                file,
                format!(
                    "Another program has it open or Windows won't let Overseer read it. Overseer keeps trying, and saves nothing over it until then. {why}"
                ),
            );
            return None;
        }
    };
    // Notepad and PowerShell can put a byte order mark in front.
    let raw = raw.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&raw);
    let why = match serde_json::from_slice(raw) {
        Ok(value) => {
            cleared(file);
            return Some(value);
        }
        Err(why) => why,
    };
    let read = salvaged::<T>(raw);
    let used = if read.is_some() {
        "Something in it couldn't be read, so Overseer used what it could."
    } else {
        "None of it could be read, so Overseer started over without it."
    };
    let good = read.unwrap_or_default();
    let seconds = crate::update::since_epoch().as_secs();
    let mut aside = file.as_os_str().to_owned();
    aside.push(format!(".unreadable-{seconds}"));
    let aside = PathBuf::from(aside);
    // Copied and then replaced in one go, so the good values are on disk
    // wherever this stops. Only in memory they would go with the window.
    match std::fs::copy(file, &aside) {
        Ok(_) if write(file, &good) => {
            tell(
                file,
                format!(
                    "{used} The whole file is kept beside it as {}. {why}",
                    aside.file_name().unwrap_or_default().to_string_lossy()
                ),
            );
        }
        _ => {
            drop(std::fs::remove_file(&aside));
            keep_off(file, &good);
            tell(
                file,
                format!(
                    "{used} It couldn't be replaced, so nothing you change here is saved over it until it can be. Close the program that has it open, and check that the drive isn't full. {why}"
                ),
            );
        }
    }
    Some(good)
}

pub(crate) fn save(root: &Path, settings: &Settings) -> bool {
    write(&path(root), settings)
}

/// Saves `value` to `file` as JSON, and says whether the file has all of it.
/// One that is kept off is left alone, and counts as saved while nothing has
/// changed since it was read, as do the defaults with no file at all.
pub(crate) fn write<T: Default + Serialize>(file: &Path, value: &T) -> bool {
    let Ok(text) = serde_json::to_string_pretty(value) else {
        return false;
    };
    if let Some((_, used)) = unread().iter().find(|(other, _)| other == file) {
        return *used == text;
    }
    let there = match std::fs::read_to_string(file) {
        Ok(old) => old == text,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
            serde_json::to_string_pretty(&T::default()).is_ok_and(|unset| unset == text)
        }
        Err(_) => false,
    };
    if there {
        return true;
    }
    file.parent()
        .is_none_or(|dir| std::fs::create_dir_all(dir).is_ok())
        && write_whole(file, &text)
}

/// Writes `text` to `file` through a file beside it, so a full disk or a
/// crash part way leaves the old file and not half of the new one. It is
/// synced before the rename, since NTFS keeps the rename through a power cut
/// but not the data, and the file would come back empty. Says whether it
/// worked.
pub(crate) fn write_whole(file: &Path, text: &str) -> bool {
    let mut fresh = file.as_os_str().to_owned();
    fresh.push(".new");
    let written = std::fs::File::create(&fresh).and_then(|mut out| {
        std::io::Write::write_all(&mut out, text.as_bytes())?;
        out.sync_all()
    });
    written.and_then(|()| std::fs::rename(&fresh, file)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::{
        Quality, Settings, TagSettings, TendencySettings, kept_off, load, load_again, save,
        write_whole,
    };

    #[test]
    fn a_failed_write_keeps_the_old_file() {
        let dir = std::env::temp_dir().join(format!("overseer-whole-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        assert!(write_whole(&file, "old"));
        std::fs::create_dir(dir.join("settings.json.new")).unwrap();
        assert!(!write_whole(&file, "new"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_file_reads_as_the_defaults() {
        let root =
            std::env::temp_dir().join(format!("overseer-settings-test-{}", std::process::id()));
        let dir = root.join(".overseer");
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.json"), "{ this is not json").unwrap();
        assert_eq!(load(&root).quality, Quality::Auto);
        let kept: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|file| {
                file.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("app.json.unreadable-"))
            })
            .map(|file| std::fs::read_to_string(file).unwrap())
            .collect();
        assert_eq!(kept, vec!["{ this is not json"]);
        assert!(
            super::trouble()
                .iter()
                .any(|(_, about)| about.starts_with("None of it could be read"))
        );

        assert!(save(
            &root,
            &Settings {
                quality: Quality::Efficient,
                ..Settings::default()
            },
        ));
        assert_eq!(load(&root).quality, Quality::Efficient);
        assert!(load(&root).panel, "a saved file lost a field it never set");
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("overseer-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(root.join(".overseer")).unwrap();
        root
    }

    fn held(file: &std::path::Path, share: u32) -> std::fs::File {
        std::os::windows::fs::OpenOptionsExt::share_mode(
            std::fs::OpenOptions::new().read(true),
            share,
        )
        .open(file)
        .unwrap()
    }

    #[test]
    fn one_bad_item_costs_only_that_item() {
        type Lists = std::collections::BTreeMap<String, Vec<u8>>;
        let read = super::salvaged::<Lists>(br#"{"a": [1, "loud", 3], "b": 5, "c": [2]}"#);
        let [a, c] = [("a", vec![1, 3]), ("c", vec![2])].map(|(k, v)| (k.to_owned(), v));
        assert_eq!(read, Some(Lists::from([a, c])));
        assert_eq!(super::salvaged::<Lists>(b"[1]"), None);
    }

    #[test]
    fn an_overlay_key_with_a_bad_part_is_not_used_without_it() {
        let read = super::salvaged::<Settings>(
            br#"{"panel": false, "overlay_key": {"key": 119, "ctrl": 1, "alt": true, "shift": false}}"#,
        )
        .unwrap();
        assert_eq!(read.overlay.key, crate::hotkey::Binding::DEFAULT);
        assert!(!read.panel);
    }

    #[test]
    fn one_bad_value_costs_only_that_value() {
        let root = root("one-bad");
        let file = root.join(".overseer").join("app.json");
        std::fs::write(&file, "\u{feff}{\"quality\": \"full\", \"panel\": false}").unwrap();
        let read = load(&root);
        assert_eq!(read.quality, Quality::Rich, "Full, behind a mark");
        assert!(!read.panel);
        assert!(file.exists(), "nothing was wrong with it");

        std::fs::write(
            &file,
            r#"{"quality": "best", "panel": false, "clip_speed": 2.0}"#,
        )
        .unwrap();
        let read = load(&root);
        assert_eq!(read.quality, Quality::Auto);
        assert!(!read.panel);
        assert!((read.lineups.clip_speed - 2.0).abs() < f32::EPSILON);
        assert!(
            super::trouble()
                .iter()
                .any(|(name, about)| name == "app.json" && about.contains("used what it could"))
        );
        let next = load(&root);
        assert!(
            !next.panel,
            "the good values are in the file for the next launch"
        );
        assert!((next.lineups.clip_speed - 2.0).abs() < f32::EPSILON);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_list_read_late_keeps_what_was_in_it() {
        let root = root("late-list");
        let file = root.join(".overseer").join("app.json");
        std::fs::write(
            &file,
            r#"{"hidden_columns": ["met"], "tags": {"order": ["economy"], "hidden": ["op", "judge"]}}"#,
        )
        .unwrap();
        let scanner = held(&file, 0);
        let mut now = load(&root);
        now.tags.hidden.push("cold".to_owned());
        drop(scanner);
        let read = load_again(&root, &now).unwrap();
        assert_eq!(read.tags.hidden, ["op", "judge", "cold"]);
        assert_eq!(read.tags.order, ["economy"]);
        assert_eq!(read.hidden_columns, ["met"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_broken_file_that_opens_late_is_used_before_it_can_be_replaced() {
        let root = root("late-broken");
        let file = root.join(".overseer").join("app.json");
        std::fs::write(&file, r#"{"quality": "best", "panel": false}"#).unwrap();
        let scanner = held(&file, 0);
        let now = load(&root);
        drop(scanner);
        let reader = held(&file, 1);
        let read = load_again(&root, &now).unwrap();
        assert!(!read.panel);
        assert!(super::unsure(&root));
        assert!(load_again(&root, &read).is_none(), "nothing new in it");
        drop(reader);
        assert!(load_again(&root, &read).is_some_and(|read| !read.panel));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_repair_that_fails_leaves_the_file_for_the_next_try() {
        let root = root("repair");
        let file = root.join(".overseer").join("app.json");
        let broken = r#"{"quality": "best", "panel": false}"#;
        std::fs::write(&file, broken).unwrap();
        let blocked = root.join(".overseer").join("app.json.new");
        std::fs::create_dir(&blocked).unwrap();
        let used = load(&root);
        assert!(!used.panel);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
        assert_eq!(
            std::fs::read_dir(root.join(".overseer")).unwrap().count(),
            2
        );

        std::fs::remove_dir(&blocked).unwrap();
        assert!(load_again(&root, &used).is_some_and(|read| !read.panel));
        assert!(!load(&root).panel, "it is in the file now");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_file_held_open_at_launch_is_read_later_and_never_saved_over() {
        let root = root("held-open");
        let file = root.join(".overseer").join("app.json");
        std::fs::write(&file, r#"{"panel": false}"#).unwrap();
        let scanner = held(&file, 0);
        assert!(load(&root).panel);
        let mut now = Settings::default();
        assert!(load_again(&root, &now).is_none(), "still held");
        assert!(kept_off() && super::unsure(&root));
        assert!(save(&root, &now), "nothing to lose yet");
        now.quality = Quality::Efficient;
        assert!(!save(&root, &now));
        drop(scanner);
        now = load_again(&root, &now).unwrap();
        assert!(!now.panel, "nothing saved over it");
        assert_eq!(now.quality, Quality::Efficient, "changed since launch");
        assert!(load_again(&root, &now).is_none(), "read once");
        assert!(!super::unsure(&root) && save(&root, &now));

        // Broken, and open in an editor that lets others read but not move it.
        std::fs::write(&file, "{ this is not json").unwrap();
        let editor = held(&file, 1);
        let now = load(&root);
        assert!(now.panel);
        drop(editor);
        assert!(save(&root, &now));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{ this is not json"
        );
        assert!(
            load_again(&root, &now).is_some(),
            "and set aside once it can be"
        );
        let aside = std::fs::read_dir(root.join(".overseer"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| *path != file)
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(aside).unwrap(),
            "{ this is not json"
        );
        assert!(serde_json::from_slice::<Settings>(&std::fs::read(&file).unwrap()).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn grouped_settings_keep_their_names_in_the_file() {
        let read: Settings = serde_json::from_str(
            r#"{ "overlay": true, "corner": "top-left", "clip_speed": 2.0, "names_on_map": false }"#,
        )
        .unwrap();
        assert!(!read.lineups.names_on_map);
        assert!(read.overlay.auto);
        assert_eq!(read.overlay.corner, crate::overlay::Corner::TopLeft);
        assert!((read.lineups.clip_speed - 2.0).abs() < f32::EPSILON);
        let written = serde_json::to_value(&read).unwrap();
        assert_eq!(written.get("overlay"), Some(&serde_json::json!(true)));
        assert_eq!(written.get("corner"), Some(&serde_json::json!("top-left")));
        assert_eq!(written.get("clip_speed"), Some(&serde_json::json!(2.0)));
        assert!(written.get("lineups").is_none(), "no nesting in the file");
    }

    #[test]
    fn tendency_settings_filters_by_category_item_and_limit() {
        let finding = |read: &str| overseer_core::TendencyFinding {
            read: Some(read.to_owned()),
            headline: Some(read.to_owned()),
            ..overseer_core::TendencyFinding::default()
        };
        let list = [
            finding("casts_e"),
            finding("casts_c"),
            finding("open_all"),
            finding("kill_dist_mean"),
            finding("casts_x"),
        ];
        let mut cfg = TendencySettings::default();
        assert!(!cfg.hides_all());
        // Default limit 3 keeps one basic ability before filling with other reads.
        let picked: Vec<_> = cfg
            .pick_habits(&list)
            .into_iter()
            .filter_map(|h| h.read.as_deref())
            .collect();
        assert_eq!(picked, ["casts_e", "open_all", "kill_dist_mean"]);

        // Hiding a whole category drops its items and lets remaining reads step up.
        TagSettings::flip(&mut cfg.hidden_groups, "Opening Fights");
        TagSettings::flip(&mut cfg.hidden_groups, "Combat & Position");
        let util_only: Vec<_> = cfg
            .pick_habits(&list)
            .into_iter()
            .filter_map(|h| h.read.as_deref())
            .collect();
        assert_eq!(util_only, ["casts_e", "casts_c", "casts_x"]);

        // Manual item toggle hides one specific ability while keeping the rest.
        TagSettings::flip(&mut cfg.hidden, "casts_c");
        assert!(!cfg.shows("casts_c"));
        assert!(cfg.shows("casts_e"));

        // Clear all hides every read while Show all brings everything back.
        cfg.clear_all();
        assert!(cfg.hides_all());
        assert!(cfg.pick_habits(&list).is_empty());
        cfg.show_all();
        cfg.limit = 0;
        assert_eq!(cfg.pick_habits(&list).len(), list.len());
    }
}
