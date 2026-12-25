//! Offline chat: whether your friends see you, from the chat proxy the
//! backend runs. Settings asks how it is every few seconds while it shows.

use overseer_core::Bridge;
use serde::Deserialize;

use crate::controls;

pub(crate) const POLL: f64 = 3.0;

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct State {
    pub(crate) running: bool,
    pub(crate) enabled: bool,
    pub(crate) connected: bool,
    pub(crate) status: Look,
}

/// How your friends see you while it's on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Look {
    Away,
    Mobile,
    /// Online is one of these too, and then the switch is off.
    #[default]
    #[serde(other)]
    Offline,
}

/// The press `said` answers, and how your friends saw you once it had taken.
#[derive(Debug, Clone, Copy)]
struct About {
    on: bool,
    took: Option<Look>,
}

#[derive(Debug, Default)]
pub(crate) struct Offline {
    pub(crate) state: Option<State>,
    pub(crate) said: Option<String>,
    about: Option<About>,
    /// Why chat can't connect through the proxy, for as long as it can't.
    pub(crate) fault: Option<String>,
    pub(crate) wanted: Option<bool>,
    /// Whether the press that's on its way was told it restarts the game.
    pub(crate) restart: bool,
    sent: Option<bool>,
    pub(crate) playing: bool,
    pub(crate) armed: Option<controls::Armed>,
    waiting: Option<u64>,
    asked_at: Option<f64>,
}

impl Offline {
    pub(crate) fn waiting_on(&self, id: u64) -> bool {
        self.waiting == Some(id)
    }

    pub(crate) fn answered(&mut self, result: Result<serde_json::Value, String>) {
        self.waiting = None;
        let sent = self.sent.take();
        match result {
            Ok(value) => {
                let words = |key| value.get(key).and_then(|v| v.as_str()).map(str::to_owned);
                let ok = value.get("ok").and_then(serde_json::Value::as_bool);
                self.fault = words("fault");
                match (words("message"), sent) {
                    (Some(message), Some(on)) => {
                        self.said = Some(message);
                        self.about = (ok != Some(false)).then_some(About { on, took: None });
                    }
                    (message, _) => self.fault = self.fault.take().or(message),
                }
                if self.said == self.fault {
                    (self.said, self.about) = (None, None);
                }
                if let Ok(state) = serde_json::from_value(value) {
                    self.state = Some(state);
                    self.outdated(state);
                }
            }
            // The next question, seconds later, clears its own.
            Err(why) if sent.is_none() => self.fault = Some(why),
            Err(why) => self.said = Some(why),
        }
    }

    /// Takes the words about a press down once it had taken and that is over.
    fn outdated(&mut self, state: State) {
        let Some(about) = &mut self.about else {
            return;
        };
        if (state.running && state.enabled) == about.on
            && about.took.is_none_or(|look| look == state.status)
        {
            about.took = Some(state.status);
        } else if about.took.is_some() {
            (self.said, self.about) = (None, None);
        }
    }

    /// Whether a press of the switch has yet to be sent.
    pub(crate) const fn pressed(&self) -> bool {
        self.wanted.is_some()
    }

    /// Takes the words about a press down once Settings is left.
    pub(crate) fn leave(&mut self) {
        (self.said, self.about) = (None, None);
    }

    /// Takes down what a press that went through said after Settings was
    /// left. A refusal stays, as nobody has seen it yet.
    pub(crate) fn opened(&mut self) {
        if self.about.take().is_some() {
            self.said = None;
        }
    }

    /// Lets go of a press whose connection is gone.
    pub(crate) fn lost(&mut self) {
        self.waiting = None;
        // Both are taken: a press kept for later would restart the game then.
        let words = match (self.sent.take(), self.wanted.take()) {
            (Some(_), _) => {
                "Overseer lost its connection before it heard back, so it isn't known whether that went through. The switch shows how it is now."
            }
            (None, Some(_)) => {
                "Overseer lost its connection before that went through, so nothing changed."
            }
            (None, None) => return,
        };
        (self.said, self.about) = (Some(words.to_owned()), None);
    }

    /// Whether the switch shows on: the newest press, or else what the
    /// proxy said.
    pub(crate) fn on(&self) -> bool {
        self.wanted
            .or(self.sent)
            .unwrap_or_else(|| self.state.is_some_and(|s| s.running && s.enabled))
    }

    /// Whether turning it on takes a restart of the Riot Client.
    pub(crate) fn restarts(&self) -> bool {
        self.state.is_some_and(|s| !s.running) && !self.on()
    }

    /// A press of the switch. One that restarts VALORANT is asked twice.
    // The second always means on, since the proxy may have come up between them.
    pub(crate) fn press(&mut self, ctx: &egui::Context) {
        if self.state.is_none() || controls::held(ctx) {
            return;
        }
        let second = self.armed.is_some();
        let restart = second || self.restarts();
        if !restart || controls::pressed_twice(ctx, &mut self.armed) {
            self.wanted = Some(second || !self.on());
            self.restart = restart;
        }
    }

    /// Sends a press of the switch, or else asks how the proxy is when the
    /// last answer is old.
    pub(crate) fn ask(&mut self, bridge: &Bridge, now: f64) {
        if self.waiting.is_some() {
            return;
        }
        if let Some(on) = self.wanted.take() {
            (self.said, self.about) = (None, None);
            self.sent = Some(on);
            let press = serde_json::json!({ "on": on, "restart": self.restart });
            self.waiting = Some(bridge.ask("offline_set", press));
        } else if self.asked_at.is_none_or(|at| now - at >= POLL) {
            self.waiting = Some(bridge.ask("offline", serde_json::Value::Null));
        } else {
            return;
        }
        self.asked_at = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::{Look, Offline};

    #[test]
    fn the_look_is_the_one_the_helper_sends() {
        let look = |status: &str| {
            let mut offline = Offline::default();
            offline.answered(Ok(
                serde_json::json!({"running": true, "enabled": true, "status": status}),
            ));
            offline.state.map(|s| (s.running, s.status))
        };
        assert_eq!(look("away"), Some((true, Look::Away)));
        assert_eq!(look("mobile"), Some((true, Look::Mobile)));
        assert_eq!(look("offline"), Some((true, Look::Offline)));
        assert_eq!(look("online"), Some((true, Look::Offline)));
    }

    #[test]
    fn the_second_press_means_on_when_the_proxy_came_up_in_between() {
        let ctx = egui::Context::default();
        let mut offline = Offline::default();
        let at = |time: f64, offline: &mut Offline, press: bool| {
            let input = egui::RawInput {
                time: Some(time),
                ..egui::RawInput::default()
            };
            let mut drawn = ctx.run_ui(input, |ui| {
                let _asking = crate::controls::is_armed(ui.ctx(), &mut offline.armed);
                if press {
                    offline.press(ui.ctx());
                }
            });
            drawn.textures_delta.clear();
        };
        offline.answered(Ok(serde_json::json!({"running": false})));
        at(10.0, &mut offline, true);
        assert_eq!(offline.wanted, None, "it asks first");
        offline.answered(Ok(serde_json::json!({"running": true, "enabled": true})));
        at(10.1, &mut offline, false);
        at(10.2, &mut offline, false);
        at(11.0, &mut offline, true);
        assert_eq!((offline.wanted, offline.restart), (Some(true), true));
        offline.wanted = None;
        at(12.0, &mut offline, true);
        assert_eq!(
            offline.wanted,
            Some(false),
            "a press by itself turns it off"
        );
    }

    #[test]
    fn a_fault_shows_only_while_there_is_one() {
        let mut offline = Offline::default();
        offline.answered(Ok(serde_json::json!({"running": true, "fault": "no way"})));
        assert_eq!(offline.fault.as_deref(), Some("no way"));
        assert_eq!(offline.said, None);
        offline.answered(Ok(serde_json::json!({"running": true, "fault": null})));
        assert_eq!(offline.fault, None);
    }

    #[test]
    fn a_failed_question_is_forgotten_by_the_next_answer() {
        let mut offline = Offline::default();
        offline.answered(Err("it broke".to_owned()));
        assert_eq!(offline.fault.as_deref(), Some("it broke"));
        offline.answered(Ok(serde_json::json!({"running": true})));
        assert_eq!((offline.said, offline.fault), (None, None));
    }

    #[test]
    fn only_a_refusal_waits_for_settings_to_open() {
        let kept = |ok: bool| {
            let mut offline = Offline {
                sent: Some(true),
                ..Offline::default()
            };
            offline.answered(Ok(serde_json::json!({"ok": ok, "message": "words"})));
            offline.opened();
            offline.said.is_some()
        };
        assert!(kept(false));
        assert!(!kept(true));
    }

    #[test]
    fn a_press_does_not_outlive_the_connection() {
        let lost = |sent, wanted| {
            let mut offline = Offline {
                sent,
                wanted,
                waiting: Some(1),
                ..Offline::default()
            };
            offline.lost();
            assert_eq!((offline.sent, offline.wanted), (None, None));
            offline.said
        };
        assert!(lost(None, Some(false)).is_some_and(|s| s.contains("nothing changed")));
        assert!(
            lost(Some(true), Some(false)).is_some_and(|s| s.contains("isn't known")),
            "the helper may have it already"
        );
        assert_eq!(lost(None, None), None);
    }

    #[test]
    fn the_words_go_once_they_stop_being_true() {
        let mut offline = Offline {
            sent: Some(true),
            ..Offline::default()
        };
        let mut hear = |running: bool, message: Option<&str>| {
            offline.answered(Ok(serde_json::json!({
                "running": running, "enabled": true, "status": "offline", "message": message,
            })));
            offline.said.is_some()
        };
        assert!(hear(false, Some("Starting VALORANT.")));
        assert!(hear(false, None), "still starting");
        assert!(hear(true, None));
        assert!(!hear(false, None), "the Riot Client closed");
    }
}
