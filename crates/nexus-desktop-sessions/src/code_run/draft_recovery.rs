//! Reloads live session fields and drafts from the workbench that owns the local store.

use nexus_task::SpawnBoxed;
use std::{collections::BTreeSet, sync::Arc};

use nexus_remote::machine::{Backoff, Remote, Status};
use nexus_workbench::{
    Workbench,
    awake::{Activity, Hold},
    event::ThreadSummary,
    session_scope::SessionScope,
};
use serde_json::json;

use super::{
    CodeEvent, GpuiHost,
    draft_admission::{LocalDraftSource, ServiceDraftGeneration, read_thread_scope},
};
use crate::services::browser_calls::Guard;

pub(super) enum LocalRunner {
    InProcess(Workbench),
    Service {
        remote: Remote,
        generation: ServiceDraftGeneration,
    },
}

impl LocalRunner {
    pub(super) fn seed(self, host: &Arc<GpuiHost>, runtime: &tokio::runtime::Handle, scope_generation: u64) {
        let source = match &self {
            Self::InProcess(_) => LocalDraftSource::InProcess,
            Self::Service { generation, .. } => LocalDraftSource::Service(*generation),
        };
        let data = host.data.clone();
        let host = Arc::downgrade(host);
        let current = {
            let host = host.clone();
            Arc::new(move || {
                host.upgrade()
                    .is_some_and(|host| source.current(&host) && host.draft_scope_generation() == scope_generation)
            }) as Guard
        };
        let mark = crate::live_fields::mark();
        runtime.spawn_boxed(async move {
            let backoff = Backoff::default();
            let mut retry = backoff.first;
            let threads = loop {
                if !current() {
                    return;
                }
                match self.threads(&current).await {
                    Ok(threads) => break threads,
                    Err(error) => {
                        log::debug!("could not read live session fields: {error}");
                        if !current()
                            || !matches!(&self, Self::Service { remote, .. } if matches!(remote.status(), Status::Connected { .. }))
                        {
                            return;
                        }
                        tokio::time::sleep(retry).await;
                        retry = retry.saturating_mul(2).min(backoff.max);
                    }
                }
            };
            let mut refresh: BTreeSet<_> = threads
                .iter()
                .filter(|thread| thread.status.busy() || thread.in_background)
                .map(|thread| thread.id.clone())
                .collect();

            let include_account_free = {
                let Some(host) = host.upgrade() else { return };
                let Ok(active) = host.scope.read() else { return };
                if !current() {
                    return;
                }
                crate::live_fields::seed(mark, threads);
                if let Err(error) = host.events().unbounded_send(CodeEvent::Changed) {
                    log::debug!("could not report live session fields: {error}");
                }
                host.draft_scope_visible(&active, &SessionScope::Local)
                    && (matches!(&self, Self::Service { .. }) || !active.is_local())
            };
            if include_account_free {
                // The service can still list an organization while Desktop shows the local view.
                // Holds also find local sessions visible alongside an organization.
                match self.holds(&current).await {
                    Ok(holds) => refresh.extend(holds.into_iter().filter_map(draft_hold_thread)),
                    Err(error) => log::debug!("could not read active local sessions: {error}"),
                }
            }
            for thread in refresh {
                if !current() {
                    break;
                }
                let scope = {
                    let data = data.clone();
                    let thread = thread.clone();
                    nexus_task::spawn_blocking(move || read_thread_scope(&data, &thread)).await
                };
                let Ok(Ok(Some(scope))) = scope else {
                    continue;
                };
                let allowed = || {
                    host.upgrade().is_some_and(|host| {
                        host.scope
                            .read()
                            .is_ok_and(|active| current() && host.draft_scope_visible(&active, &scope))
                    })
                };
                if let Err(error) = self.refresh_reply(&thread, allowed).await {
                    log::debug!("could not refresh a live reply: {error}");
                }
            }
        });
    }

    async fn threads(&self, current: &Guard) -> Result<Vec<ThreadSummary>, String> {
        match self {
            Self::InProcess(workbench) => {
                let workbench = workbench.clone();
                nexus_task::spawn_blocking(move || workbench.threads())
                    .await
                    .map_err(|error| error.to_string())?
            }
            Self::Service { remote, .. } => {
                // wb_overview also checks installed agents and calls Gateway.
                let threads = remote
                    .call_if_current("wb_threads", json!({}), current.as_ref())
                    .await?;
                serde_json::from_value(threads).map_err(|error| format!("The background service's threads: {error}"))
            }
        }
    }

    async fn holds(&self, current: &Guard) -> Result<Vec<Hold>, String> {
        match self {
            Self::InProcess(workbench) => {
                let workbench = workbench.clone();
                nexus_task::spawn_blocking(move || workbench.holds())
                    .await
                    .map_err(|error| error.to_string())
            }
            Self::Service { remote, .. } => {
                let mut status = remote
                    .call_if_current("host_status", json!({}), current.as_ref())
                    .await?;
                serde_json::from_value(status["holds"].take()).map_err(|error| error.to_string())
            }
        }
    }

    async fn refresh_reply(&self, thread: &str, current: impl FnOnce() -> bool) -> Result<(), String> {
        match self {
            Self::InProcess(workbench) => {
                if current() {
                    workbench.request_reply_replay(thread);
                }
                Ok(())
            }
            Self::Service { remote, .. } => remote
                .refresh_reply_if_current(thread, current)
                .await
                .map_err(String::from),
        }
    }
}

fn draft_hold_thread(hold: Hold) -> Option<String> {
    match hold.activity {
        Activity::Turn | Activity::Subagent | Activity::Linked => (!hold.thread.is_empty()).then_some(hold.thread),
        Activity::Command | Activity::Wakeup => None,
    }
}

#[cfg(test)]
mod tests;
