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

#[derive(PartialEq, Eq)]
pub(crate) struct Origin {
    scope: String,
    run: String,
    turn: String,
    authority: Authority,
}

impl Origin {
    pub(crate) fn authority(&self) -> &Authority {
        &self.authority
    }

    pub(crate) fn scope(&self) -> &str {
        &self.scope
    }

    pub(crate) fn current_authority(&self, wb: &Workbench, caller: &str) -> Option<Authority> {
        let current = origin(wb, caller, &self.run)?;
        (&current == self).then_some(current.authority)
    }

    pub(crate) fn matches(&self, state: &LiveState) -> bool {
        !state.unreserved_steers.crossed_result
            && state.grant.as_ref().is_some_and(|grant| grant.agent_id == self.run)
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
    (wb.in_scope(&record.scope)
        && current.agent_id == run
        && current.choice_identity == wb.inner.host.session_choice_identity()
        && !record.summary.side_chat
        && !record.summary.archived)
        .then_some(record)
}

pub(crate) fn mode(wb: &Workbench, record: &ThreadRecord) -> Option<PermissionMode> {
    let mode = wb.mode_in_force(record);
    let ceiling = wb.mode_ceiling_of(&record.summary.id).ok()?;
    Some(ceiling.map_or(mode, |ceiling| mode.lower(ceiling)))
}

pub(crate) fn eligible_record(wb: &Workbench, caller: &str, run: &str) -> Option<ThreadRecord> {
    let record = bound_record(wb, caller, run)?;
    (record.summary.orchestration && mode(wb, &record)? != PermissionMode::Plan).then_some(record)
}

/// Capture the active turn's right to propose setup for this Desktop account.
pub(crate) fn origin(wb: &Workbench, caller: &str, run: &str) -> Option<Origin> {
    let record = eligible_record(wb, caller, run)?;
    let live = wb.live(caller)?;
    let state = live.state();
    let turn = state.turns.front()?;
    let origin = Origin {
        scope: record.scope,
        run: run.into(),
        turn: turn.id.clone(),
        authority: turn.setup_authority.clone()?,
    };
    origin.matches(&state).then_some(origin)
}

mod provenance;
pub(crate) use provenance::{Evidence, Provenance};

/// Keep authority only when every item carries the same authority.
pub(crate) fn shared(mut authorities: impl Iterator<Item = Option<Authority>>) -> Option<Authority> {
    let first = authorities.next()??;
    authorities
        .all(|authority| authority.as_ref() == Some(&first))
        .then_some(first)
}

impl Workbench {
    pub(crate) fn setup_provenance(&self) -> std::sync::MutexGuard<'_, Provenance> {
        self.inner
            .setup_provenance
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Input returned into an existing run can only take rights away.
    pub(crate) fn restrict_setup_input(&self, session: &str, run: Option<&str>, authority: Option<&Authority>) {
        if let Some(live) = self.live(session) {
            let mut state = live.state();
            if run.is_none_or(|run| state.grant.as_ref().is_some_and(|grant| grant.agent_id == run))
                && let Some(turn) = state.turns.front_mut()
            {
                turn.restrict_setup(authority);
            }
        }
    }
}
