//! Antigravity never runs on a cloud machine: it runs on the Google AI plan only, whose sign-in stays on this computer.

use nexus_agents::Antigravity;

use nexus_credentials::Kind;

use super::{Check, CloudAgent, FirstRun, InstructionsFile};
use crate::event::Via;

impl CloudAgent for Antigravity {
    fn checks(&self) -> &'static [Check] {
        &[]
    }

    fn refused(&self, _via: Via) -> Option<&'static str> {
        Some(
            "Antigravity doesn't run on Cloud. It runs on your Google AI plan only, and that plan's sign-in stays on \
             this computer.",
        )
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
