//! `nexus devices serve` while the desktop app does not run: one computer per machine. When a CLI run kept the desktop
//! app's computer for the signed-in account (`machine.rs`), the service hosts the link under that computer, in the
//! desktop's link folder and under its lock ([`crate::Config::desktop_link`]), as a vouched run does. When the desktop
//! app starts, it asks for the lock, and the service hands it over and hosts its own computer again.
//!
//! There the service carries its own sessions, and starts none: it refuses every request. A start under the desktop's
//! computer would need the desktop's Remote control switch, its phones' grants and its projects. They are in the
//! desktop's store, so the service cannot admit a request for the desktop.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use nexus_link::local::Offer;
use serde_json::Value;
use tokio::sync::{Notify, watch};

use super::host::{Computer, Ended, Host};
use crate::Workbench;
use crate::api::Api;
use crate::computer::Info;
use crate::session_sync::Identity;
use crate::session_sync::control::OwnedDesktop;
use crate::session_sync::control_loop::Performer;

/// What the phone reads when it asks the service, on the desktop's computer, for anything.
const REFUSED: &str = "Open the Nexus desktop app to start sessions on this computer from your phone.";

/// The desktop app's computer, as `nexus devices serve` hosts it.
pub(super) struct Away {
    api: Api,
    machine: Offer,
    /// Gateway refused this device the desktop's computer.
    void: Notify,
}

impl Computer for Away {
    fn workbench(&self) -> &Workbench {
        self.api.workbench()
    }

    fn info(&self) -> BoxFuture<'_, Option<Info>> {
        Box::pin(async move { Some(super::machine::info(&self.machine)) })
    }

    fn request<'a>(&'a self, _phone: &'a str, body: Value) -> BoxFuture<'a, Value> {
        Box::pin(async move { crate::computer::link_request::refusal_reply(&body, "unavailable", REFUSED) })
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

    fn capabilities(&self) -> Vec<String> {
        Vec::new()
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
