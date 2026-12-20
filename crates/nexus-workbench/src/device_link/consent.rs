//! "Enable Remote control on this computer?": asked once per account on each computer. This answer is the only gate:
//! nothing goes to Gateway's session server before a yes. The answer stays on this computer. Only the person's answer
//! here sets it: no Gateway answer reads or writes it, so Gateway can never start this computer's `serve` socket by
//! itself.
//!
//! Gateway records the answer too (`PUT` or `DELETE /v1/computers/consent`): at each answer, and again at each start
//! while it is yes. Its answer never sets or clears the one here.
//!
//! A yes needs a sign-in within the last 18 hours, so a stolen old sign-in cannot agree for the person. It turns
//! Remote control on; the Remote control switch still turns it off. The `serve` socket opens only while the answer is
//! yes and Remote control is on ([`Workbench::serves_sessions`]).

use nexus_task::SpawnBoxed;
use std::sync::Arc;

use crate::session_sync::Backend;
use crate::session_sync::control::Settings;
use crate::{Result, Workbench};

/// The question, and what a yes allows, as every place that asks it shows them.
pub const TITLE: &str = "Enable Remote control on this computer?";
pub const ASK: &str = "Nexus servers store your sessions, encrypted at rest and in transit, so any device you sign in \
                       on can show and control them. Nexus staff can't read them except to keep the service running \
                       or when the law requires it.";

/// How recent a sign-in must be for a yes.
pub const FRESH_SIGN_IN_MS: i64 = 18 * 60 * 60 * 1000;
/// How far ahead of this computer's clock a sign-in time may be and still count.
const CLOCK_SLACK_MS: i64 = 60_000;

/// Why a yes was refused: the last sign-in is older than 18 hours, or unknown.
pub const SIGN_IN_AGAIN: &str = "Sign in again first: Remote control asks for a sign-in within the last 18 hours.";
const UNAVAILABLE: &str = "Remote control needs encrypted session sync and a paired, trusted computer.";

/// Whether a sign-in at `signed_in_at` (Unix ms, this computer's clock) is recent enough at `now` for a yes.
pub fn sign_in_fresh(signed_in_at: Option<i64>, now: i64) -> bool {
    signed_in_at.is_some_and(|at| at <= now.saturating_add(CLOCK_SLACK_MS) && now.saturating_sub(at) < FRESH_SIGN_IN_MS)
}

/// Whether the app asks the question by itself, after a sign-in or at start: Remote control is available here, Gateway
/// said the organization does not keep end-to-end encrypted sessions, and the person has not answered on this
/// computer. A no is kept; the Remote control switch changes it.
pub fn asks(settings: &Settings) -> bool {
    settings.available && settings.end_to_end == Some(false) && settings.consent.is_none()
}

impl Workbench {
    /// The person's answer on this computer, for `backend`'s account. None: not asked yet.
    pub(crate) fn remote_control_consent(&self, backend: &dyn Backend) -> Option<bool> {
        self.store().remote_control_consent(backend.identity()).ok().flatten()
    }

    /// Whether this computer may hold its `serve` socket to Gateway for `backend`'s account: the person said yes here,
    /// Remote control is on, and the organization does not keep end-to-end encrypted sessions as far as Gateway said.
    pub fn serves_sessions(&self, backend: &dyn Backend) -> bool {
        self.remote_control_consent(backend) == Some(true)
            && self.end_to_end_org(backend.identity()) != Some(true)
            && self
                .store()
                .control_enabled_in(backend.identity(), backend.device_trust())
                .unwrap_or(false)
    }

    /// Keeps the person's answer to "Enable Remote control on this computer?". `signed_in_at` is when the app last
    /// signed in, by this computer's clock: a yes needs one within [`FRESH_SIGN_IN_MS`]. A yes turns Remote control on;
    /// a no leaves the switch as it is.
    pub fn answer_remote_control(&self, accept: bool, signed_in_at: Option<i64>) -> Result<Settings> {
        let backend = self.inner.host.session_sync().ok_or(UNAVAILABLE)?;
        if !self.persistent() || !backend.supports_control() || !self.sync_current(backend.as_ref()) {
            return Err(UNAVAILABLE.to_string());
        }
        let now = crate::now_ms();
        if accept && !sign_in_fresh(signed_in_at, now) {
            return Err(SIGN_IN_AGAIN.to_string());
        }
        let identity = backend.identity();
        self.store().set_remote_control_consent(identity, accept, now)?;
        if accept {
            self.store().set_control_enabled(identity, true)?;
        }
        tell_gateway(&backend, accept);
        self.code_control()
    }

    /// Takes back a yes when the person turns Remote control off: the answer here becomes a no, and Gateway forgets
    /// its record (`DELETE /v1/computers/consent`). Turning it on again asks the question again.
    pub(crate) fn withdraw_remote_control(&self, backend: &Arc<dyn Backend>) -> Result<()> {
        if self.remote_control_consent(backend.as_ref()) != Some(true) {
            return Ok(());
        }
        self.store()
            .set_remote_control_consent(backend.identity(), false, crate::now_ms())?;
        tell_gateway(backend, false);
        Ok(())
    }
}

/// How long a sign-out waits for Gateway to forget this device's yes.
pub const SIGN_OUT_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

impl Workbench {
    /// Before the app signs out, while its token still works: Gateway forgets this device's yes
    /// (`DELETE /v1/computers/consent`, at most [`SIGN_OUT_LIMIT`]), and the answer here goes, so the next sign-in asks
    /// again. Signing out withdraws the consent, as `PRIVACY.md` says.
    pub async fn sign_out_remote_control(&self) {
        let Some(backend) = self.inner.host.session_sync() else {
            return;
        };
        let identity = backend.identity().clone();
        let Some(answer) = self.remote_control_consent(backend.as_ref()) else {
            return;
        };
        if answer {
            match tokio::time::timeout(SIGN_OUT_LIMIT, backend.remote_control_consent(false)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    eprintln!("nexus-workbench: Gateway did not forget the Remote control answer: {error}")
                }
                Err(_) => eprintln!("nexus-workbench: Gateway did not answer in time about the Remote control answer"),
            }
        }
        if let Err(error) = self.store().forget_remote_control_consent(&identity) {
            eprintln!("nexus-workbench: the Remote control answer stays: {error}");
        }
    }
}

/// Gateway learns the answer too, in the background; the one kept here stays whatever it answers.
fn tell_gateway(backend: &Arc<dyn Backend>, accept: bool) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let backend = backend.clone();
    runtime.spawn_boxed(async move {
        if let Err(error) = backend.remote_control_consent(accept).await {
            eprintln!("nexus-workbench: Gateway did not record the Remote control answer: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_needs_a_sign_in_within_eighteen_hours() {
        let now = 1_800_000_000_000;
        assert!(!sign_in_fresh(None, now), "no sign-in known");
        assert!(sign_in_fresh(Some(now - 1000), now));
        assert!(sign_in_fresh(Some(now - FRESH_SIGN_IN_MS + 1), now));
        assert!(!sign_in_fresh(Some(now - FRESH_SIGN_IN_MS), now), "18 hours old");
        assert!(sign_in_fresh(Some(now + 30_000), now), "a clock a little behind");
        assert!(!sign_in_fresh(Some(now + 10 * 60_000), now), "a time from the future");
    }
}
