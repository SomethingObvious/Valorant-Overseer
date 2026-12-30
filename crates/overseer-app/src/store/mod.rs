//! Store state, bridge requests, and caching discipline for the waiting screen.

mod draw;

use std::time::{Duration, Instant};

use overseer_core::{Bridge, Player, Storefront};

pub(crate) use draw::{APART, StoreView, draw, tall};

/// How long to wait before retrying after a bridge/storefront error or
/// unresolved stale check while signed in.
const RETRY: Duration = Duration::from_secs(300);

/// Margin past `expires_at` before requesting a fresh rotation from Riot.
pub(crate) const CLOCK_SLACK: f64 = 2.0;

#[derive(Debug, Default)]
enum State {
    #[default]
    Idle,
    Asking {
        id: u64,
        kept: Option<Box<Storefront>>,
        saved_only: bool,
    },
    Have(Box<Storefront>),
    Failed {
        why: String,
        kept: Option<Box<Storefront>>,
        at: Instant,
    },
}

impl State {
    fn shown(&self) -> Option<&Storefront> {
        match self {
            Self::Have(front) => Some(front),
            Self::Asking { kept, .. } | Self::Failed { kept, .. } => kept.as_deref(),
            Self::Idle => None,
        }
    }

    fn shown_mut(&mut self) -> Option<&mut Storefront> {
        match self {
            Self::Have(front) => Some(front),
            Self::Asking { kept, .. } | Self::Failed { kept, .. } => kept.as_deref_mut(),
            Self::Idle => None,
        }
    }

    fn take_kept(self) -> Option<Box<Storefront>> {
        match self {
            Self::Have(front) => Some(front),
            Self::Asking { kept, .. } | Self::Failed { kept, .. } => kept,
            Self::Idle => None,
        }
    }
}

/// Manages cached and live storefront data for the waiting screen.
#[derive(Debug, Default)]
pub(crate) struct Store {
    state: State,
    /// Pending local Night Market flip acknowledgements.
    flip_asks: Vec<u64>,
    /// Last board account observed, so switching accounts reloads the cache.
    last_account: Option<String>,
    /// Last `board.waiting` state observed, so signing in triggers one pull.
    last_waiting: Option<String>,
    /// Whether a fast disk-only read showed a section needs a live check.
    want_live: bool,
    /// Earliest instant the next live refresh may fire after an unresolved check.
    cool_until: Option<Instant>,
}

impl Store {
    pub(crate) fn view<'a>(&'a self, now_secs: f64, you: Option<&'a Player>) -> StoreView<'a> {
        let retry_after = match &self.state {
            State::Failed { at, .. } => Some(
                RETRY
                    .saturating_sub(at.elapsed())
                    .max(Duration::from_secs(1)),
            ),
            State::Have(_) => self.cool_until.and_then(|until| {
                let now = Instant::now();
                (until > now).then(|| (until - now).max(Duration::from_secs(1)))
            }),
            State::Idle | State::Asking { .. } => None,
        };
        StoreView {
            front: self.state.shown(),
            loading: matches!(self.state, State::Asking { kept: None, .. }),
            error: match &self.state {
                State::Failed { why, .. } => Some(why.as_str()),
                _ => None,
            },
            now_secs,
            retry_after,
            you,
        }
    }

    pub(crate) fn reconnected(&mut self) {
        self.flip_asks.clear();
        self.cool_until = None;
        if let State::Asking { kept, .. } = std::mem::take(&mut self.state) {
            self.state = kept.map_or(State::Idle, State::Have);
        }
        self.want_live = true;
    }

    pub(crate) fn waiting_on(&self, id: u64) -> bool {
        self.flip_asks.contains(&id)
            || matches!(self.state, State::Asking { id: ask, .. } if ask == id)
    }

    /// Whether the first cached disk read of the storefront has not landed yet.
    pub(crate) const fn initial_loading(&self) -> bool {
        matches!(
            self.state,
            State::Idle
                | State::Asking {
                    kept: None,
                    saved_only: true,
                    ..
                }
        )
    }

    pub(crate) fn answered(
        &mut self,
        id: u64,
        result: Result<serde_json::Value, String>,
        now_secs: f64,
    ) {
        if let Some(pos) = self.flip_asks.iter().position(|&ask| ask == id) {
            self.flip_asks.swap_remove(pos);
            return;
        }
        let State::Asking {
            id: ask,
            kept,
            saved_only,
        } = std::mem::take(&mut self.state)
        else {
            return;
        };
        if ask != id {
            self.state = State::Asking {
                id: ask,
                kept,
                saved_only,
            };
            return;
        }
        match result
            .and_then(|v| serde_json::from_value::<Storefront>(v).map_err(|e| e.to_string()))
        {
            Ok(mut front) => {
                // Keep any Night Market card flipped locally while this
                // storefront request was in flight.
                if let Some(prev) = kept.as_deref()
                    && (prev.puuid.is_none() || prev.puuid == front.puuid)
                {
                    for offer in &mut front.night_market.items {
                        if !offer.seen
                            && let Some(oid) = offer.offer_id.as_deref()
                            && prev
                                .night_market
                                .items
                                .iter()
                                .any(|old| old.seen && old.offer_id.as_deref() == Some(oid))
                        {
                            offer.seen = true;
                        }
                    }
                }
                let stale = needs_refresh(&front, now_secs);
                if saved_only {
                    self.want_live = stale;
                } else {
                    self.want_live = false;
                    if stale {
                        self.cool_until = Some(Instant::now() + RETRY);
                    } else {
                        self.cool_until = None;
                    }
                }
                self.state = State::Have(Box::new(front));
            }
            Err(why) => {
                self.want_live = false;
                self.state = State::Failed {
                    why,
                    kept,
                    at: Instant::now(),
                };
            }
        }
    }

    /// Drives store requests without polling: reads disk cache once, then only
    /// asks Riot when a rotation expires, the account changes, or Riot Client
    /// transitions from signed out to signed in.
    pub(crate) fn tick(
        &mut self,
        bridge: &Bridge,
        live: bool,
        (account, waiting): (Option<&str>, Option<&str>),
        now_secs: f64,
    ) {
        let acct_changed = account.is_some() && account != self.last_account.as_deref();
        let signed_in_now = self.last_waiting.as_deref() == Some("riot") && waiting != Some("riot");
        if account.is_some() {
            self.last_account = account.map(ToOwned::to_owned);
        }
        self.last_waiting = waiting.map(ToOwned::to_owned);
        if acct_changed || signed_in_now {
            self.cool_until = None;
            self.want_live = true;
        }
        if !live || matches!(self.state, State::Asking { .. }) {
            return;
        }
        if matches!(self.state, State::Idle) {
            self.ask(bridge, account, true);
            return;
        }
        if let State::Failed { at, .. } = &self.state {
            if at.elapsed() >= RETRY {
                self.ask(bridge, account, false);
            }
            return;
        }
        let riot_open = waiting != Some("riot");
        let stale = self
            .state
            .shown()
            .is_some_and(|front| needs_refresh(front, now_secs));
        let due_live = self.want_live || (stale && riot_open);
        let cooled = self.cool_until.is_none_or(|until| Instant::now() >= until);
        if due_live && cooled {
            self.ask(bridge, account, false);
        }
    }

    fn ask(&mut self, bridge: &Bridge, account: Option<&str>, saved_only: bool) {
        let kept = std::mem::take(&mut self.state).take_kept();
        let params = serde_json::json!({
            "puuid": account,
            "saved": saved_only,
        });
        let id = bridge.ask("storefront", params);
        self.state = State::Asking {
            id,
            kept,
            saved_only,
        };
    }

    /// Flips an unopened Night Market card locally immediately and persists it
    /// to the backend cache.
    pub(crate) fn flip(&mut self, bridge: &Bridge, live: bool, offer_id: &str) {
        let mut puuid = None;
        if let Some(front) = self.state.shown_mut() {
            puuid.clone_from(&front.puuid);
            for offer in &mut front.night_market.items {
                if offer.offer_id.as_deref() == Some(offer_id) {
                    offer.seen = true;
                }
            }
        }
        if live {
            self.flip_asks.push(bridge.ask(
                "store_flip",
                serde_json::json!({
                    "puuid": puuid,
                    "offerId": offer_id,
                }),
            ));
        }
    }

    /// Local art paths currently displayed by the store, so `drop_pictures`
    /// keeps their textures loaded.
    pub(crate) fn art_paths(&self) -> Vec<&str> {
        let Some(front) = self.state.shown() else {
            return Vec::new();
        };
        front
            .daily
            .items
            .iter()
            .filter_map(|i| i.art.as_deref())
            .chain(
                front
                    .accessory
                    .items
                    .iter()
                    .filter_map(|i| i.art.as_deref()),
            )
            .chain(
                front
                    .night_market
                    .items
                    .iter()
                    .filter_map(|i| i.art.as_deref()),
            )
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn showing(raw: serde_json::Value) -> Self {
        let front: Storefront = serde_json::from_value(raw).expect("valid storefront fixture");
        Self {
            state: State::Have(Box::new(front)),
            ..Self::default()
        }
    }
}

pub(crate) fn expired(expires_at: Option<f64>, now_secs: f64) -> bool {
    expires_at.is_none_or(|exp| !exp.is_finite() || now_secs - CLOCK_SLACK >= exp)
}

fn needs_refresh(front: &Storefront, now_secs: f64) -> bool {
    front.fetched_at.is_none()
        || expired(front.daily.expires_at, now_secs)
        || expired(front.accessory.expires_at, now_secs)
        || expired(front.night_market.expires_at, now_secs)
}

#[cfg(test)]
mod tests {
    use super::{Store, expired, needs_refresh};
    use overseer_core::Storefront;

    #[test]
    fn rotation_expiry_gates_refresh() {
        let raw = serde_json::json!({
            "fetchedAt": 1000.0,
            "daily": { "expiresAt": 2000.0 },
            "accessory": { "expiresAt": 5000.0 },
            "nightMarket": { "active": false, "known": true, "expiresAt": 2000.0 }
        });
        let front: Storefront = serde_json::from_value(raw).expect("fixture");
        assert!(!needs_refresh(&front, 1500.0));
        assert!(!needs_refresh(&front, 1999.0));
        assert!(!needs_refresh(&front, 2001.0));
        assert!(needs_refresh(&front, 2002.5));
        assert!(expired(front.daily.expires_at, 2002.5));
        assert!(!expired(front.accessory.expires_at, 2002.5));
        assert!(expired(Some(f64::NAN), 1500.0));
    }

    #[test]
    fn concurrent_refresh_preserves_local_night_market_flip() {
        let mut store = Store::showing(serde_json::json!({
            "puuid": "me",
            "fetchedAt": 1000.0,
            "daily": { "expiresAt": 5000.0 },
            "accessory": { "expiresAt": 5000.0 },
            "nightMarket": {
                "active": true,
                "known": true,
                "expiresAt": 5000.0,
                "items": [{ "offerId": "nm-1", "name": "Reaver Vandal", "seen": false }]
            }
        }));
        let bridge = overseer_core::Bridge::start(std::path::Path::new("."), || {});
        store.ask(&bridge, Some("me"), false);
        let super::State::Asking { id, .. } = store.state else {
            panic!("expected Asking state");
        };
        store.flip(&bridge, false, "nm-1");
        store.answered(
            id,
            Ok(serde_json::json!({
                "puuid": "me",
                "fetchedAt": 1100.0,
                "daily": { "expiresAt": 5000.0 },
                "accessory": { "expiresAt": 5000.0 },
                "nightMarket": {
                    "active": true,
                    "known": true,
                    "expiresAt": 5000.0,
                    "items": [{ "offerId": "nm-1", "name": "Reaver Vandal", "seen": false }]
                }
            })),
            1100.0,
        );
        assert!(
            store
                .view(1100.0, None)
                .front
                .and_then(|f| f.night_market.items.first())
                .is_some_and(|i| i.seen),
            "in-flight refresh must not un-flip a locally revealed card"
        );
    }

    #[test]
    fn local_flip_reveals_night_market_offer() {
        let mut store = Store::showing(serde_json::json!({
            "puuid": "me",
            "fetchedAt": 1000.0,
            "nightMarket": {
                "active": true,
                "known": true,
                "expiresAt": 5000.0,
                "items": [
                    { "offerId": "nm-1", "name": "Reaver Vandal", "seen": false }
                ]
            }
        }));
        let bridge = overseer_core::Bridge::start(std::path::Path::new("."), || {});
        assert!(
            !store
                .view(1100.0, None)
                .front
                .and_then(|f| f.night_market.items.first())
                .is_some_and(|i| i.seen)
        );
        store.flip(&bridge, false, "nm-1");
        assert!(
            store
                .view(1100.0, None)
                .front
                .and_then(|f| f.night_market.items.first())
                .is_some_and(|i| i.seen)
        );
    }
}
