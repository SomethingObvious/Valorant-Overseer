//! The data layer, a client of the Python bridge that owns every request to
//! Riot. The window goes through this crate so the native reads planned in
//! `crates/README.md` can replace the bridge one endpoint at a time.

pub mod board;
pub mod bridge;
pub mod games;
pub mod lineups;
pub mod profile;
pub mod store;

pub use board::{
    AutoTag, Board, BriefLine, Encounter, Evidence, LockProgress, MapWinRate, Meeting, Party,
    Player, Reading, Saved, Score, Session, SessionPoint, ShieldAdvice, ShieldWorth, Skin,
    StackGuess, Streak, TeamStats, Tendencies, TendencyBuy, TendencyFinding, TendencyGun, TopAgent,
    WeaponSkin,
};
pub use bridge::{Bridge, Event, Status};
pub use games::{AbilityCasts, Game, Line, Recent, Usual};
pub use lineups::{Ability, Atlas, Clip, Drawing, Kit, Lineup, Plan, Tools};
pub use profile::{CareerMatch, CoPlayer, Profile};
pub use store::{AccessoryOffer, NightMarket, StoreSection, Storefront, Wallet, WeaponOffer};
