//! Nexus's own agent on a cloud machine: it runs there on either route and needs what Claude Code needs. It reads no
//! instructions file of its own, and its sign-in is the person's Nexus one.

use nexus_credentials::Kind;

use super::{Check, CloudAgent, FirstRun, InstructionsFile};
use crate::event::Via;
use crate::harness::Nexus;

impl CloudAgent for Nexus {
    fn checks(&self) -> &'static [Check] {
        &[Check::Claude, Check::Github]
    }

    fn refused(&self, _via: Via) -> Option<&'static str> {
        None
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

    /// None: Claude Code's marks come with Claude Code's own file.
    fn first_run(&self) -> Option<FirstRun> {
        None
    }
}
