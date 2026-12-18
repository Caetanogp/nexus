//! `nexus devices serve` while the desktop app does not run: one computer per machine. When a CLI run kept the desktop
//! app's computer for the signed-in account (`machine.rs`), the service hosts the link under that computer, in the
//! desktop's link folder and under its lock ([`crate::Config::desktop_link`]), as a vouched run does. When the desktop
//! app starts, it asks for the lock, and the service hands it over and hosts its own computer again.
//!
//! There the service carries its own sessions, and admits a phone's request as the desktop app would: by the
//! desktop's consent, which the desktop's host wrote to its link folder (`consent_snapshot.rs`). Without it, the service
//! refuses every request. A session it starts there stays the desktop's computer's (`desktop_sessions.rs`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use nexus_link::local::Offer;
use serde_json::Value;
use tokio::sync::{Notify, watch};

use super::consent_snapshot::Desktop;
use super::host::{Computer, Ended, Host};
use crate::Workbench;
use crate::api::Api;
use crate::computer::Info;
use crate::session_sync::Identity;
use crate::session_sync::control::OwnedDesktop;
use crate::session_sync::control_loop::Performer;

/// The desktop app's computer, as `nexus devices serve` hosts it.
pub(super) struct Away {
    api: Api,
    machine: Offer,
    /// The desktop's link folder, which holds its consent.
    desktop: Desktop,
    /// Gateway refused this device the desktop's computer.
    void: Notify,
}

impl Computer for Away {
    fn workbench(&self) -> &Workbench {
        self.api.workbench()
    }

    /// The desktop's computer, at the generation of its consent when there is one to read.
    fn info(&self) -> BoxFuture<'_, Option<Info>> {
        Box::pin(async move {
            let mut info = super::machine::info(&self.machine);
            let backend = self.api.workbench().inner.host.session_sync();
            if let Some(consent) = backend.and_then(|backend| self.desktop.consent(backend.identity())) {
                info.generation = consent.generation;
            }
            Some(info)
        })
    }

    fn request<'a>(&'a self, phone: &'a str, body: Value) -> BoxFuture<'a, Value> {
        Box::pin(
            self.api
                .desktop_link_request(&self.desktop.dir, &self.desktop.computer_id, phone, body),
        )
    }

    fn performer(&self) -> Arc<dyn Performer> {
        Arc::new(OwnedDesktop(self.api.workbench().clone()))
    }

    /// The service's own sessions, as on its own computer.
    fn owns(&self, identity: &Identity, thread: &str) -> Option<String> {
        self.api
            .workbench()
            .store()
            .control_by_sync(identity, thread)
            .ok()
            .flatten()
            .map(|target| target.local)
    }

    /// The desktop app takes its computer back.
    fn yields(&self) -> bool {
        true
    }

    /// What the desktop app's computer offers: the service answers for it.
    fn capabilities(&self) -> Vec<String> {
        super::run::CAPABILITIES
            .iter()
            .map(|capability| capability.to_string())
            .collect()
    }

    fn drain(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.api.workbench().control_desktop_commands_once())
    }

    fn refused(&self) {
        self.void.notify_one();
    }

    /// The service's store lists its own computer's old copies, not the desktop's.
    fn keeps_old_copies(&self) -> bool {
        false
    }
}

impl Api {
    /// The desktop's computer this service may host now, and the desktop's link folder: the computer is kept for the
    /// signed-in account, and no host holds the folder's lock.
    pub(super) fn desktop_away(&self) -> Option<(Offer, PathBuf)> {
        let wb = self.workbench();
        let desktop = wb
            .inner
            .config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .desktop_link
            .clone()?;
        let backend = wb
            .inner
            .host
            .session_sync()
            .filter(|backend| wb.sync_current(backend.as_ref()))?;
        let machine = super::machine::kept(&wb.store().file()?, backend.identity())?;
        (!nexus_link::local::held(&desktop)).then_some((machine, desktop))
    }

    /// Hosts `machine` in the desktop's link folder `desktop` until `stop`, until the desktop app asks for the lock, or
    /// until Gateway refuses this device that computer: the computer is forgotten then. None when another host took the
    /// lock first.
    pub(super) async fn host_desktop_away(
        &self,
        machine: Offer,
        desktop: &Path,
        stop: &watch::Receiver<bool>,
    ) -> Option<Ended> {
        let lock = nexus_link::local::try_lock(desktop).ok().flatten()?;
        let computer_id = machine.computer_id.clone();
        let away = Arc::new(Away {
            api: self.clone(),
            desktop: Desktop {
                dir: desktop.to_path_buf(),
                computer_id: computer_id.clone(),
            },
            machine,
            void: Notify::new(),
        });
        let (stepped_down, hosting) = watch::channel(false);
        let hosted = Host::new(away.clone()).run(desktop.to_path_buf(), hosting);
        tokio::pin!(hosted);
        let refused = tokio::select! {
            ended = &mut hosted => {
                drop(lock);
                return Some(ended);
            }
            () = away.void.notified() => true,
            () = nexus_link::stopped(stop) => false,
        };
        // The host sees `stepped_down` and says goodbye to its phones.
        let _ = stepped_down.send(true);
        let ended = hosted.await;
        drop(lock);
        if refused {
            let wb = self.workbench();
            if let (Some(store), Some(backend)) = (wb.store().file(), wb.inner.host.session_sync()) {
                super::machine::forget(&store, backend.identity(), &computer_id);
            }
        }
        Some(ended)
    }
}
