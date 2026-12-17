//! Settings' subsession settings as the app hands them to a server or a cloud machine ([`SUBSESSIONS_CALL`]): the
//! limits, the watch-notice cap and the switches. The app sends them when the machine connects and after each save.
//! The host takes the switches and the watch-notice cap, and keeps its own limits (the loop guard only).

use serde::{Deserialize, Serialize};

use crate::event::SessionAgent;
use crate::session_choice::{Preference, StartPlace};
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
    #[serde(default)]
    pub runs_on: StartPlace,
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

/// [`Limits`] on the wire: each `None` is no limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandedLimits {
    pub max_depth: Option<u32>,
    pub max_live_children: Option<u32>,
    pub max_live_linked: Option<u32>,
    pub max_child_worktrees: Option<u32>,
    pub max_starts: Option<u32>,
    pub max_auto_turns: Option<u32>,
    pub max_idle_waits: Option<u32>,
    pub crew_spend_usd: Option<f64>,
}

impl From<Limits> for HandedLimits {
    fn from(limits: Limits) -> HandedLimits {
        HandedLimits {
            max_depth: limits.max_depth,
            max_live_children: limits.max_live_children,
            max_live_linked: limits.max_live_linked,
            max_child_worktrees: limits.max_child_worktrees,
            max_starts: limits.max_starts,
            max_auto_turns: limits.max_auto_turns,
            max_idle_waits: limits.max_idle_waits,
            crew_spend_usd: limits.crew_spend_usd,
        }
    }
}

impl From<HandedLimits> for Limits {
    fn from(limits: HandedLimits) -> Limits {
        Limits {
            max_depth: limits.max_depth,
            max_live_children: limits.max_live_children,
            max_live_linked: limits.max_live_linked,
            max_child_worktrees: limits.max_child_worktrees,
            max_starts: limits.max_starts,
            max_auto_turns: limits.max_auto_turns,
            max_idle_waits: limits.max_idle_waits,
            crew_spend_usd: limits.crew_spend_usd,
        }
        .sanitized()
    }
}

impl From<Subsessions> for HandedSubsessions {
    fn from(settings: Subsessions) -> HandedSubsessions {
        HandedSubsessions {
            on: settings.on,
            first_start: settings.first_start,
            runs_on: settings.runs_on,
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
            runs_on: self.runs_on,
            limits: self.limits.into(),
            watch_notice_limit: self.watch_notice_limit,
            cross_agent_off: self.cross_agent_off,
            cross_project_on: self.cross_project_on,
            agents,
        })
    }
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
            runs_on: StartPlace::Cloud,
            limits: Limits {
                max_starts: Some(3),
                crew_spend_usd: Some(5.0),
                ..Limits::default()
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

    #[test]
    fn an_unknown_agent_refuses_the_hand_over() {
        let read: HandedSubsessions =
            serde_json::from_value(json!({"on": true, "agentsOff": ["no-such-agent"]})).expect("decodes");
        assert!(read.settings().is_err());
        // Left out, each field reads as the app's default.
        let bare: HandedSubsessions = serde_json::from_value(json!({"on": true})).expect("decodes");
        assert_eq!(bare.settings(), Ok(Subsessions::default()));
    }
}
