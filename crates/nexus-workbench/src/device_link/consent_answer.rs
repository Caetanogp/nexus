//! "Enable Remote control on this computer?" for a process with no app around it: the CLI and `nexus-host`. It keeps
//! the person's answer in that process's store, as the app keeps its own ([`super::consent`]), with the same 18-hour
//! sign-in rule. It tells Gateway before it returns, because the process may end right after. Only the person's
//! answer here sets it: Gateway's record never does.

use std::time::Duration;

use super::consent::{SIGN_IN_AGAIN, sign_in_fresh};
use crate::Result;
use crate::session_sync::{Backend, Identity};
use crate::store::Store;

/// How long an answer waits for Gateway to record it.
pub const GATEWAY_LIMIT: Duration = Duration::from_secs(10);

/// What the question says for one account on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The person answered here: yes or no.
    Answered(bool),
    /// The organization keeps end-to-end encrypted sessions: Nexus servers never hold them, and nobody is asked.
    EndToEnd,
    /// Not answered here yet: ask.
    Unanswered,
}

/// One account's answer in one store.
pub struct Answerer<'a> {
    store: &'a Store,
    backend: &'a dyn Backend,
}

impl<'a> Answerer<'a> {
    /// The answer of `backend`'s account, kept in `store`.
    pub fn new(store: &'a Store, backend: &'a dyn Backend) -> Answerer<'a> {
        Answerer { store, backend }
    }

    fn identity(&self) -> &Identity {
        self.backend.identity()
    }

    /// The person's answer kept here. None: not answered yet.
    pub fn kept(&self) -> Result<Option<bool>> {
        self.store.remote_control_consent(self.identity())
    }

    /// What the question says now: an end-to-end organization first (`GET /v1/computers/consent`), else the answer
    /// kept here. When Gateway does not answer, the answer kept here stands, and an unanswered question is an error:
    /// nobody is asked before Gateway said the organization is not end-to-end.
    pub async fn standing(&self) -> Result<Standing> {
        let record = tokio::time::timeout(GATEWAY_LIMIT, self.backend.remote_control_record()).await;
        let kept = self.kept()?;
        match (record, kept) {
            (Ok(Ok(record)), _) if record.end_to_end => Ok(Standing::EndToEnd),
            (_, Some(answer)) => Ok(Standing::Answered(answer)),
            (Ok(Ok(_)), None) => Ok(Standing::Unanswered),
            (Ok(Err(error)), None) => Err(format!(
                "Nexus Gateway did not say whether Remote control is available: {error}"
            )),
            (Err(_), None) => Err("Nexus Gateway did not answer in time about Remote control.".to_string()),
        }
    }

    /// Keeps the person's answer here, then tells Gateway (`PUT` for a yes, `DELETE` for a no). `signed_in_at` is the
    /// last sign-in, in Unix ms by this computer's clock: a yes needs one within the last 18 hours. A yes turns Remote
    /// control on; a no leaves the switch as it is. An error after the answer is kept means only Gateway did not hear
    /// it: the `serve` socket records a yes again when it dials.
    pub async fn answer(&self, accept: bool, signed_in_at: Option<i64>) -> Result<()> {
        let now = crate::now_ms();
        if accept && !sign_in_fresh(signed_in_at, now) {
            return Err(SIGN_IN_AGAIN.to_string());
        }
        self.store.set_remote_control_consent(self.identity(), accept, now)?;
        if accept {
            self.store.set_control_enabled(self.identity(), true)?;
        }
        self.tell(accept).await
    }

    /// Takes back a yes: the answer here becomes a no, and Gateway forgets its record. Says whether there was a yes.
    pub async fn withdraw(&self) -> Result<bool> {
        if self.kept()? != Some(true) {
            return Ok(false);
        }
        self.store
            .set_remote_control_consent(self.identity(), false, crate::now_ms())?;
        self.tell(false).await.map(|()| true)
    }

    /// Before a sign-out, while the token still works: Gateway forgets a yes, and the answer here goes, so the next
    /// sign-in asks again. The answer here goes even when Gateway does not answer.
    pub async fn sign_out(&self) -> Result<()> {
        let told = match self.kept()? {
            Some(true) => self.tell(false).await,
            _ => Ok(()),
        };
        self.store.forget_remote_control_consent(self.identity())?;
        told
    }

    async fn tell(&self, accept: bool) -> Result<()> {
        match tokio::time::timeout(GATEWAY_LIMIT, self.backend.remote_control_consent(accept)).await {
            Ok(told) => told,
            Err(_) => Err("Nexus Gateway did not answer in time about Remote control.".to_string()),
        }
    }
}

/// The person's answer kept in `store` for `identity`, with no Gateway call: for a status line. None: not answered.
pub fn kept_in(store: &Store, identity: &Identity) -> Result<Option<bool>> {
    store.remote_control_consent(identity)
}

/// Copies `identity`'s answer from `from` to `to`, or its absence: `nexus devices serve` follows the answer the CLI
/// keeps in its session log, as it follows the Phone control switch.
pub fn follow(from: &Store, to: &Store, identity: &Identity) -> Result<()> {
    let answer = from.remote_control_consent(identity)?;
    if to.remote_control_consent(identity)? == answer {
        return Ok(());
    }
    match answer {
        Some(answer) => to.set_remote_control_consent(identity, answer, crate::now_ms()),
        None => to.forget_remote_control_consent(identity),
    }
}
