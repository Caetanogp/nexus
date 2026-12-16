//! Codex on a cloud machine: on Team API it runs through Nexus; on the person's ChatGPT plan it signs in on each new
//! machine with Codex's own device code (`codex login --device-auth`). It needs GitHub to clone and push.

use nexus_agents::{Agent, Codex};

use nexus_credentials::Kind;

use super::{Check, CloudAgent, FirstRun, InstructionsFile};
use crate::event::Via;

impl CloudAgent for Codex {
    fn checks(&self) -> &'static [Check] {
        &[Check::Github]
    }

    /// Both routes run: the plan signs in on the machine itself ([`CloudAgent::device_sign_in`]).
    fn refused(&self, _via: Via) -> Option<&'static str> {
        None
    }

    /// `$CODEX_HOME/AGENTS.md`, else `~/.codex/AGENTS.md`.
    fn instructions(&self) -> Option<InstructionsFile> {
        let profile = &Agent::Codex.entry().profile;
        Some(InstructionsFile {
            var: profile.var,
            dir: profile.dir,
            name: profile.instructions?,
            report: "codexMd",
        })
    }

    /// None: this computer's ChatGPT sign-in never goes to a machine. Its refresh token rotates, so a copy would sign
    /// this computer out. The machine signs in on its own ([`CloudAgent::device_sign_in`]).
    fn plan_sign_in(&self) -> Option<Kind> {
        None
    }

    fn device_sign_in(&self) -> bool {
        true
    }

    fn first_run(&self) -> Option<FirstRun> {
        None
    }
}
