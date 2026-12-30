//! Every layout rendered offscreen through wgpu and compared with a PNG in
//! `tests/snapshots`. After changing a layout, run `UPDATE_SNAPSHOTS=1 cargo
//! test` and look at the new images before committing. The pinned pictures all
//! come from one test so their wgpu devices never run in parallel, since two
//! at once crash some drivers with an access violation.

#![cfg(test)]

use egui::{Ui, vec2};
use egui_kittest::Harness;
use overseer_core::{Board, Bridge, Lineup, Player, Saved};
use overseer_ui as design;

use crate::career::Career;
use crate::history::History;
use crate::lineups::Lineups;
use crate::notes::{Note, Notes};
use crate::settings::{MapTurn, Quality, Settings, Welcome};
use crate::sort::{Direction, Sort};
use crate::store::Store;
use crate::{app, view};

mod site;

struct Scene {
    board: Board,
    selected: Option<&'static str>,
    sort: Sort,
    notes: Notes,
    career: Career,
    settings: Settings,
    past: History,
    store: Store,
    ready: bool,
}

impl Scene {
    fn of(selected: Option<&'static str>) -> Self {
        Self {
            board: sample(),
            selected,
            sort: Sort::default(),
            notes: Notes::default(),
            career: Career::default(),
            settings: Settings {
                welcome: Welcome::Seen,
                ..Settings::default()
            },
            past: History::default(),
            store: Store::default(),
            ready: true,
        }
    }

    fn first(mut self) -> Self {
        self.settings.welcome = Welcome::Due;
        self
    }

    fn empty() -> Self {
        Self::of(None).with(Board::default())
    }

    fn sorted(self, sort: Sort) -> Self {
        Self { sort, ..self }
    }

    fn noted(self, notes: Notes) -> Self {
        Self { notes, ..self }
    }

    fn with(self, board: Board) -> Self {
        Self { board, ..self }
    }

    fn updated(mut self, newest: &str) -> Self {
        self.settings.updates.newest_release = Some(newest.to_owned());
        self
    }

    fn played(self, past: History) -> Self {
        Self { past, ..self }
    }

    fn stocked(self, store: Store) -> Self {
        Self { store, ..self }
    }

    fn lived(self, career: Career) -> Self {
        Self { career, ..self }
    }
}

/// The site's lobby with the hard cases put in: somebody hidden, unranked, on a
/// long name, or stopped after two games. The names are well-known pros' handles
/// bent far enough that none is a real Riot ID, with the short custom tags most
/// players set. The two flagged as Worth a Look keep invented names, so no real
/// person reads as a smurf.
pub(crate) fn sample() -> Board {
    let mut players = vec![smurf_ally(), smurf_enemy()];
    players.extend(plain());
    players.extend(more_allies());
    players.extend(more_enemies());
    players.sort_by_key(|p| p.team.clone());
    let mut stats = std::collections::HashMap::new();
    stats.insert(
        "Blue".to_owned(),
        overseer_core::TeamStats {
            rank: Some("Gold 1".to_owned()),
            kd: Some(1.27),
            raw_kd: Some(1.27),
            win_rate: Some(56.0),
        },
    );
    stats.insert(
        "Red".to_owned(),
        overseer_core::TeamStats {
            rank: Some("Gold 3".to_owned()),
            kd: Some(1.11),
            raw_kd: Some(1.11),
            win_rate: Some(49.0),
        },
    );
    Board {
        state: Some("INGAME".to_owned()),
        state_label: Some("in game".to_owned()),
        map: Some("Icebox".to_owned()),
        mode: Some("Competitive".to_owned()),
        side: Some("Defense".to_owned()),
        self_team: Some("Blue".to_owned()),
        score: Some(overseer_core::Score {
            ally: Some(3),
            enemy: Some(1),
            round: Some(5),
        }),
        team_stats: stats,
        session: Some(overseer_core::Session {
            net: Some(37),
            actual: Some(53),
            points: ["W", "W", "L", "W", "L", "W"]
                .iter()
                .map(|result| overseer_core::SessionPoint {
                    result: Some(if *result == "W" { "Victory" } else { "Defeat" }.to_owned()),
                    delta: Some(if *result == "W" { 19 } else { -16 }),
                })
                .collect(),
        }),
        players,
        ..Board::default()
    }
}

fn more_allies() -> Vec<Player> {
    vec![
        Player {
            puuid: Some("h".to_owned()),
            name: Some("Zekkerz#zkn".to_owned()),
            team: Some("Blue".to_owned()),
            agent: Some("Reyna".to_owned()),
            agent_color: Some("#D1548C".to_owned()),
            rank: Some("Gold 2".to_owned()),
            rank_tier: Some(13),
            rr: Some(66),
            kd: Some(1.44),
            win_rate: Some(41.0),
            games: Some(103),
            level: Some(212),
            hs_pct: Some(29.5),
            form: form("WLWLW"),
            ..Player::default()
        },
        Player {
            puuid: Some("i".to_owned()),
            name: Some("Sacymono#2403".to_owned()),
            team: Some("Blue".to_owned()),
            agent: Some("Viper".to_owned()),
            agent_color: Some("#27AF75".to_owned()),
            rank: Some("Bronze 3".to_owned()),
            rank_tier: Some(8),
            rr: Some(56),
            kd: Some(0.72),
            win_rate: Some(59.0),
            games: Some(98),
            level: Some(77),
            hs_pct: Some(23.8),
            form: form("WLWLW"),
            ..Player::default()
        },
    ]
}

const ALL_FOUND: &str =
    "Found only 5 of 20 Competitive games in the last 30 days. Other modes weren't counted.";
const STOPPED: &str =
    "Stopped at 2 of 20 games. Riot's servers stopped answering, so VALORANT may be down.";

fn more_enemies() -> Vec<Player> {
    vec![
        Player {
            puuid: Some("f".to_owned()),
            name: Some("Aspasito#777".to_owned()),
            team: Some("Red".to_owned()),
            agent: Some("Phoenix".to_owned()),
            agent_color: Some("#F5955B".to_owned()),
            rank: Some("Gold 3".to_owned()),
            rank_tier: Some(14),
            rr: Some(68),
            kd: Some(1.71),
            win_rate: Some(49.0),
            games: Some(104),
            level: Some(406),
            hs_pct: Some(31.7),
            form: form("WLWLW"),
            party: Some(duo()),
            history_done: true,
            history_note: Some(ALL_FOUND.to_owned()),
            ..Player::default()
        },
        Player {
            puuid: Some("g".to_owned()),
            name: Some("Lessless#2211".to_owned()),
            team: Some("Red".to_owned()),
            agent: Some("Yoru".to_owned()),
            agent_color: Some("#5A9FE1".to_owned()),
            rank: Some("Platinum 1".to_owned()),
            rank_tier: Some(15),
            rr: Some(70),
            kd: Some(1.54),
            win_rate: Some(45.0),
            games: Some(105),
            level: Some(134),
            hs_pct: Some(30.3),
            form: form("WLWLW"),
            party: Some(duo()),
            ..Player::default()
        },
        Player {
            puuid: Some("j".to_owned()),
            name: Some("Boastful#yuh".to_owned()),
            team: Some("Red".to_owned()),
            agent: Some("Skye".to_owned()),
            agent_color: Some("#6AE2AF".to_owned()),
            rank: Some("Gold 1".to_owned()),
            rank_tier: Some(12),
            rr: Some(64),
            kd: Some(2.93),
            win_rate: Some(52.0),
            games: Some(102),
            level: Some(181),
            hs_pct: Some(25.4),
            form: form("WW"),
            history_note: Some(STOPPED.to_owned()),
            peak_rank: Some("Diamond 2".to_owned()),
            peak_rank_tier: Some(19),
            peak_act: Some("V25 Act 2".to_owned()),
            auto_tags: save_tags(),
            ..Player::default()
        },
    ]
}

fn save_tags() -> Vec<overseer_core::AutoTag> {
    vec![
        likely(
            "Save 75%",
            "Saved 9 of 12 lost pistols · Bucky 2/3 when they forced",
        ),
        overseer_core::AutoTag {
            tag: Some("marshal".to_owned()),
            why: Some("Carried the Marshal in 9 of 44 rounds over their last 2 games".to_owned()),
            kind: Some("Weapon".to_owned()),
            ..overseer_core::AutoTag::default()
        },
        overseer_core::AutoTag {
            tag: Some("saves".to_owned()),
            why: Some("Saved after all 3 lost pistol rounds".to_owned()),
            kind: Some("Economy".to_owned()),
            ..overseer_core::AutoTag::default()
        },
    ]
}

fn likely(word: &str, why: &str) -> overseer_core::AutoTag {
    overseer_core::AutoTag {
        tag: Some(word.to_owned()),
        why: Some(why.to_owned()),
        kind: Some("Likely Buy".to_owned()),
        ..overseer_core::AutoTag::default()
    }
}

fn duo() -> overseer_core::Party {
    overseer_core::Party {
        number: Some(1),
        size: Some(2),
    }
}

fn evidence(label: &str, value: &str, note: &str) -> overseer_core::Evidence {
    overseer_core::Evidence {
        label: label.to_owned(),
        value: value.to_owned(),
        note: Some(note.to_owned()),
    }
}

fn form(results: &str) -> Vec<String> {
    results.chars().map(|c| c.to_string()).collect()
}

type Shared = ([&'static str; 5], [u32; 3]);
const WON_ON_ASCENT: Shared = (
    ["with", "victory", "Ascent", "Unrated", "Sova"],
    [17, 12, 9],
);

/// A game shared three days before whenever the test runs, so it always
/// reads the same: side, result, map, mode and agent, then the score.
fn met_before((words, score): Shared) -> overseer_core::Meeting {
    let [side, result, map, mode, agent] = words.map(|w| Some(w.to_owned()));
    overseer_core::Meeting {
        at: Some(f64::from(
            u32::try_from(crate::update::now() - 3 * 86_400).unwrap_or(0),
        )),
        side,
        result,
        map,
        mode,
        agent,
        kills: Some(score[0]),
        deaths: Some(score[1]),
        assists: Some(score[2]),
    }
}

fn smurf_ally() -> Player {
    Player {
        puuid: Some("a".to_owned()),
        name: Some("Riftborn#0210".to_owned()),
        team: Some("Blue".to_owned()),
        agent: Some("KAY/O".to_owned()),
        agent_color: Some("#4A6B8A".to_owned()),
        role: Some("Initiator".to_owned()),
        rank: Some("Diamond 3".to_owned()),
        rank_tier: Some(20),
        rr: Some(72),
        peak_rank: Some("Ascendant 3".to_owned()),
        peak_rank_tier: Some(23),
        peak_act: Some("V25 Act 3".to_owned()),
        kd: Some(1.90),
        win_rate: Some(64.0),
        games: Some(118),
        level: Some(50),
        hs_pct: Some(36.2),
        form: form("WWLWW"),
        streak: Some(overseer_core::Streak {
            kind: Some("W".to_owned()),
            count: Some(2),
        }),
        top_agents: vec![overseer_core::TopAgent {
            agent: Some("KAY/O".to_owned()),
            games: Some(42),
            role: Some("Initiator".to_owned()),
        }],
        map_win_rate: Some(overseer_core::MapWinRate {
            win_rate: Some(71.0),
            games: Some(7),
        }),
        encounter: Some(overseer_core::Encounter {
            with_count: Some(3),
            wins_with: Some(2),
            losses_with: Some(1),
            last: Some(met_before(WON_ON_ASCENT)),
            ..overseer_core::Encounter::default()
        }),
        party: Some(overseer_core::Party {
            number: Some(1),
            size: Some(2),
        }),
        weapons: vec![overseer_core::WeaponSkin {
            weapon: Some("Vandal".to_owned()),
            skin: Some(overseer_core::Skin {
                name: Some("Reaver".to_owned()),
            }),
        }],
        smurf: true,
        smurf_reasons: vec![
            "Level 50, peak Ascendant 3".to_owned(),
            "36% headshots".to_owned(),
        ],
        smurf_evidence: vec![
            evidence("Level", "50", "under 60"),
            evidence("Peak", "Ascendant 3", "V25 Act 3"),
            evidence("Headshots", "36%", "over 5 games"),
        ],
        auto_tags: vec![
            overseer_core::AutoTag {
                tag: Some("outlaw".to_owned()),
                why: Some(
                    "Carried the Outlaw in 22 of 104 rounds over their last 5 games".to_owned(),
                ),
                kind: Some("Weapon".to_owned()),
                ..overseer_core::AutoTag::default()
            },
            overseer_core::AutoTag {
                tag: Some("forces".to_owned()),
                why: Some("Bought a gun after 3 of 4 lost pistol rounds".to_owned()),
                kind: Some("Economy".to_owned()),
                ..overseer_core::AutoTag::default()
            },
        ],
        ..Player::default()
    }
}

fn smurf_enemy() -> Player {
    Player {
        puuid: Some("d".to_owned()),
        name: Some("Vexlyn#4AM".to_owned()),
        team: Some("Red".to_owned()),
        agent: Some("Clove".to_owned()),
        agent_color: Some("#D1548C".to_owned()),
        rank: Some("Immortal 1".to_owned()),
        rank_tier: Some(24),
        rr: Some(97),
        peak_rank: Some("Immortal 1".to_owned()),
        peak_rank_tier: Some(24),
        peak_act: Some("V25 Act 4".to_owned()),
        kd: Some(1.79),
        win_rate: Some(64.0),
        games: Some(261),
        level: Some(43),
        hs_pct: Some(31.4),
        rr_earned: Some(19),
        form: form("WWWWL"),
        streak: Some(overseer_core::Streak {
            kind: Some("W".to_owned()),
            count: Some(4),
        }),
        map_win_rate: Some(overseer_core::MapWinRate {
            win_rate: Some(62.0),
            games: Some(13),
        }),
        encounter: Some(overseer_core::Encounter {
            against_count: Some(9),
            wins_against: Some(4),
            losses_against: Some(5),
            ..overseer_core::Encounter::default()
        }),
        stack_guess: Some(overseer_core::StackGuess {
            size: Some(3),
            shared: Some(9),
            same: Some(7),
        }),
        smurf: true,
        smurf_reasons: vec!["Level 43, peak Immortal 1".to_owned()],
        smurf_evidence: vec![
            evidence("Level", "43", "under 60"),
            evidence("Peak", "Immortal 1", "V25 Act 4"),
        ],
        auto_tags: vec![
            likely(
                "Ghost 56%",
                "Ghost 7/10 on Clove · Classic 21/40 on every agent\nOtherwise Classic 30%",
            ),
            overseer_core::AutoTag {
                tag: Some("op".to_owned()),
                why: Some(
                    "Carried the Operator in 31 of 110 rounds over their last 5 games".to_owned(),
                ),
                means: Some("Plays the Operator a lot. Expect it on long angles.".to_owned()),
                kind: Some("weapon".to_owned()),
                order: None,
            },
            overseer_core::AutoTag {
                tag: Some("entry".to_owned()),
                why: Some("In the round's first fight 36 times in 110 rounds, won 24".to_owned()),
                kind: Some("Duels".to_owned()),
                ..overseer_core::AutoTag::default()
            },
            overseer_core::AutoTag {
                tag: Some("hot".to_owned()),
                why: Some("Won their last 4".to_owned()),
                kind: Some("Form".to_owned()),
                ..overseer_core::AutoTag::default()
            },
            overseer_core::AutoTag {
                tag: Some("forces".to_owned()),
                why: Some("Bought a gun after 4 of 5 lost pistol rounds".to_owned()),
                kind: Some("Economy".to_owned()),
                ..overseer_core::AutoTag::default()
            },
        ],
        ..Player::default()
    }
}

fn plain() -> Vec<Player> {
    vec![
        Player {
            puuid: Some("b".to_owned()),
            name: Some("Tenzei#0505".to_owned()),
            team: Some("Blue".to_owned()),
            agent: Some("Chamber".to_owned()),
            agent_color: Some("#C9A227".to_owned()),
            role: Some("Sentinel".to_owned()),
            rank: Some("Gold 2".to_owned()),
            rank_tier: Some(13),
            rr: Some(37),
            peak_rank: Some("Gold 3".to_owned()),
            peak_rank_tier: Some(14),
            peak_act: Some("V25 Act 4".to_owned()),
            kd: Some(0.91),
            win_rate: Some(52.0),
            games: Some(118),
            level: Some(154),
            is_self: true,
            rr_earned: Some(-12),
            hs_pct: Some(24.8),
            form: form("LWLLW"),
            map_win_rate: Some(overseer_core::MapWinRate {
                win_rate: Some(48.0),
                games: Some(21),
            }),
            party: Some(overseer_core::Party {
                number: Some(1),
                size: Some(2),
            }),
            ..Player::default()
        },
        Player {
            puuid: Some("c".to_owned()),
            name: Some("DemonwonOnALongName#1337".to_owned()),
            team: Some("Blue".to_owned()),
            agent: Some("Astra".to_owned()),
            agent_color: Some("#6F4ACC".to_owned()),
            rank: Some("Unranked".to_owned()),
            rank_tier: Some(0),
            level: Some(12),
            form: form("LLL"),
            streak: Some(overseer_core::Streak {
                kind: Some("L".to_owned()),
                count: Some(3),
            }),
            ..Player::default()
        },
        Player {
            puuid: Some("e".to_owned()),
            team: Some("Red".to_owned()),
            ..Player::default()
        },
    ]
}

fn draw(ui: &mut Ui, scene: &mut Scene) {
    let you = app::snapshot_you(&scene.board);
    let store = scene.store.view(NOW_MS as f64 / 1000.0, you);
    view::snapshot(
        ui,
        view::Shown {
            board: &scene.board,
            selected: scene.selected,
            settings: &scene.settings,
            sort: &scene.sort,
            notes: &mut scene.notes,
            career: &scene.career,
            recap: &scene.past.recap(true, NOW_MS),
            store: &store,
        },
    );
}

/// A history for the charts, written as the backend's JSON so the parser is
/// tested by the same fixture. Its rating crosses between Diamond 2 and 3
/// three times, in Riot's own numbers, and its K/D goes both ways.
fn a_history() -> Career {
    career(A_HISTORY)
}

const A_HISTORY: &str = r#"{
        "source": "demo", "puuid": "b",
        "matches": [
          {"map":"Icebox","mode":"Competitive","result":"Victory","agent":"Chamber",
           "kills":24,"deaths":13,"assists":4,"kd":1.85,"hsPct":33,
           "rrDelta":21,"rrAfter":36,"tierAfter":20,"rankAfter":"Diamond 3"},
          {"map":"Lotus","mode":"Competitive","result":"Victory","agent":"Chamber",
           "kills":19,"deaths":15,"assists":6,"kd":1.27,"hsPct":27,
           "rrDelta":18,"rrAfter":15,"tierAfter":20,"rankAfter":"Diamond 3"},
          {"map":"Ascent","mode":"Competitive","result":"Defeat","agent":"Jett",
           "kills":12,"deaths":18,"assists":2,"kd":0.67,"hsPct":19,
           "rrDelta":-17,"rrAfter":97,"tierAfter":19,"rankAfter":"Diamond 2"},
          {"map":"Bind","mode":"Competitive","result":"Victory","agent":"Chamber",
           "kills":21,"deaths":16,"assists":3,"kd":1.31,"hsPct":29,
           "rrDelta":20,"rrAfter":14,"tierAfter":20,"rankAfter":"Diamond 3"},
          {"map":"Split","mode":"Competitive","result":"Defeat","agent":"Chamber",
           "kills":14,"deaths":19,"assists":7,"kd":0.74,"hsPct":22,
           "rrDelta":-15,"rrAfter":94,"tierAfter":19,"rankAfter":"Diamond 2"},
          {"map":"Haven","mode":"Competitive","result":"Victory","agent":"Jett",
           "kills":26,"deaths":14,"assists":1,"kd":1.86,"hsPct":35,
           "rrDelta":22,"rrAfter":9,"tierAfter":20,"rankAfter":"Diamond 3"},
          {"map":"Sunset","mode":"Unrated","result":"Defeat","agent":"Clove",
           "kills":9,"deaths":17,"assists":8,"kd":0.53,"hsPct":15},
          {"map":"Pearl","mode":"Competitive","result":"Victory","agent":"Chamber",
           "kills":18,"deaths":15,"assists":5,"kd":1.2,"hsPct":26,
           "rrDelta":16,"rrMoved":16,"rankBefore":"Diamond 2","rrAfter":87,"tierAfter":19,"rankAfter":"Diamond 2"}
        ],
        "averages": {"games":8,"wins":5,"winRate":63,"kills":17.9,"deaths":15.9,
                     "assists":4.5,"kd":1.13,"hsPct":26},
        "coPlayers": [
          {"puuid":"a","name":"Riftborn#0210","sharedMatches":5,"winRate":60,"agents":["KAY/O"],"isParty":true},
          {"puuid":"d","name":"Vexlyn#4AM","sharedMatches":2,"winRate":50,"agents":["Clove"],"isParty":false}
        ],
        "topGuns": [
          {"name":"Vandal","kills":92,"share":46,"hsPct":24},
          {"name":"Headhunter","kills":31,"share":16,"hsPct":38},
          {"name":"Tour De Force","kills":24,"share":12,"hsPct":11},
          {"name":"Blade Storm","kills":18,"share":9,"hsPct":31},
          {"name":"Sheriff","kills":12,"share":6,"hsPct":29},
          {"name":"Phantom","kills":9,"share":5,"hsPct":19},
          {"name":"Ghost","kills":7,"share":4,"hsPct":22},
          {"name":"Clove Abilities","kills":4,"share":2,"hsPct":null},
          {"name":"Spectre","kills":2,"share":1,"hsPct":14},
          {"name":"Classic","kills":1,"share":1,"hsPct":33}
        ],
        "forceHabit": {"forced":5,"chances":7,"pct":71},
        "bonusBuys": [{"name":"Spectre","rounds":4,"share":57}],
        "bonusRounds": 7
    }"#;

fn career(raw: &str) -> Career {
    Career::Have {
        puuid: "b".to_owned(),
        profile: Box::new(serde_json::from_str(raw).expect("the fixture is the wire format")),
        due: std::time::Instant::now(),
        again: None,
    }
}

fn remembered() -> Notes {
    let mut notes = Notes::default();
    notes.set(
        "b",
        Note {
            text: "Plays for picks early, then hides. Worth watching the flank.".to_owned(),
            tags: vec!["flanks".to_owned(), "duo".to_owned()],
            name: "Tenzei#0505".to_owned(),
        },
    );
    notes
}

fn kept() -> Saved {
    let player = sample()
        .players
        .into_iter()
        .find(|p| p.name.as_deref() == Some("Tenzei#0505"))
        .expect("the sample board has Tenzei#0505");
    Saved {
        player,
        at: Some(0.0),
    }
}

fn scenes() -> Vec<(&'static str, egui::Vec2, Scene)> {
    vec![
        (
            "wide",
            vec2(1200.0, 480.0),
            Scene::of(Some("Riftborn#0210")),
        ),
        (
            "sorted",
            vec2(1200.0, 480.0),
            Scene::of(Some("Vexlyn#4AM")).sorted(Sort {
                column: Some("k/d".to_owned()),
                direction: Some(Direction::Down),
            }),
        ),
        (
            "noted",
            vec2(1200.0, 480.0),
            Scene::of(Some("Tenzei#0505")).noted(remembered()),
        ),
        ("normal", vec2(860.0, 480.0), Scene::of(Some("Tenzei#0505"))),
        (
            "welcome",
            vec2(860.0, 480.0),
            Scene::of(Some("Tenzei#0505")).first(),
        ),
        (
            "compact",
            vec2(460.0, 460.0),
            Scene::of(Some("Tenzei#0505")),
        ),
        (
            "career",
            vec2(1200.0, 1240.0),
            Scene::of(Some("Tenzei#0505")).lived(a_history()),
        ),
        ("opening", vec2(860.0, 420.0), Scene::empty()),
        ("waiting", vec2(860.0, 240.0), Scene::empty()),
        (
            "waiting-kept",
            vec2(860.0, 420.0),
            Scene::empty().with(Board {
                you: Some(kept()),
                ..Board::default()
            }),
        ),
        (
            "last-stats",
            vec2(860.0, 480.0),
            Scene::of(Some("Tenzei#0505")).with(app::snapshot_kept(&kept())),
        ),
        (
            "update",
            vec2(860.0, 240.0),
            Scene::empty().updated("99.0.0"),
        ),
        ("home", vec2(1200.0, 680.0), home(an_evening())),
        ("home-compact", vec2(520.0, 900.0), home(an_evening())),
        ("home-loading", vec2(860.0, 420.0), home(History::loading())),
        ("home-unranked", vec2(1200.0, 680.0), unranked()),
        (
            "home-lobby",
            vec2(1200.0, 640.0),
            Scene::of(None).with(alone()).played(an_evening()),
        ),
    ]
    .into_iter()
    .chain(store_scenes())
    .collect()
}

fn store_scenes() -> Vec<(&'static str, egui::Vec2, Scene)> {
    vec![
        (
            "home-store",
            vec2(1200.0, 1410.0),
            home(an_evening()).stocked(live_store()),
        ),
        (
            "home-store-compact",
            vec2(520.0, 2060.0),
            home(an_evening()).stocked(live_store()),
        ),
        (
            "home-store-offline",
            vec2(1200.0, 1020.0),
            home(an_evening()).stocked(offline_store()),
        ),
        (
            "home-lobby-store",
            vec2(1440.0, 1320.0),
            Scene::of(None)
                .with(alone())
                .played(an_evening())
                .stocked(live_store()),
        ),
        (
            "home-lobby-store-shut",
            FULL_SCREEN,
            Scene::of(None)
                .with(alone())
                .played(an_evening())
                .stocked(shut_store()),
        ),
    ]
}

/// A 2560 by 1600 laptop at 150%, less the taskbar.
const FULL_SCREEN: egui::Vec2 = vec2(1707.0, 1019.0);

/// Waiting for the Riot Client with your row and your games kept.
fn home(past: History) -> Scene {
    Scene::empty()
        .with(Board {
            you: Some(kept()),
            ..Board::default()
        })
        .played(past)
}

/// The menus with nobody else in the party.
fn alone() -> Board {
    let board = sample();
    Board {
        state: Some("MENUS".to_owned()),
        state_label: Some("Signed In".to_owned()),
        players: board
            .players
            .into_iter()
            .filter(|p| p.is_self)
            .map(|p| Player { party: None, ..p })
            .collect(),
        self_team: board.self_team,
        session: board.session,
        ..Board::default()
    }
}

pub(crate) fn an_evening() -> History {
    let hours = [(4, 12), (5, -14), (6, 17), (7, -19), (8, 14)];
    History::showing(with_more(past_games(), &hours))
}

fn asset_path(rel: &str) -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../overseer-ui/assets")
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

fn live_store() -> Store {
    Store::showing(offers())
}

/// The same shops with no Night Market on.
fn shut_store() -> Store {
    let mut raw = offers();
    if let Some(all) = raw.as_object_mut() {
        let next = NOW_MS as f64 / 1000.0 + 3600.0;
        let shut = serde_json::json!({ "active": false, "known": true, "expiresAt": next });
        all.insert("nightMarket".to_owned(), shut);
    }
    Store::showing(raw)
}

fn offers() -> serde_json::Value {
    let now = NOW_MS as f64 / 1000.0;
    let vandal = asset_path("guns/vandal.png");
    let operator = asset_path("guns/operator.png");
    let odin = asset_path("guns/odin.png");
    let card = asset_path("default-card.png");
    let emblem = asset_path("ranks/21.png");
    serde_json::json!({
        "puuid": "me",
        "fetchedAt": now - 600.0,
        "signedIn": true,
        "wallet": { "vp": 1425, "kc": 6752 },
        "daily": {
            "expiresAt": now + 15_480.0,
            "expiresShort": "Today 7 PM",
            "expiresLong": "today at 7:00 PM",
            "refreshedShort": "Yesterday 7 PM",
            "refreshedLong": "yesterday at 7:00 PM",
            "items": [
                { "offerId": "d1", "itemId": "d1", "name": "Prime Vandal", "weapon": "Vandal", "tier": "Premium", "tierColor": "#D1548D", "price": 1775, "seen": true, "art": vandal },
                { "offerId": "d2", "itemId": "d2", "name": "Araxys Operator", "weapon": "Operator", "tier": "Exclusive", "tierColor": "#F5955B", "price": 2175, "seen": true, "art": operator },
                { "offerId": "d3", "itemId": "d3", "name": "BlastX Odin", "weapon": "Odin", "tier": "Exclusive", "tierColor": "#F5955B", "price": 2175, "seen": true, "art": odin },
                { "offerId": "d4", "itemId": "d4", "name": "Kohaku & Matsuba Classic", "weapon": "Classic", "tier": "Deluxe", "tierColor": "#009587", "price": 1275, "seen": true }
            ]
        },
        "accessory": {
            "expiresAt": now + 597_600.0,
            "expiresShort": "Tue 7 PM",
            "expiresLong": "on Tuesday at 7:00 PM",
            "refreshedShort": "Tue 7 PM",
            "refreshedLong": "on Tuesday at 7:00 PM",
            "items": [
                { "offerId": "a1", "itemId": "a1", "kind": "Title", "name": "Bestie", "titleText": "Bestie", "price": 2500 },
                { "offerId": "a2", "itemId": "a2", "kind": "Player Card", "name": "PortDiorama", "price": 5500, "art": card },
                { "offerId": "a3", "itemId": "a3", "kind": "Gun Buddy", "name": "Backpack", "price": 5500, "art": emblem },
                { "offerId": "a4", "itemId": "a4", "kind": "Spray", "name": "This is Really Not Fine", "price": 4000, "art": emblem }
            ]
        },
        "nightMarket": {
            "active": true,
            "known": true,
            "expiresAt": now + 964_800.0,
            "expiresShort": "Tue 7 PM",
            "expiresLong": "on Tuesday at 7:00 PM",
            "items": [
                { "offerId": "nm1", "itemId": "nm1", "name": "Reaver Vandal", "weapon": "Vandal", "tier": "Premium", "tierColor": "#D1548D", "price": 1172, "basePrice": 1775, "discountPct": 34, "seen": true, "art": vandal },
                { "offerId": "nm2", "itemId": "nm2", "name": "Infantry Operator", "weapon": "Operator", "tier": "Select", "tierColor": "#5A9FE2", "price": 508, "basePrice": 875, "discountPct": 42, "seen": true, "art": operator },
                { "offerId": "nm3", "itemId": "nm3", "name": "Prime Odin", "weapon": "Odin", "tier": "Premium", "tierColor": "#D1548D", "price": 1207, "basePrice": 1775, "discountPct": 32, "seen": false, "art": odin },
                { "offerId": "nm4", "itemId": "nm4", "name": "Wasteland Sheriff", "weapon": "Sheriff", "tier": "Deluxe", "tierColor": "#009587", "price": 995, "basePrice": 1275, "discountPct": 22, "seen": false },
                { "offerId": "nm5", "itemId": "nm5", "name": "Gaia's Vengeance Ghost", "weapon": "Ghost", "tier": "Premium", "tierColor": "#D1548D", "price": 1047, "basePrice": 1775, "discountPct": 41, "seen": false },
                { "offerId": "nm6", "itemId": "nm6", "name": "Smite Knife", "weapon": "Melee", "tier": "Select", "tierColor": "#5A9FE2", "price": 1015, "basePrice": 1750, "discountPct": 42, "seen": false }
            ]
        }
    })
}

fn offline_store() -> Store {
    let now = NOW_MS as f64 / 1000.0;
    let card = asset_path("default-card.png");
    let emblem = asset_path("ranks/21.png");
    Store::showing(serde_json::json!({
        "puuid": "me",
        "fetchedAt": now - 90_000.0,
        "signedIn": false,
        "wallet": { "vp": 0, "kc": 6752 },
        "daily": {
            "expiresAt": now - 3600.0,
            "expiresShort": "Today 7 PM",
            "expiresLong": "today at 7:00 PM",
            "refreshedShort": "Today 7 PM",
            "refreshedLong": "today at 7:00 PM",
            "items": [
                { "offerId": "old", "itemId": "old", "name": "Old Skin", "price": 1775, "seen": true }
            ]
        },
        "accessory": {
            "expiresAt": now + 597_600.0,
            "expiresShort": "Tue 7 PM",
            "expiresLong": "on Tuesday at 7:00 PM",
            "refreshedShort": "Tue 7 PM",
            "refreshedLong": "on Tuesday at 7:00 PM",
            "items": [
                { "offerId": "a1", "itemId": "a1", "kind": "Title", "name": "Bestie", "titleText": "Bestie", "price": 2500 },
                { "offerId": "a2", "itemId": "a2", "kind": "Player Card", "name": "PortDiorama", "price": 5500, "art": card },
                { "offerId": "a3", "itemId": "a3", "kind": "Gun Buddy", "name": "Backpack", "price": 5500, "art": emblem },
                { "offerId": "a4", "itemId": "a4", "kind": "Spray", "name": "This is Really Not Fine", "price": 4000, "art": emblem }
            ]
        },
        "nightMarket": {
            "active": false,
            "known": true,
            "expiresAt": now + 3600.0,
            "expiresShort": "Tomorrow 7 PM",
            "expiresLong": "tomorrow at 7:00 PM",
            "items": []
        }
    }))
}

/// An unrated game by somebody with no rank and nothing usual to compare with.
fn unranked() -> Scene {
    let mut you = kept();
    (you.player.rank_tier, you.player.rr) = (Some(0), None);
    Scene::empty()
        .with(Board {
            you: Some(you),
            ..Board::default()
        })
        .played(unrated())
}

fn unrated() -> History {
    let you = serde_json::json!({
        "puuid": "me", "name": "Tenzei#0505", "team": "Blue", "agent": "Brimstone",
        "kills": 14, "deaths": 16, "assists": 5, "acs": 188, "adr": 121, "isSubject": true,
    });
    History::showing(serde_json::json!({ "games": [{
        "matchId": "unrated", "map": "Haven", "mode": "Unrated",
        "startedAt": NOW_MS - 30 * 60_000, "lengthMs": 2_100_000,
        "score": [9, 13], "result": "Defeat", "yourTeam": "Blue", "players": [you],
    }] }))
}

/// `games` with more ranked ones that began so many hours ago.
fn with_more(mut games: serde_json::Value, more: &[(i64, i64)]) -> serde_json::Value {
    let Some(list) = games.get_mut("games").and_then(|g| g.as_array_mut()) else {
        return games;
    };
    let maps = ["Lotus", "Sunset", "Bind", "Split", "Pearl"];
    for (&(hours, rr), map) in more.iter().zip(maps.iter().cycle()) {
        let won = rr > 0;
        list.push(serde_json::json!({
            "matchId": format!("more-{hours}"), "map": map, "mode": "Competitive",
            "startedAt": NOW_MS - hours * 3_600_000, "lengthMs": 2_100_000,
            "score": if won { [13, 8] } else { [9, 13] },
            "result": if won { "Victory" } else { "Defeat" }, "rrDelta": rr, "yourTeam": "Blue",
            "rrAfter": 50, "tierAfter": 14, "rankAfter": "Gold 3", "tierBefore": 14,
            "players": [{
                "puuid": "me", "name": "Tenzei#0505", "team": "Blue", "agent": "Brimstone",
                "kills": 18, "deaths": 14, "assists": 7, "acs": 221, "isSubject": true,
            }],
        }));
    }
    list.sort_by_key(|g| {
        -g.get("startedAt")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0)
    });
    games
}

#[test]
fn every_layout_is_unchanged() {
    let scenes = scenes();

    let mut harness = Harness::builder()
        .with_size(vec2(1200.0, 340.0))
        .build_ui_state(
            |ui, state: &mut Scene| {
                if state.ready {
                    draw(ui, state);
                }
            },
            Scene {
                ready: false,
                ..Scene::of(None)
            },
        );
    design::fonts::install_fonts(&harness.ctx);
    harness.ctx.set_style_of(egui::Theme::Dark, design::style());
    harness.run();

    for (name, size, scene) in scenes {
        harness.set_size(size);
        *harness.state_mut() = scene;
        // One picture's selection isn't a move to the next one's.
        harness
            .ctx
            .data_mut(|d| d.remove::<String>(egui::Id::new(crate::board::LAST_SELECTED)));
        harness.run();
        settle(&mut harness);
        harness.snapshot(name);
    }

    let mut results = settings_shot("settings", vec2(880.0, 2700.0));
    results.extend(settings_shot("settings-small", vec2(540.0, 1100.0)));
    results.extend(settings_shot("settings-wide", vec2(1600.0, 700.0)));
    results.extend(help_shot());
    results.extend(overlay_shot());
    results.extend(history_shot("history", vec2(1200.0, 860.0)));
    results.extend(history_shot("history-wide", vec2(1600.0, 860.0)));
    results.extend(history_shot("history-small", vec2(520.0, 860.0)));
    results.extend(lineups_shot());
    results.extend(harness.take_snapshot_results());
    if let Err(failed) = results.into_result() {
        panic!("{failed}");
    }
}

/// The shut Night Market is the last thing on the page, so it says both
/// whether the page fits and whether anything over it moved.
#[test]
fn a_shut_night_market_needs_no_scrolling_and_nothing_moves_it() {
    use egui_kittest::kittest::Queryable as _;

    let lobby = Scene::of(None).with(alone()).played(an_evening());
    for scene in [home(an_evening()), lobby] {
        let mut harness = Harness::builder()
            .with_size(FULL_SCREEN)
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, scene: &mut Scene| {
                    if scene.ready {
                        design::motion::set_still(ui.ctx(), false);
                        draw(ui, scene);
                    }
                },
                Scene {
                    ready: false,
                    ..Scene::of(None)
                },
            );
        design::fonts::install_fonts(&harness.ctx);
        harness.ctx.set_style_of(egui::Theme::Dark, design::style());
        harness.step();
        *harness.state_mut() = scene.stocked(shut_store());
        harness.step();
        let place = |harness: &Harness<'_, Scene>| {
            harness.get_by_label_contains("Night Market. Closed").rect()
        };
        let first = place(&harness);
        let footer = FULL_SCREEN.y - design::space::XXL;
        assert!(first.bottom() + design::space::MD <= footer, "{first:?}");
        for _ in 0..40 {
            harness.step();
            assert_eq!(place(&harness), first, "it moved as the page came in");
        }
    }
}

fn settle<S>(harness: &mut Harness<'_, S>) {
    let mut frames = 0;
    while harness.ctx.has_requested_repaint() && frames < 120 {
        harness.run();
        frames += 1;
    }
}

const fn machine() -> crate::machine::Machine {
    crate::machine::Machine {
        memory: Some(16 << 30),
        threads: 8,
        card: true,
    }
}

fn past_games() -> serde_json::Value {
    const RANKS: [&str; 6] = [
        "Gold 1",
        "Gold 2",
        "Gold 3",
        "Platinum 1",
        "Platinum 2",
        "Platinum 3",
    ];
    let line = |name: &str, team: &str, agent: &str, k: u32, d: u32, a: u32, acs: u32| {
        let at = (k + a) as usize % RANKS.len();
        let peak = (at + (d as usize % 3)).min(RANKS.len() - 1);
        let casts = if name == "Tenzei#0505" {
            [8, 9, 56, 3]
        } else {
            [
                6 + a.rem_euclid(7),
                8 + k.rem_euclid(6),
                18 + (k + a).rem_euclid(24),
                1 + k.div_euclid(8),
            ]
        };
        serde_json::json!({
            "puuid": name, "name": name, "team": team, "agent": agent,
            "kills": k, "deaths": d, "assists": a, "acs": acs,
            "adr": (f64::from(acs) * 0.6).round(), "hsPct": 18 + k.rem_euclid(9), "kast": 64 + a.rem_euclid(30),
            "firstBloods": k.rem_euclid(5), "casts": casts, "isSubject": name == "Tenzei#0505",
            "tier": 12 + at, "rank": RANKS.get(at), "peak": 12 + peak, "peakRank": RANKS.get(peak),
            "met": (k + d) % 3,
        })
    };
    serde_json::json!({
        "asked": 5,
        "games": [
            {
                "matchId": "m1", "map": "Haven", "mode": "Competitive",
                "startedAt": NOW_MS - 3 * 3_600_000, "lengthMs": 2_280_000, "rounds": 24,
                "score": [13, 11], "result": "Victory", "rrDelta": 27, "yourTeam": "Blue",
                "rrAfter": 14, "tierAfter": 15, "rankAfter": "Platinum 1", "tierBefore": 14,
                "usual": {"games": 20, "kd": 1.12, "acs": 214.6, "adr": 139.2, "hsPct": 23.1, "kast": 74.0},
                "abilities": [
                    {"key": "C", "name": "Stim Beacon", "casts": 8, "perRound": 0.33, "peers": 0.51},
                    {"key": "Q", "name": "Incendiary", "casts": 9, "perRound": 0.38, "peers": 0.38},
                    {"key": "E", "name": "Sky Smoke", "casts": 56, "perRound": 2.33, "peers": 1.97},
                    {"key": "X", "name": "Orbital Strike", "casts": 3, "perRound": 0.12, "peers": 0.10},
                ],
                "players": [
                    line("Tenzei#0505", "Blue", "Brimstone", 21, 15, 15, 242),
                    line("Vexlyn#4AM", "Red", "Clove", 24, 17, 6, 268),
                    line("ChronoKale#kale", "Blue", "Jett", 19, 16, 4, 231),
                    line("Aspasito#777", "Red", "Phoenix", 18, 18, 7, 214),
                    line("f0rsook#1231", "Blue", "Sova", 15, 14, 11, 198),
                    line("Lessless#2211", "Red", "Yoru", 16, 19, 3, 190),
                    line("Alfajores#7z", "Blue", "Killjoy", 13, 15, 6, 171),
                    line("Boastful#yuh", "Red", "Skye", 12, 18, 13, 162),
                    line("CryoCellar#ice", "Blue", "Omen", 11, 17, 9, 150),
                    line("Derkovic#003", "Red", "Viper", 10, 19, 8, 139),
                ],
            },
            {
                "matchId": "m2", "map": "Abyss", "mode": "Competitive",
                "startedAt": NOW_MS - 24 * 3_600_000, "lengthMs": 2_040_000,
                "score": [10, 13], "result": "Defeat", "rrDelta": -22, "yourTeam": "Blue",
                "rrAfter": 87, "tierAfter": 14, "rankAfter": "Gold 3", "tierBefore": 15,
                "players": [line("Tenzei#0505", "Blue", "Brimstone", 14, 15, 9, 206)],
            },
            {
                "matchId": "m3", "map": "Corrode", "mode": "Swiftplay",
                "startedAt": NOW_MS - 3 * 86_400_000, "lengthMs": 720_000,
                "score": [5, 3], "result": "Victory", "yourTeam": "Blue",
                "players": [line("Tenzei#0505", "Blue", "Brimstone", 10, 6, 6, 378)],
            },
        ],
    })
}

fn noted_history() -> History {
    let moves = [
        16, -14, 21, -19, 15, 24, -17, 19, -20, 22, 17, -23, 18, -16, 20, -15, 14,
    ];
    let hours: Vec<(i64, i64)> = (100..).step_by(9).zip(moves).collect();
    let mut history = History::showing(with_more(past_games(), &hours));
    history.notes.set(
        "m1",
        Note {
            text: "Duo with ChronoKale, held B the whole second half".to_owned(),
            ..Note::default()
        },
    );
    history
}

/// The clock the History snapshot reads, so "3 hours ago" stays true.
const NOW_MS: i64 = 1_790_000_000_000;

fn history_shot(name: &str, size: egui::Vec2) -> egui_kittest::SnapshotResults {
    let mut shot = Harness::builder().with_size(size).build_ui_state(
        |ui, state: &mut (bool, History)| {
            if state.0 {
                let _noted = state.1.show(ui, NOW_MS, true);
            }
        },
        (false, noted_history()),
    );
    design::fonts::install_fonts(&shot.ctx);
    shot.ctx.set_style_of(egui::Theme::Dark, design::style());
    shot.run();
    shot.state_mut().0 = true;
    shot.run();
    shot.run();
    shot.snapshot(name);
    shot.take_snapshot_results()
}

fn redrawn_atlas() -> serde_json::Value {
    let mut atlas = an_atlas();
    if let Some(ascent) = atlas.pointer_mut("/maps/0").and_then(|m| m.as_object_mut()) {
        ascent.insert("changed".to_owned(), 2000.0.into());
    }
    let lineups = atlas.pointer_mut("/lineups").and_then(|l| l.as_array_mut());
    for (lineup, saved) in lineups.into_iter().flatten().zip([1000.0, 1500.0, 3000.0]) {
        if let Some(lineup) = lineup.as_object_mut() {
            lineup.insert("saved".to_owned(), saved.into());
        }
    }
    atlas
}

fn an_atlas() -> serde_json::Value {
    let callouts = [
        ("A Site", 0.3501, 0.1425),
        ("B Site", 0.2855, 0.7373),
        ("A Main", 0.4842, 0.2007),
        ("A Lobby", 0.6029, 0.259),
        ("A Tree", 0.3982, 0.2946),
        ("A Garden", 0.2853, 0.3091),
        ("B Main", 0.405, 0.7121),
        ("B Lobby", 0.7166, 0.6776),
        ("Mid Market", 0.2985, 0.497),
        ("Mid Courtyard", 0.4928, 0.4877),
        ("Mid Catwalk", 0.525, 0.4111),
        ("Mid Link", 0.5143, 0.6175),
    ]
    .map(|(name, x, y)| serde_json::json!({ "name": name, "at": [x, y] }));
    let kit = |name: &str, [c, q, e, x]: [&str; 4]| {
        serde_json::json!({ "name": name, "abilities": [
            { "key": "C", "name": c }, { "key": "Q", "name": q },
            { "key": "E", "name": e }, { "key": "X", "name": x },
        ]})
    };
    serde_json::json!({
        "maps": [{ "name": "Ascent", "sites": ["A", "B"], "callouts": callouts, "scale": 0.000_07 }],
        "agents": [
            kit("Brimstone", ["Stim Beacon", "Incendiary", "Sky Smoke", "Orbital Strike"]),
            kit("Viper", ["Snake Bite", "Poison Cloud", "Toxic Screen", "Viper's Pit"]),
            kit("Killjoy", ["Nanoswarm", "Alarmbot", "Turret", "Lockdown"]),
        ],
        "lineups": [
            { "id": "brim-a", "map": "Ascent", "agent": "Brimstone", "ability": "Incendiary",
              "side": "attack", "site": "A", "title": "A Main to Default",
              "notes": "Stand in the corner of A Main, aim at the top of the pillar and throw.",
              "stand": [0.52, 0.22], "land": [0.36, 0.13],
              "clip": { "source": "https://example.com/v", "from": 70.0, "to": 77.0, "volume": 60, "file": "C:/clip.mp4" } },
            { "id": "brim-b", "map": "Ascent", "agent": "Brimstone", "ability": "Incendiary",
              "side": "defense", "site": "B", "title": "B Main Retake", "stand": [0.2, 0.62], "land": [0.36, 0.71] },
            { "id": "kj-a", "map": "Ascent", "agent": "Killjoy", "ability": "Nanoswarm",
              "side": "defense", "site": "A", "title": "A Generator", "stand": [0.3, 0.3], "land": [0.33, 0.17] },
        ],
        "drawings": { "Ascent": [
            { "kind": "circle", "colour": "#FF4655", "a": [0.36, 0.13], "b": [0.40, 0.13] },
            { "kind": "cone", "colour": "#18E5A7", "a": [0.52, 0.45], "b": [0.52, 0.30], "spread": 50.0 },
            { "kind": "rect", "colour": "#7AA2FF", "a": [0.62, 0.62], "b": [0.74, 0.70] },
            { "kind": "oval", "colour": "#C58BFF", "a": [0.24, 0.45], "b": [0.34, 0.52] },
            { "kind": "triangle", "colour": "#FFC845", "a": [0.45, 0.80], "b": [0.45, 0.75] },
            { "kind": "text", "colour": "#F2EFE8", "a": [0.60, 0.40], "b": [0.60, 0.40], "text": "Stack here" },
            { "kind": "brush", "colour": "#FF8A3D", "a": [0.10, 0.70], "b": [0.30, 0.86], "width": 0.008,
              "points": [[0.10, 0.70], [0.14, 0.74], [0.19, 0.76], [0.24, 0.80], [0.27, 0.84], [0.30, 0.86]] },
            { "kind": "textbox", "colour": "#9ADEFF", "a": [0.70, 0.10], "b": [0.95, 0.22],
              "text": "Smoke heaven first, then the molly on default once it lands" },
        ] },
        "tools": { "ytdlp": true, "ffmpeg": true, "ffplay": true },
    })
}

fn show_lineups(ui: &mut Ui, lineups: &mut Lineups, bridge: &Bridge, turn: MapTurn) {
    let prefs = crate::lineups::Prefs {
        autoplay: false,
        ..crate::lineups::Prefs::default()
    };
    lineups.show(
        ui,
        (bridge, std::path::Path::new(".")),
        true,
        (
            1.0,
            prefs,
            crate::lineups::Look {
                turn,
                names: false,
                showing: crate::settings::Showing::Both,
                area: None,
                agent: "Brimstone",
                slow: false,
                redraws: &crate::settings::RedrawSettings::default(),
            },
        ),
    );
}

fn lineups_harness(
    size: egui::Vec2,
    lineups: Lineups,
    turn: MapTurn,
) -> Harness<'static, (bool, Lineups, Bridge)> {
    let mut shot = Harness::builder().with_size(size).build_ui_state(
        move |ui, state: &mut (bool, Lineups, Bridge)| {
            if state.0 {
                show_lineups(ui, &mut state.1, &state.2, turn);
            }
        },
        (
            false,
            lineups,
            Bridge::start(std::path::Path::new("."), || {}),
        ),
    );
    design::fonts::install_fonts(&shot.ctx);
    shot.ctx.set_style_of(egui::Theme::Dark, design::style());
    shot.ctx
        .options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
    shot.run();
    shot.state_mut().0 = true;
    shot.run();
    shot.run();
    shot
}

fn lineups_shot() -> egui_kittest::SnapshotResults {
    let mut results = egui_kittest::SnapshotResults::default();
    // The small ones are what Lineups gets in the smallest window, 520 by
    // 360, once the masthead and the footer have theirs.
    let (full, small) = (vec2(1200.0, 820.0), vec2(520.0, 280.0));
    for (name, mode, size) in [
        ("lineups", "browse", full),
        ("lineup-edit", "write", full),
        ("lineup-draw", "draw", full),
        ("lineup-sandbox", "sandbox", full),
        ("lineup-text", "text", full),
        ("lineup-any", "any", full),
        ("lineup-note", "note", full),
        ("lineup-redrawn", "redrawn", full),
        ("lineup-ruler", "ruler", full),
        ("lineups-small", "browse", small),
        ("lineup-edit-small", "write", small),
    ] {
        let screen = Lineups::showing(
            if mode == "redrawn" {
                redrawn_atlas()
            } else {
                an_atlas()
            },
            (mode == "browse").then_some("brim-a"),
            match mode {
                "note" | "redrawn" | "ruler" => "browse",
                other => other,
            },
        );
        let mut shot = lineups_harness(size, screen, MapTurn::Drawn);
        if mode == "ruler" {
            measure(&mut shot);
        }
        if mode == "note" {
            shot.hover_at(egui::pos2(425.0, 220.0));
            for _ in 0..8 {
                shot.step();
            }
            shot.run();
        }
        shot.snapshot(name);
        results.extend(shot.take_snapshot_results());
    }
    results
}

fn drag(shot: &mut Harness<'_, (bool, Lineups, Bridge)>, from: egui::Pos2, to: egui::Pos2) {
    shot.hover_at(from);
    shot.run();
    shot.drag_at(from);
    shot.run();
    for t in [0.25, 0.5, 0.75, 1.0] {
        shot.hover_at(from.lerp(to, t));
        shot.run();
    }
    shot.drop_at(to);
    shot.run();
}

fn measure(shot: &mut Harness<'_, (bool, Lineups, Bridge)>) {
    shot.key_press(egui::Key::M);
    shot.run();
    drag(shot, egui::pos2(300.0, 640.0), egui::pos2(560.0, 640.0));
}

fn screen(mode: &str) -> Harness<'static, (bool, Lineups, Bridge)> {
    lineups_harness(
        vec2(1200.0, 820.0),
        Lineups::showing(an_atlas(), None, mode),
        MapTurn::Drawn,
    )
}

#[test]
fn a_drag_on_the_map_places_a_lineup_and_moves_a_shape() {
    let (from, to) = (egui::pos2(620.0, 300.0), egui::pos2(700.0, 450.0));
    let mut browse = screen("browse");
    drag(&mut browse, from, to);
    assert!(
        browse.state().1.placed().is_none(),
        "browsing, a drag started a lineup"
    );

    let mut add = screen("add");
    drag(&mut add, from, to);
    let Some(Lineup {
        stand: Some([sx, sy]),
        land: Some([lx, ly]),
        ..
    }) = add.state().1.placed()
    else {
        panic!("a drag across the map should place both ends of a lineup");
    };
    assert!(
        (0.08..0.14).contains(&(lx - sx)) && (0.16..0.24).contains(&(ly - sy)),
        "it landed {:?} away from where it was thrown",
        (lx - sx, ly - sy)
    );

    let mut draw = screen("draw");
    let before = draw.state().1.sketched().unwrap().to_vec();
    drag(
        &mut draw,
        egui::pos2(543.5, 546.5),
        egui::pos2(603.5, 546.5),
    );
    let after = draw.state().1.sketched().unwrap().to_vec();
    assert_eq!(after.len(), before.len(), "moving a shape drew a new one");
    let (was, now) = (before.get(2).unwrap(), after.get(2).unwrap());
    assert_eq!(now.kind, "rect");
    let (dx, dy) = (now.a[0] - was.a[0], now.a[1] - was.a[1]);
    assert!(
        (0.06..0.10).contains(&dx) && dy.abs() < 0.005,
        "the rectangle moved by {:?}",
        (dx, dy)
    );
    assert!(
        (now.b[0] - was.b[0] - dx).abs() < 1e-5 && (now.b[1] - was.b[1] - dy).abs() < 1e-5,
        "the rectangle changed size"
    );

    drag(
        &mut draw,
        egui::pos2(150.0, 650.0),
        egui::pos2(230.0, 700.0),
    );
    assert_eq!(
        draw.state().1.sketched().unwrap().len(),
        before.len() + 1,
        "a drag away from every dot draws"
    );
}

fn sketched(shot: &Harness<'_, (bool, Lineups, Bridge)>) -> Vec<overseer_core::Drawing> {
    shot.state().1.sketched().unwrap().to_vec()
}

#[test]
fn a_right_click_or_leaving_the_window_ends_a_drag_without_harm() {
    let button = |pos, button, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (dot, away) = (egui::pos2(543.5, 546.5), egui::pos2(603.5, 546.5));
    let hold = || {
        let mut draw = screen("draw");
        draw.hover_at(dot);
        draw.run();
        draw.drag_at(dot);
        draw.run();
        draw.hover_at(away);
        draw.run();
        draw
    };
    let mut draw = hold();
    let before = sketched(&draw).len();
    for pressed in [true, false] {
        draw.event(button(away, egui::PointerButton::Secondary, pressed));
        draw.step();
    }
    draw.run();
    assert_eq!(sketched(&draw).len(), before, "the shape was deleted");

    let start = sketched(&screen("draw"));
    let mut draw = hold();
    assert_ne!(sketched(&draw), start);
    draw.event(egui::Event::WindowFocused(false));
    draw.run();
    draw.hover_at(egui::pos2(700.0, 600.0));
    draw.run();
    assert_eq!(sketched(&draw), start, "it still follows the pointer");
}

#[test]
fn escape_and_the_ruler_put_back_what_is_dragged() {
    let start = sketched(&screen("draw"));
    for key in [egui::Key::Escape, egui::Key::M] {
        let mut draw = screen("draw");
        draw.hover_at(egui::pos2(543.5, 546.5));
        draw.run();
        draw.drag_at(egui::pos2(543.5, 546.5));
        draw.run();
        draw.hover_at(egui::pos2(603.5, 546.5));
        draw.run();
        assert_ne!(sketched(&draw), start);
        draw.key_press(key);
        draw.run();
        assert_eq!(sketched(&draw), start, "{key:?}");
        draw.drop_at(egui::pos2(603.5, 546.5));
        draw.run();
        assert_eq!(sketched(&draw), start, "{key:?}, then let go");
    }
}

#[test]
fn a_slow_press_on_the_ruler_button_stays_off_the_map() {
    let mut text = screen("text");
    let before = sketched(&text).len();
    let button = egui::pos2(737.0, 776.0);
    text.hover_at(button);
    text.run();
    text.drag_at(button);
    for _ in 0..8 {
        text.step();
    }
    text.drop_at(button);
    text.run();
    assert_eq!(sketched(&text).len(), before);
}

#[test]
fn ctrl_z_in_one_label_leaves_the_words_of_another_alone() {
    let mut text = screen("text");
    let words = egui::pos2(900.0, 225.0);
    let click = |shot: &mut Harness<'_, (bool, Lineups, Bridge)>, at| {
        shot.hover_at(at);
        shot.run();
        shot.drag_at(at);
        shot.drop_at(at);
        shot.run();
    };
    click(&mut text, words);
    text.event(egui::Event::Text(" now".to_owned()));
    // Long enough for the box to count it as a change of its own.
    for _ in 0..120 {
        text.step();
    }
    let label = |shot: &Harness<'_, (bool, Lineups, Bridge)>, at: usize| {
        sketched(shot).get(at).map(|s| s.text.clone())
    };
    let first = label(&text, 5).unwrap();
    assert!(first.contains(" now"), "{first}");
    text.state_mut().1.pick_another("Flash");
    text.run();
    click(&mut text, words);
    text.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    text.run();
    assert_eq!(label(&text, 8).as_deref(), Some("Flash"));
}

#[test]
fn undo_takes_back_a_drawing_and_not_the_words_typed_before_it() {
    let mut text = screen("text");
    let start = sketched(&text).len();
    text.hover_at(egui::pos2(900.0, 225.0));
    text.run();
    text.drag_at(egui::pos2(900.0, 225.0));
    text.drop_at(egui::pos2(900.0, 225.0));
    text.run();
    text.event(egui::Event::Text(" now".to_owned()));
    text.run();
    drag(
        &mut text,
        egui::pos2(200.0, 300.0),
        egui::pos2(260.0, 340.0),
    );
    assert_eq!(sketched(&text).len(), start + 1);
    let (command, z) = (egui::Modifiers::COMMAND, egui::Key::Z);
    text.key_press_modifiers(command, z);
    text.run();
    let undone = sketched(&text);
    assert_eq!(undone.len(), start);
    assert!(undone.get(5).is_some_and(|s| s.text.contains(" now")));
    text.key_press_modifiers(command | egui::Modifiers::SHIFT, z);
    text.run();
    assert_eq!(sketched(&text), undone, "a redo undid one more");
}

#[test]
fn a_new_text_box_is_typed_into_and_undone_while_it_is_empty() {
    use egui_kittest::kittest::Queryable as _;

    let mut text = screen("text");
    let start = sketched(&text);
    text.get_by_label("Text Box").click();
    text.run();
    let mut place = |y: f32| {
        drag(&mut text, egui::pos2(150.0, y), egui::pos2(230.0, y + 40.0));
    };
    place(300.0);
    place(650.0);
    assert!(
        text.ctx.text_edit_focused(),
        "letters would act as shortcuts"
    );
    text.event(egui::Event::Text("Rotate".to_owned()));
    text.run();
    let boxes = sketched(&text);
    let said: Vec<&str> = boxes
        .iter()
        .skip(start.len())
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(said, ["", "Rotate"]);

    drag(
        &mut text,
        egui::pos2(150.0, 400.0),
        egui::pos2(230.0, 440.0),
    );
    let (command, z) = (egui::Modifiers::COMMAND, egui::Key::Z);
    text.key_press_modifiers(command, z);
    text.run();
    assert_eq!(sketched(&text), boxes, "Ctrl+Z went to the empty box");
    text.key_press_modifiers(command, z);
    text.run();
    assert_ne!(sketched(&text), boxes, "only the first Ctrl+Z got through");
}

#[test]
fn undo_after_a_slider_is_for_the_drawing() {
    use egui_kittest::kittest::Queryable as _;

    let mut text = screen("text");
    let words = egui::pos2(900.0, 225.0);
    text.hover_at(words);
    text.run();
    text.drag_at(words);
    text.drop_at(words);
    text.run();
    text.event(egui::Event::Text(" now".to_owned()));
    text.run();
    let typed = sketched(&text);
    let slider = text.get_by_label("Opacity").rect();
    drag(
        &mut text,
        slider.right_center() - vec2(12.0, 0.0),
        slider.center(),
    );
    assert_ne!(sketched(&text), typed, "the slider wasn't dragged");
    text.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    text.run();
    assert_eq!(sketched(&text), typed);
}

#[test]
fn the_number_beside_a_slider_is_edited_like_any_other() {
    use egui_kittest::kittest::Queryable as _;

    let number = |shot: &Harness<'_, (bool, Lineups, Bridge)>| {
        shot.get_all_by_role(egui::accesskit::Role::SpinButton)
            .last()
            .unwrap()
            .rect()
    };
    let mut text = screen("text");
    let start = sketched(&text);
    let at = number(&text);
    text.hover_at(at.center());
    text.run();
    text.drag_at(at.center());
    text.drop_at(at.center());
    text.run();
    assert!(text.ctx.text_edit_focused(), "the number wasn't opened");
    drag(
        &mut text,
        at.right_center() - vec2(4.0, 0.0),
        at.left_center() - vec2(30.0, 0.0),
    );
    assert!(text.ctx.text_edit_focused(), "marking digits closed it");
    assert_eq!(sketched(&text), start, "marking digits changed the number");

    let mut empty = screen("text");
    empty.get_by_label("Text Box").click();
    empty.run();
    drag(
        &mut empty,
        egui::pos2(150.0, 300.0),
        egui::pos2(230.0, 340.0),
    );
    let placed = sketched(&empty);
    assert_eq!(placed.len(), start.len() + 1);
    let at = number(&empty).center();
    empty.hover_at(at);
    empty.run();
    empty.drag_at(at);
    empty.drop_at(at);
    empty.run();
    assert!(empty.ctx.text_edit_focused(), "the number wasn't opened");
    empty.key_press(egui::Key::Delete);
    empty.run();
    assert_eq!(sketched(&empty), placed, "Delete went to the drawing");
}

#[test]
fn a_slow_click_puts_a_label_down() {
    let mut text = screen("text");
    let before = sketched(&text);
    let at = |x: f32, y: f32| egui::pos2(x, y);

    text.hover_at(at(200.0, 300.0));
    text.run();
    text.drag_at(at(200.0, 300.0));
    for _ in 0..60 {
        text.step();
    }
    text.drop_at(at(200.0, 300.0));
    text.run();
    let after = sketched(&text);
    assert_eq!(
        after.len(),
        before.len() + 1,
        "a slow click put nothing down"
    );
    assert_eq!(after.last().map(|s| s.kind.as_str()), Some("text"));
}

#[test]
fn the_sandbox_keeps_nothing() {
    let mut sandbox = screen("sandbox");
    let before = sandbox.state().1.sketched().unwrap().len();
    drag(
        &mut sandbox,
        egui::pos2(200.0, 300.0),
        egui::pos2(200.0, 300.0),
    );
    let drawn = sandbox.state().1.sketched().unwrap();
    assert_eq!(drawn.len(), before + 1, "a click put nothing down");
    let last = drawn.last().unwrap();
    assert_eq!((last.kind.as_str(), last.text.as_str()), ("stamp", "Viper"));
    drag(
        &mut sandbox,
        egui::pos2(150.0, 650.0),
        egui::pos2(230.0, 700.0),
    );
    assert_eq!(
        sandbox.state().1.unsaved_maps(),
        0,
        "the sandbox kept a drawing"
    );
}

#[test]
#[ignore = "needs LINEUPS_ATLAS and STRESS_OUT"]
fn lineups_live() {
    let (Ok(atlas), Ok(out)) = (std::env::var("LINEUPS_ATLAS"), std::env::var("STRESS_OUT")) else {
        return;
    };
    let atlas: serde_json::Value = serde_json::from_slice(&std::fs::read(atlas).unwrap()).unwrap();
    let picked = atlas
        .pointer("/lineups/0/id")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned);
    for (name, mode) in [
        ("lineups-live", "browse"),
        ("lineup-edit-live", "write"),
        ("lineup-any-live", "any"),
        ("lineup-draw-live", "draw"),
    ] {
        let mut shot = lineups_harness(
            vec2(1600.0, 1000.0),
            Lineups::showing(atlas.clone(), picked.as_deref(), mode),
            MapTurn::Attack,
        );
        shot.render()
            .unwrap()
            .save(format!("{out}/{name}.png"))
            .unwrap();
    }
}

fn overlay_shot() -> egui_kittest::SnapshotResults {
    let mut results = overlay_frame(
        Board {
            win_prob: Some(54.0),
            ..sample()
        },
        "overlay",
    );
    let full = sample();
    let main = |agent: &str, games: u32, role: &str| overseer_core::TopAgent {
        agent: Some(agent.to_owned()),
        games: Some(games),
        role: Some(role.to_owned()),
    };
    let mut players: Vec<Player> = full
        .players
        .iter()
        .filter(|p| p.team == full.self_team)
        .cloned()
        .collect();
    for (p, mains) in players.iter_mut().filter(|p| !p.is_self).zip([
        [
            main("Jett", 9, "Duelist"),
            main("Raze", 6, "Duelist"),
            main("Omen", 3, "Controller"),
        ],
        [
            main("Sova", 7, "Initiator"),
            main("Killjoy", 5, "Sentinel"),
            main("Viper", 4, "Controller"),
        ],
    ]) {
        p.agent = None;
        p.top_agents = mains.to_vec();
    }
    let ours = Board {
        state: Some("PREGAME".to_owned()),
        score: None,
        players,
        ..sample()
    };
    results.extend(overlay_frame(ours, "overlay-agent-select"));
    results.extend(greeting_frame());
    results
}

fn overlay_frame(board: Board, name: &str) -> egui_kittest::SnapshotResults {
    let mut shot = Harness::builder()
        .with_size(vec2(crate::overlay::WIDTH, crate::overlay::CEILING))
        .build_ui_state(
            move |ui, ready: &mut bool| {
                if !*ready {
                    return;
                }
                crate::overlay::contents(ui, &mut |ui: &mut Ui| {
                    let corner = ui.max_rect();
                    overlay_board(ui, &board);
                    let _hide = crate::overlay::hide_button(ui, corner);
                });
            },
            false,
        );
    design::fonts::install_fonts(&shot.ctx);
    shot.ctx.set_style_of(egui::Theme::Dark, design::style());
    shot.run();
    *shot.state_mut() = true;
    shot.run();
    shot.run();
    shot.snapshot(name);
    shot.take_snapshot_results()
}

fn overlay_board(ui: &mut Ui, board: &Board) {
    let _drew = crate::board::draw(
        ui,
        &crate::board::Scene {
            board,
            sort: &Sort::default(),
            selected: None,
            notes: &Notes::default(),
            hidden: &[],
            enemies_first: true,
            team_kd: crate::settings::TeamKd::Weighted,
            place: crate::board::Place::Overlay,
            still: true,
            since: 10.0,
            lost: false,
            recap: None,
            store: None,
        },
    );
}

fn greeting_frame() -> egui_kittest::SnapshotResults {
    let mut greeting = Harness::builder()
        // The harness's own panel keeps 8 points round the edge.
        .with_size(vec2(crate::overlay::WIDTH + 16.0, crate::overlay::GREETING + 16.0))
        .build_ui_state(
            |ui, ready: &mut bool| {
                if *ready {
                    crate::overlay::contents(ui, &mut |ui: &mut Ui| {
                        let _drew = crate::overlay::greeting(ui);
                    });
                }
            },
            false,
        );
    design::fonts::install_fonts(&greeting.ctx);
    greeting
        .ctx
        .set_style_of(egui::Theme::Dark, design::style());
    greeting.run();
    *greeting.state_mut() = true;
    greeting.run();
    greeting.snapshot("overlay-greeting");
    greeting.take_snapshot_results()
}

fn help_shot() -> egui_kittest::SnapshotResults {
    let mut shot = Harness::builder()
        .with_size(vec2(880.0, 1300.0))
        .build_ui_state(
            |ui, ready: &mut bool| {
                if *ready {
                    view::help(ui);
                }
            },
            false,
        );
    design::fonts::install_fonts(&shot.ctx);
    shot.ctx.set_style_of(egui::Theme::Dark, design::style());
    shot.run();
    *shot.state_mut() = true;
    shot.run();
    shot.run();
    shot.snapshot("help");
    shot.take_snapshot_results()
}

fn settings_shot(name: &str, size: egui::Vec2) -> egui_kittest::SnapshotResults {
    let mut shot = Harness::builder().with_size(size).build_ui_state(
        |ui, state: &mut (bool, Settings)| {
            if state.0 {
                view::settings(
                    ui,
                    &mut state.1,
                    (Quality::Rich, None, &machine()),
                    (
                        view::Trouble {
                            hotkey: Some("Access is denied."),
                            tray: Some("assets/overseer.ico: not found"),
                        },
                        std::path::Path::new("."),
                        // The proxy isn't running, so the switch says
                        // what turning it on will do.
                        &mut {
                            let mut offline = crate::offline::Offline::default();
                            offline.state = Some(crate::offline::State::default());
                            offline
                        },
                    ),
                );
            }
        },
        (false, Settings::default()),
    );
    design::fonts::install_fonts(&shot.ctx);
    shot.ctx.set_style_of(egui::Theme::Dark, design::style());
    shot.run();
    shot.state_mut().0 = true;
    shot.run();
    shot.run();
    shot.snapshot(name);
    shot.take_snapshot_results()
}

#[test]
fn a_setting_is_named_and_works_from_the_keyboard() {
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let mut shot = Harness::builder()
        .with_size(vec2(880.0, 2300.0))
        .build_ui_state(
            |ui, state: &mut (bool, Settings)| {
                if state.0 {
                    view::settings(
                        ui,
                        &mut state.1,
                        (Quality::Rich, None, &machine()),
                        (
                            view::Trouble {
                                hotkey: None,
                                tray: None,
                            },
                            std::path::Path::new("."),
                            &mut crate::offline::Offline::default(),
                        ),
                    );
                }
            },
            (false, Settings::default()),
        );
    design::fonts::install_fonts(&shot.ctx);
    shot.run();
    shot.state_mut().0 = true;
    shot.run();
    let first = shot.get_by_label("Enemies First").accesskit_node();
    assert_eq!(first.role(), Role::CheckBox);
    assert_eq!(first.toggled(), Some(Toggled::True));
    let corner = shot.get_by_label("Top Right").accesskit_node();
    assert_eq!(corner.role(), Role::RadioButton);

    shot.key_press(egui::Key::Tab);
    shot.run();
    assert!(
        shot.ctx.memory(egui::Memory::focused).is_some(),
        "Tab put the keyboard on nothing"
    );
    shot.get_by_label("Enemies First").focus();
    shot.run();
    shot.key_press(egui::Key::Space);
    shot.run();
    assert!(
        !shot.state().1.enemies_first,
        "Space didn't flip the switch"
    );
}

#[test]
fn a_row_says_who_it_is() {
    use egui_kittest::kittest::Queryable as _;
    let mut shot = Harness::builder()
        .with_size(vec2(860.0, 480.0))
        .build_ui_state(
            |ui, state: &mut Scene| {
                if state.ready {
                    draw(ui, state);
                }
            },
            Scene {
                ready: false,
                ..Scene::of(None)
            },
        );
    design::fonts::install_fonts(&shot.ctx);
    shot.run();
    shot.state_mut().ready = true;
    shot.run();
    assert!(
        shot.query_by_label(
            "Vexlyn#4AM, Clove, Immortal 1, K/D 1.79, maybe in a party of 3, worth a look, Level 43, peak Immortal 1"
        )
        .is_some()
    );
}
