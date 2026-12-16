//! Settings' subsession settings as the app hands them to a server or a cloud machine ([`SUBSESSIONS_CALL`]): the loop
//! guard, the watch-notice cap and the switches. The app sends them when the machine connects and after each save.
//! The host applies them under its own ceiling ([`capped`]): a loop guard the app leaves off, or sets higher, stays at
//! the host's.

use serde::{Deserialize, Serialize};

use crate::event::SessionAgent;
use crate::session_choice::Preference;
use crate::{Limits, SubsessionAgents, Subsessions, WatchNoticeLimit};

/// The host's call that takes [`HandedSubsessions`].
pub const SUBSESSIONS_CALL: &str = "host_subsessions";

/// A host that takes [`SUBSESSIONS_CALL`] says so in its features.
pub const SUBSESSIONS_FEATURE: &str = "subsession-settings";

/// [`Subsessions`] on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandedSubsessions {
    pub on: bool,
    #[serde(default)]
    pub first_start: Preference,
    #[serde(default = "loop_guard")]
    pub limits: HandedLimits,
    #[serde(default)]
    pub watch_notice_limit: WatchNoticeLimit,
    #[serde(default)]
    pub cross_agent_off: bool,
    #[serde(default = "on")]
    pub cross_project_on: bool,
    /// The agents turned off for subsessions, by id.
    #[serde(default)]
    pub agents_off: Vec<String>,
}

fn on() -> bool {
    true
}

fn loop_guard() -> HandedLimits {
    Limits::loop_guard().into()
}

/// [`Limits`] on the wire: the loop guard only. An older app also sends `maxDepth`, `maxLiveChildren`,
/// `maxLiveLinked`, `maxChildWorktrees`, `maxStarts`, `maxAutoTurns` and `crewSpendUsd`; they are ignored (#1516).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandedLimits {
    pub max_idle_waits: Option<u32>,
}

impl From<Limits> for HandedLimits {
    fn from(limits: Limits) -> HandedLimits {
        HandedLimits {
            max_idle_waits: limits.max_idle_waits,
        }
    }
}

impl From<HandedLimits> for Limits {
    fn from(limits: HandedLimits) -> Limits {
        Limits {
            max_idle_waits: limits.max_idle_waits,
        }
    }
}

impl From<Subsessions> for HandedSubsessions {
    fn from(settings: Subsessions) -> HandedSubsessions {
        HandedSubsessions {
            on: settings.on,
            first_start: settings.first_start,
            limits: settings.limits.into(),
            watch_notice_limit: settings.watch_notice_limit,
            cross_agent_off: settings.cross_agent_off,
            cross_project_on: settings.cross_project_on,
            agents_off: SessionAgent::ALL
                .into_iter()
                .filter(|agent| !settings.agents.allows(*agent))
                .map(|agent| agent.as_str().to_string())
                .collect(),
        }
    }
}

impl HandedSubsessions {
    /// The settings a host runs with. An agent id this host does not know refuses the whole hand-over, so the host
    /// keeps the settings it had.
    pub fn settings(&self) -> Result<Subsessions, String> {
        let mut agents = SubsessionAgents::all();
        for id in &self.agents_off {
            let agent = SessionAgent::parse(id).ok_or_else(|| format!("This Nexus host does not know agent {id}."))?;
            agents = agents.with(agent, false);
        }
        Ok(Subsessions {
            on: self.on,
            first_start: self.first_start,
            limits: self.limits.into(),
            watch_notice_limit: self.watch_notice_limit,
            cross_agent_off: self.cross_agent_off,
            cross_project_on: self.cross_project_on,
            agents,
        })
    }
}

/// `settings` with the loop guard at most the host's `ceiling`: an app can tighten it, and can't turn it off.
pub fn capped(mut settings: Subsessions, ceiling: &Limits) -> Subsessions {
    settings.limits.max_idle_waits = match (settings.limits.max_idle_waits, ceiling.max_idle_waits) {
        (Some(app), Some(ceiling)) => Some(app.min(ceiling)),
        (app, ceiling) => app.or(ceiling),
    };
    settings
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn settings_cross_the_wire_unchanged() {
        let settings = Subsessions {
            on: false,
            first_start: Preference::New,
            limits: Limits {
                max_idle_waits: Some(3),
            },
            watch_notice_limit: WatchNoticeLimit::UNLIMITED,
            cross_agent_off: true,
            cross_project_on: false,
            agents: SubsessionAgents::all().with(SessionAgent::Codex, false),
        };
        let sent = serde_json::to_value(HandedSubsessions::from(settings)).expect("encodes");
        assert_eq!(sent["agentsOff"], json!(["codex"]));
        let read: HandedSubsessions = serde_json::from_value(sent).expect("decodes");
        assert_eq!(read.settings(), Ok(settings));
    }

    /// An older app still sends the limits #1516 removed: the hand-over reads, and only the loop guard applies.
    #[test]
    fn an_older_apps_removed_limits_are_ignored() {
        let old = json!({"on": true, "limits": {"maxDepth": 1, "maxLiveChildren": 4, "maxLiveLinked": 8,
            "maxChildWorktrees": 16, "maxStarts": 8, "maxAutoTurns": 12, "maxIdleWaits": 5, "crewSpendUsd": 20.0}});
        let read: HandedSubsessions = serde_json::from_value(old).expect("decodes");
        let settings = read.settings().expect("settings");
        assert_eq!(settings.limits, Limits { max_idle_waits: Some(5) });
    }

    #[test]
    fn an_unknown_agent_refuses_the_hand_over() {
        let read: HandedSubsessions =
            serde_json::from_value(json!({"on": true, "agentsOff": ["no-such-agent"]})).expect("decodes");
        assert!(read.settings().is_err());
        // Left out, each field reads as the app's default.
        let bare: HandedSubsessions = serde_json::from_value(json!({"on": true})).expect("decodes");
        assert_eq!(bare.settings(), Ok(Subsessions::default()));
    }

    /// The app can lower the loop guard on a host, and can't turn it off.
    #[test]
    fn the_app_tightens_the_loop_guard_and_never_turns_it_off() {
        let ceiling = Limits::loop_guard();
        let with = |max_idle_waits| Subsessions {
            limits: Limits { max_idle_waits },
            ..Subsessions::default()
        };
        assert_eq!(capped(with(Some(3)), &ceiling).limits.max_idle_waits, Some(3));
        assert_eq!(capped(with(Some(500)), &ceiling).limits, ceiling);
        assert_eq!(capped(with(None), &ceiling).limits, ceiling);
    }
}
