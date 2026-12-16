//! OpenCode on a cloud machine: it runs there on Team API, so it needs GitHub to clone and push. Gateway's chat
//! completions pay its calls with the organization's own provider key.

use nexus_agents::Opencode;

use nexus_credentials::Kind;

use super::{Check, CloudAgent, FirstRun, InstructionsFile};
use crate::event::Via;

impl CloudAgent for Opencode {
    fn checks(&self) -> &'static [Check] {
        &[Check::Github]
    }

    /// OpenCode on Cloud runs on Team API (the organization's own provider key), not a local configured provider.
    fn refused(&self, via: Via) -> Option<&'static str> {
        match via {
            Via::Subscription => {
                Some("OpenCode on Cloud runs on Team API. Switch to Team API or run OpenCode on this computer.")
            }
            Via::Nexus => None,
        }
    }

    fn instructions(&self) -> Option<InstructionsFile> {
        None
    }

    fn plan_sign_in(&self) -> Option<Kind> {
        None
    }

    fn device_sign_in(&self) -> bool {
        false
    }

    fn first_run(&self) -> Option<FirstRun> {
        None
    }
}
