//! The sessions `nexus devices serve` starts under the desktop app's computer while the app is away (`away.rs`). They
//! stay the desktop's computer's sessions, so the phone never sees one jump to another computer:
//!
//! - the service keeps which ones they are (`Store::mark_desktop_session`), while it keeps the desktop's computer
//!   (`machine.rs`);
//! - its own computer does not list them ([`Workbench::desktop_holds`], `run.rs`);
//! - when the desktop app's host carries the account again, each attaches there as a CLI run does ([`Api::hand_back`]);
//! - each launch reads the desktop's Claude trust answer for its project from the desktop's consent, and keeps none
//!   here ([`Workbench::desktop_trust`]).

use crate::computer::Origin;
use crate::session_sync::Identity;
use crate::store::Store;
use crate::{Result, Workbench};

impl Store {
    /// Where the session `local` runs, as the phone reads it: the desktop app's computer for a session started under
    /// it while this service keeps that computer for `identity`; else this computer ([`Store::computer_origin`]).
    pub(crate) fn session_origin(&self, identity: &Identity, local: &str) -> Result<Origin> {
        let kept = self
            .desktop_session(local)?
            .and_then(|computer| super::machine::kept_in(self, identity).filter(|kept| kept.computer_id == computer));
        match kept {
            Some(kept) => Ok(Origin::Computer {
                computer_id: kept.computer_id,
                name: kept.name,
            }),
            None => self.computer_origin(&identity.scope, &identity.user),
        }
    }
}

impl Workbench {
    /// Whether the session `local` is the desktop app's computer's: this service started it there, and still keeps
    /// that computer for `identity`.
    pub(crate) fn desktop_holds(&self, identity: &Identity, local: &str) -> bool {
        let store = self.store();
        store.desktop_session(local).ok().flatten().is_some_and(|computer| {
            super::machine::kept_in(&store, identity).is_some_and(|kept| kept.computer_id == computer)
        })
    }

    /// The desktop app's Claude trust answer for the project at `path`, for a session started under the desktop's
    /// computer (`thread`): read from the desktop's consent now. None for a session of this computer. Some(None) when
    /// the consent gives no answer: the project's settings stay off.
    pub(crate) fn desktop_trust(&self, thread: &str, path: &str) -> Option<Option<bool>> {
        let computer = self.store().desktop_session(thread).ok().flatten()?;
        let dir = self
            .inner
            .config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .desktop_link
            .clone();
        let identity = self.inner.host.session_sync().map(|backend| backend.identity().clone());
        let consent = dir
            .zip(identity)
            .and_then(|(dir, identity)| super::consent_snapshot::read(&dir, &identity, &computer));
        Some(consent.and_then(|consent| {
            consent
                .projects
                .into_iter()
                .find(|project| project.path == path)?
                .claude_trust
        }))
    }

    /// The desktop's sessions to attach to its host: by local thread, the sync id. Only sessions synced for
    /// `identity`, as a CLI run needs before it attaches (`run.rs`).
    #[cfg(unix)]
    fn desktop_sessions_held(&self, identity: &Identity) -> Vec<(String, String)> {
        let store = self.store();
        let Some(kept) = super::machine::kept_in(&store, identity) else {
            return Vec::new();
        };
        let locals = store.desktop_sessions(&kept.computer_id).unwrap_or_default();
        locals
            .into_iter()
            .filter_map(|local| {
                let target = store.sync_target(&local).ok().flatten()?;
                (target.identity == *identity && target.confirmed != 0 && !target.deleted)
                    .then_some((local, target.sync_id))
            })
            .collect()
    }
}

#[cfg(unix)]
mod carry {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::watch;
    use tokio::task::JoinHandle;

    use super::super::run::{Leave, ThreadRun};
    use crate::api::Api;
    use crate::session_sync::control::OwnedDesktop;

    /// How often the service looks for the desktop app's host.
    const LOOK: Duration = Duration::from_secs(5);

    /// The attachments that run now, by local thread. They end with it.
    #[derive(Default)]
    struct Attached(HashMap<String, JoinHandle<()>>);

    impl Drop for Attached {
        fn drop(&mut self) {
            for task in self.0.values() {
                task.abort();
            }
        }
    }

    impl Api {
        /// While this service hosts its own computer, puts the sessions it started under the desktop app's computer
        /// back there: once the desktop app's host carries the account, each attaches to it as a CLI run does, and its
        /// session goes up as the desktop computer's ([`Leave::Unserved`]). Until `stop`.
        pub(in crate::device_link) async fn hand_back(&self, stop: &watch::Receiver<bool>) {
            let wb = self.workbench();
            let desktop = wb
                .inner
                .config
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .desktop_link
                .clone();
            let (Some(desktop), Some(computer)) = (desktop, wb.store().file()) else {
                return std::future::pending().await;
            };
            let mut attached = Attached::default();
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(LOOK) => {}
                    () = nexus_link::stopped(stop) => return,
                }
                attached.0.retain(|_, task| !task.is_finished());
                let Some(backend) = wb
                    .inner
                    .host
                    .session_sync()
                    .filter(|backend| wb.sync_current(backend.as_ref()))
                else {
                    continue;
                };
                let account = super::super::serve::account(backend.identity());
                if nexus_link::local::carries(&desktop).as_deref() != Some(account.as_str()) {
                    continue;
                }
                for (local, sync_id) in wb.desktop_sessions_held(backend.identity()) {
                    if attached.0.contains_key(&local) {
                        continue;
                    }
                    let run = Arc::new(ThreadRun {
                        wb: wb.clone(),
                        performer: Arc::new(OwnedDesktop(wb.clone())),
                        local: local.clone(),
                        sync_id,
                        computer: computer.clone(),
                        machine: None,
                        void: tokio::sync::Notify::new(),
                        leasing: Default::default(),
                    });
                    let (wb, backend, desktop, mut stop) = (wb.clone(), backend.clone(), desktop.clone(), stop.clone());
                    let task = nexus_task::spawn(async move {
                        let Ok(attachment) = nexus_link::local::attach(&desktop, vec![run.sync_id.clone()]).await
                        else {
                            return;
                        };
                        wb.serve_attachment(attachment, backend, run, Leave::Unserved, &mut stop)
                            .await;
                    });
                    attached.0.insert(local, task);
                }
            }
        }
    }
}

#[cfg(not(unix))]
impl crate::api::Api {
    pub(in crate::device_link) async fn hand_back(&self, _stop: &tokio::sync::watch::Receiver<bool>) {
        std::future::pending().await
    }
}

#[cfg(all(test, unix))]
#[path = "desktop_sessions_tests.rs"]
mod tests;
