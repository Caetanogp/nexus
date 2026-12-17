//! Provenance for a turn that can ask the person to review a setup proposal.

use crate::{LiveState, TurnPhase, Workbench, event::PermissionMode, store::ThreadRecord};

/// The Desktop account that admitted the turn's input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Authority(String);

impl Authority {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn restrict(current: &mut Option<Self>, incoming: Option<&Self>) {
        if current.as_ref() != incoming {
            *current = None;
        }
    }
}

impl From<String> for Authority {
    fn from(account: String) -> Self {
        Self(account)
    }
}

#[cfg(test)]
impl From<&str> for Authority {
    fn from(account: &str) -> Self {
        Self(account.into())
    }
}

tokio::task_local! {
    static DESKTOP_INPUT: Option<Authority>;
}

/// Scope an in-process interaction from the Desktop Code composer.
/// Wire handlers and service routes never enter this scope.
pub async fn with_desktop_input<T>(account: Option<String>, input: impl Future<Output = T>) -> T {
    with_input(account.map(Authority::from), input).await
}

/// Re-enter the composer scope for input the Desktop already captured.
pub(crate) async fn with_input<T>(authority: Option<Authority>, input: impl Future<Output = T>) -> T {
    DESKTOP_INPUT.scope(authority, input).await
}

pub(crate) fn direct_input() -> Option<Authority> {
    DESKTOP_INPUT.try_with(Clone::clone).ok().flatten()
}

pub(crate) struct Origin {
    turn: String,
    authority: Authority,
}

impl Origin {
    pub(crate) fn authority(&self) -> &Authority {
        &self.authority
    }

    pub(crate) fn matches(&self, state: &LiveState, run: &str) -> bool {
        !state.unreserved_steers.crossed_result
            && state.grant.as_ref().is_some_and(|grant| grant.agent_id == run)
            && state.turns.front().is_some_and(|turn| {
                turn.phase == TurnPhase::Active
                    && turn.id == self.turn
                    && turn.setup_authority.as_ref() == Some(&self.authority)
            })
    }
}

pub(crate) fn bound_record(wb: &Workbench, caller: &str, run: &str) -> Option<ThreadRecord> {
    let record = wb.record(caller).ok()?;
    let current = wb.live(caller)?.state().grant.clone()?;
    (current.agent_id == run
        && current.choice_identity == wb.inner.host.session_choice_identity()
        && record.summary.parent_thread_id.is_none()
        && !record.summary.side_chat
        && !record.summary.archived)
        .then_some(record)
}

/// Capture the active turn's right to propose setup for this Desktop account.
pub(crate) fn origin(
    wb: &Workbench,
    caller: &str,
    run: &str,
    account: &str,
    available_for: impl FnOnce(&ThreadRecord) -> bool,
) -> Option<Origin> {
    let record = bound_record(wb, caller, run)?;
    if !record.summary.orchestration || !available_for(&record) || wb.mode_in_force(&record) == PermissionMode::Plan {
        return None;
    }
    let live = wb.live(caller)?;
    let state = live.state();
    let origin = Origin {
        turn: state.turns.front()?.id.clone(),
        authority: account.to_owned().into(),
    };
    origin.matches(&state, run).then_some(origin)
}
