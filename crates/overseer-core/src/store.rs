//! Your Daily Shop, Accessory Shop, and Night Market, cached by the backend
//! until each rotation expires.

use serde::Deserialize;

use crate::board::number;

/// The store payload returned by `handle_data_request("storefront")` in
/// `backend/app.py`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Storefront {
    /// Account this store belongs to, when known.
    pub puuid: Option<String>,
    /// When the backend last fetched live store data from Riot, in epoch seconds.
    pub fetched_at: Option<f64>,
    /// Whether the Riot Client was signed in when this snapshot was built.
    pub signed_in: bool,
    /// Current VP and Kingdom Credits balances, when fetched.
    pub wallet: Wallet,
    /// The four daily rotating weapon skins.
    pub daily: StoreSection<WeaponOffer>,
    /// The four weekly Kingdom Credits cosmetics.
    pub accessory: StoreSection<AccessoryOffer>,
    /// The seasonal six-skin discounted Night Market.
    pub night_market: NightMarket,
    /// Optional status note (for example, region unknown or rate-limited).
    pub note: Option<String>,
}

/// Current VALORANT Points and Kingdom Credits balances.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Wallet {
    /// VALORANT Points balance.
    #[serde(deserialize_with = "number::whole")]
    pub vp: Option<u32>,
    /// Kingdom Credits balance.
    #[serde(deserialize_with = "number::whole")]
    pub kc: Option<u32>,
}

/// One rotating shop section with its items and wall-clock rotation timestamps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoreSection<T> {
    /// Items currently in this shop rotation.
    pub items: Vec<T>,
    /// Wall-clock epoch seconds when this rotation expires.
    pub expires_at: Option<f64>,
    /// Compact local rotation time for the section header, like `"Tue 7 PM"`.
    pub expires_short: Option<String>,
    /// Full local rotation time for notices, like `"on Tuesday at 7:00 PM"`.
    pub expires_long: Option<String>,
    /// Compact local time of the most recent rotation when expired.
    pub refreshed_short: Option<String>,
    /// Full local time of the most recent rotation when expired.
    pub refreshed_long: Option<String>,
}

impl<T> Default for StoreSection<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            expires_at: None,
            expires_short: None,
            expires_long: None,
            refreshed_short: None,
            refreshed_long: None,
        }
    }
}

/// A weapon skin offer in the Daily Shop or Night Market.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WeaponOffer {
    /// Riot's offer id, used to persist local Night Market reveals.
    pub offer_id: Option<String>,
    /// Skin level UUID from Riot.
    pub item_id: Option<String>,
    /// Full skin display name, like `"Prime Vandal"`.
    pub name: Option<String>,
    /// Weapon family name, like `"Vandal"`.
    pub weapon: Option<String>,
    /// Edition tier short name, like `"Premium"` or `"Deluxe"`.
    pub tier: Option<String>,
    /// Edition tier accent hex colour, like `"#D1548D"`.
    pub tier_color: Option<String>,
    /// Price in VP (the discounted price for Night Market offers).
    #[serde(deserialize_with = "number::whole")]
    pub price: Option<u32>,
    /// Original pre-discount price in VP for Night Market offers.
    #[serde(deserialize_with = "number::whole")]
    pub base_price: Option<u32>,
    /// Discount percentage for Night Market offers.
    #[serde(deserialize_with = "number::whole")]
    pub discount_pct: Option<u32>,
    /// Whether this offer has been revealed in-game or flipped locally.
    pub seen: bool,
    /// Path to the cached PNG on disk, when downloaded.
    pub art: Option<String>,
}

/// A cosmetic offer in the weekly Accessory Shop.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccessoryOffer {
    /// Riot's offer id.
    pub offer_id: Option<String>,
    /// Cosmetic UUID from Riot.
    pub item_id: Option<String>,
    /// Cosmetic category: `"Title"`, `"Player Card"`, `"Gun Buddy"`, or `"Spray"`.
    pub kind: Option<String>,
    /// Cosmetic display name.
    pub name: Option<String>,
    /// Exact title string for player titles, which have no PNG art.
    pub title_text: Option<String>,
    /// Price in Kingdom Credits.
    #[serde(deserialize_with = "number::whole")]
    pub price: Option<u32>,
    /// Path to the cached PNG on disk, when downloaded.
    pub art: Option<String>,
}

/// The seasonal Night Market section.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NightMarket {
    /// Whether Night Market is currently open for this account.
    pub active: bool,
    /// Whether Night Market state has been checked at least once.
    pub known: bool,
    /// Up to six discounted weapon skins when active.
    pub items: Vec<WeaponOffer>,
    /// When the current Night Market ends, or when to re-check if closed.
    pub expires_at: Option<f64>,
    /// Compact local time for the header.
    pub expires_short: Option<String>,
    /// Full local time for notices.
    pub expires_long: Option<String>,
    /// Compact local time of the most recent reset.
    pub refreshed_short: Option<String>,
    /// Full local time of the most recent reset.
    pub refreshed_long: Option<String>,
}
