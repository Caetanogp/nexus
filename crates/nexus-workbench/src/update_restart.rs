//! An update may stop only the active sessions the person confirmed. New work must ask again.

use std::collections::HashMap;
use std::sync::{Arc, atomic::Ordering};

use serde::{Deserialize, Serialize};

use crate::lease::{self, Locked};
use crate::{Live, Result, Workbench};

// Hold every state until the restart check finishes, without waiting for one ([`lease::try_lock`]).
fn try_lock_sessions(lives: &HashMap<String, Arc<Live>>) -> Result<Vec<Locked<'_>>> {
    let sessions = lease::try_lock(lives);
    if sessions.iter().any(|session| session.state.is_none()) {
        return Err("A session is changing. Wait a moment, then try restarting again.".into());
    }
    Ok(sessions)
}

/// A conversation to offer after the app restarts. No prompts, credentials or native agent identifiers are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub scope: String,
    pub identity: String,
    /// A later message means someone already continued or changed the conversation.
    pub last_user: i64,
    pub last_turn_end: i64,
}

impl Workbench {
    /// Reserve an update restart when the machine's lease is free ([`lease`]), across all organizations.
    /// Idle processes may remain. Shut them down before installing.
    /// Hold the registry and state guards through reservation to keep launches and new turns out.
    pub fn reserve_update_restart(&self) -> Result<()> {
        let outside = self.outside();
        let lives = self.inner.live.lock().unwrap_or_else(|p| p.into_inner());
        let sessions = try_lock_sessions(&lives)?;
        if self.lease_of(&sessions, outside).held() {
            return Err("Code sessions are still running. Finish or stop them, then choose Restart now again.".into());
        }
        self.inner.update_restart.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// The running sessions the machine's lease holds ([`lease`]), in every organization: their turns, approvals,
    /// background work and wake-ups. Idle processes are omitted.
    pub fn update_restart_sessions(&self) -> Result<Vec<Session>> {
        let outside = self.outside();
        let lives = self.inner.live.lock().unwrap_or_else(|p| p.into_inner());
        let sessions = try_lock_sessions(&lives)?;
        let lease = self.lease_of(&sessions, outside);
        sessions
            .iter()
            .filter(|session| lease.holds(session.id, |_| true))
            .map(|session| self.update_session(session.id, session.live))
            .collect()
    }

    /// Freeze new work and return what will stop. Sessions started since the dialog opened require another confirmation.
    pub fn reserve_confirmed_update_restart(&self, confirmed: &[Session]) -> Result<Vec<Session>> {
        let outside = self.outside();
        let lives = self.inner.live.lock().unwrap_or_else(|p| p.into_inner());
        let locked = try_lock_sessions(&lives)?;
        if self.inner.update_restart.load(Ordering::SeqCst) {
            return Err("An update restart is already in progress.".into());
        }
        let lease = self.lease_of(&locked, outside);
        if lease.holds("", |work| work == crate::lease::Work::Starting) {
            return Err(
                "A session is starting or receiving a message. Wait a moment, then try restarting again.".into(),
            );
        }
        let mut sessions = Vec::new();
        for Locked { id, live, .. } in &locked {
            if !lease.holds(id, |_| true) {
                continue;
            }
            if !confirmed.iter().any(|session| {
                session.id == *id && session.scope == live.scope && session.identity == live.recovery_identity
            }) {
                return Err("More agents started working. Review the running agents before restarting.".into());
            }
            sessions.push(self.update_session(id, live)?);
        }
        self.inner.update_restart.store(true, Ordering::SeqCst);
        Ok(sessions)
    }

    fn update_session(&self, id: &str, live: &Live) -> Result<Session> {
        Ok(Session {
            id: id.to_string(),
            scope: live.scope.clone(),
            identity: live.recovery_identity.clone(),
            last_user: self.reader().last_seqs(id, 0)?.user.unwrap_or(0),
            last_turn_end: self.reader().last_seqs(id, 0)?.turn_end.unwrap_or(0),
        })
    }

    /// Continue only an unchanged conversation in the current scope. A later message must never receive another Continue.
    pub async fn resume_after_update(&self, session: &Session) -> Result<()> {
        if self.inner.host.update_recovery_identity().as_deref() != Some(session.identity.as_str()) {
            return Err("The signed-in account changed. Switch back before continuing this agent.".into());
        }
        if !self.in_scope(&session.scope) {
            return Err("Switch to this session's organization before continuing it.".into());
        }
        let record = self.record(&session.id)?;
        if record.scope != session.scope {
            return Err("This session belongs to another organization.".into());
        }
        if record.summary.archived {
            return Err("This session is archived. Open it to continue.".into());
        }
        if self.is_live(&session.id) {
            return Ok(());
        }
        let ends = self.reader().last_turn_ends(&session.id)?;
        let last_user = self.reader().last_seqs(&session.id, 0)?.user.unwrap_or(0);
        // The start resumed this cut turn by itself (`restart_resume`) and its Continue is on the way: not a second.
        if last_user == session.last_user {
            let since = session.last_user.max(session.last_turn_end);
            let resumed = self.reader().events_after(&session.id, since)?.iter().any(|event| {
                matches!(&event.event, crate::event::WbEvent::Notice { text }
                    if crate::restart_resume::is_resume_notice(text))
            });
            if resumed {
                return Ok(());
            }
        }
        if last_user > session.last_user {
            let failed_launch = ends.first().is_some_and(|event| {
                event.seq > last_user
                    && matches!(
                        event.event,
                        crate::event::WbEvent::TurnEnd {
                            status: crate::event::TurnStatus::Error,
                            ..
                        }
                    )
            });
            let page = self
                .reader()
                .events_page(&session.id, Some(last_user.saturating_add(1)), Some(1))?;
            let was_continue = page.events.iter().any(|event| {
                event.seq == last_user
                    && matches!(&event.event,
                crate::event::WbEvent::User { text, from: None, .. } if text == crate::CONTINUE)
            });
            // A launch can fail after the Continue is logged. Explicit Retry may try that failed launch again.
            if !failed_launch || !was_continue {
                return Ok(());
            }
        }
        if ends.iter().any(|event| {
            event.seq > session.last_turn_end
                && matches!(
                    event.event,
                    crate::event::WbEvent::TurnEnd {
                        status: crate::event::TurnStatus::Completed,
                        ..
                    }
                )
        }) {
            return Ok(());
        }
        self.resume(&session.id).await?;
        // The send API records launch failures in the transcript and can return Ok. Keep recovery retryable.
        if !self.is_live(&session.id)
            && self.reader().last_turn_ends(&session.id)?.first().is_some_and(|event| {
                event.seq > session.last_turn_end
                    && matches!(
                        event.event,
                        crate::event::WbEvent::TurnEnd {
                            status: crate::event::TurnStatus::Error,
                            ..
                        }
                    )
            })
        {
            return Err("The agent could not start. Open this session for details, then retry.".into());
        }
        Ok(())
    }
}
