//! Where a subsession runs, as the person saved it: on this computer, in the cloud, or where the agent asks
//! (`start_session`'s `location`, with the project's Runs on default for `auto`). It sits beside the saved
//! [`Preference`](super::Preference), which says whether a subsession starts at all. Saved per sign-in,
//! organization and project, like the preference, with Settings' choice for projects that saved none.

use serde::{Deserialize, Serialize};

use crate::linked::cloud::{ChildTransport, Location};
use crate::{Result, Workbench};

/// The person's saved "where".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StartPlace {
    /// This computer, even when the agent asks for the cloud.
    Local,
    /// The cloud, even when the agent asks for this computer.
    Cloud,
    /// Where the agent asks: `start_session`'s `location`, else the project's Runs on default, else this computer.
    #[default]
    Agent,
}

impl StartPlace {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "local" => Some(Self::Local),
            "cloud" => Some(Self::Cloud),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Cloud => "cloud",
            Self::Agent => "agent",
        }
    }
}

/// Where a start runs: the saved place wins over `requested`, the place the agent's start asked for.
pub fn resolve(saved: StartPlace, requested: ChildTransport) -> ChildTransport {
    match saved {
        StartPlace::Local => ChildTransport::Local,
        StartPlace::Cloud => ChildTransport::Gateway,
        StartPlace::Agent => requested,
    }
}

/// The card's place for a transport: `local` or `cloud`.
pub(crate) fn location_of(transport: ChildTransport) -> Location {
    match transport {
        ChildTransport::Local => Location::Local,
        ChildTransport::Gateway => Location::Cloud,
    }
}

/// The transport for the place the person picked on the card. `auto` keeps `preselected`.
pub(crate) fn transport_of(location: Location, preselected: ChildTransport) -> ChildTransport {
    match location {
        Location::Local => ChildTransport::Local,
        Location::Cloud => ChildTransport::Gateway,
        Location::Auto => preselected,
    }
}

impl Workbench {
    /// Where `project`'s subsessions run: the place this sign-in saved for it, else Settings' choice.
    pub fn session_start_place(&self, project: &str) -> Result<StartPlace> {
        self.project(project)?;
        let config = self.config();
        Ok(self
            .saved_session_start_place(
                &config.scope,
                self.inner.host.session_choice_identity().as_deref(),
                project,
            )?
            .unwrap_or(config.subsessions_runs_on))
    }

    pub fn set_session_start_place(&self, project: &str, place: StartPlace) -> Result<StartPlace> {
        self.project(project)?;
        let identity = self
            .inner
            .host
            .session_choice_identity()
            .ok_or("Sign in before saving where sessions run.")?;
        self.store()
            .set_start_place(&self.config().scope, &identity, project, place.name())?;
        Ok(place)
    }

    pub(crate) fn saved_session_start_place(
        &self,
        scope: &str,
        identity: Option<&str>,
        project: &str,
    ) -> Result<Option<StartPlace>> {
        let Some(identity) = identity else {
            return Ok(None);
        };
        let saved = self.store().start_place(scope, identity, project)?;
        Ok(saved.as_deref().and_then(StartPlace::parse))
    }

    /// The place a start runs at, once whether it starts is settled: the saved place for the parent's project, over
    /// the agent's `requested` place. With no cloud host here, this computer.
    pub(crate) fn placed(
        &self,
        scope: &str,
        identity: Option<&str>,
        project: &str,
        requested: ChildTransport,
        allow_local_fallback: bool,
    ) -> Result<ChildTransport> {
        let place = self
            .saved_session_start_place(scope, identity, project)?
            .unwrap_or(self.config().subsessions_runs_on);
        Ok(match resolve(place, requested) {
            ChildTransport::Gateway if allow_local_fallback && !self.offers_cloud() => ChildTransport::Local,
            transport => transport,
        })
    }

    /// Whether this host can start a cloud subsession at all: it has Gateway's session routes.
    pub(crate) fn offers_cloud(&self) -> bool {
        self.inner.host.cloud_sessions().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_place_wins_over_the_agents_request() {
        use ChildTransport::{Gateway, Local};
        assert_eq!(resolve(StartPlace::Agent, Gateway), Gateway);
        assert_eq!(resolve(StartPlace::Agent, Local), Local);
        assert_eq!(resolve(StartPlace::Local, Gateway), Local);
        assert_eq!(resolve(StartPlace::Cloud, Local), Gateway);
    }

    #[test]
    fn places_read_back_and_unknown_ones_are_none() {
        for place in [StartPlace::Local, StartPlace::Cloud, StartPlace::Agent] {
            assert_eq!(StartPlace::parse(place.name()), Some(place));
            assert_eq!(
                serde_json::to_value(place).expect("encodes"),
                serde_json::json!(place.name())
            );
        }
        assert_eq!(StartPlace::parse("moon"), None);
        assert_eq!(StartPlace::default(), StartPlace::Agent);
    }

    #[test]
    fn the_card_names_a_transport_and_auto_keeps_the_preselected_one() {
        use ChildTransport::{Gateway, Local};
        assert_eq!(location_of(Gateway), Location::Cloud);
        assert_eq!(location_of(Local), Location::Local);
        assert_eq!(transport_of(Location::Cloud, Local), Gateway);
        assert_eq!(transport_of(Location::Local, Gateway), Local);
        assert_eq!(transport_of(Location::Auto, Gateway), Gateway);
    }
}
