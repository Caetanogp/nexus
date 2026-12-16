//! What a machine session's Files and Commands windows share (`files_detach`, `commands_detach`): the proof that they
//! still show that machine's session, and the line they show while the machine sleeps or its connection is down.
use super::gateway_access::{AccountApp, AccountGateway};
use crate::{
    backend::ExecutionAuthority,
    cloud::words::{cloud_view, is_asleep},
    machine_view::status_view,
    machines::Machines,
    side::server::ServerPlace,
    windows::retention::Identity,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) type Guard = Arc<dyn Fn() -> bool + Send + Sync>;
/// Why the machine does not answer now; None while it is connected. Asking never wakes it.
pub(super) type Link = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Session `session` on server or cloud machine `machine`.
#[derive(Clone)]
pub(super) struct MachineSession {
    pub machines: Arc<Machines>,
    pub machine: String,
    pub session: String,
}

impl MachineSession {
    /// True while the same sign-in holds and the same machine holds the session, asleep or out of reach included.
    /// False for good once either ends: a deleted session, a removed machine or another account.
    pub fn guard(&self, identity: &Identity, account: ExecutionAuthority, backend: AccountGateway) -> Guard {
        let (source, identity) = (self.clone(), identity.clone());
        let live = AtomicBool::new(true);
        Arc::new(move || {
            if !live.load(Ordering::SeqCst) {
                return false;
            }
            let current = account.current()
                && backend.matches_identity(&identity)
                && source.machines.machine_of(&source.session).as_ref() == Some(&source.machine)
                && account.current();
            if !current {
                live.store(false, Ordering::SeqCst);
            }
            current && live.load(Ordering::SeqCst)
        })
    }

    pub fn link(&self) -> Link {
        let source = self.clone();
        Arc::new(move || {
            let (machines, machine) = (&source.machines, &source.machine);
            if machines.connected_as(machine).is_some() {
                return None;
            }
            let cloud = machines
                .cloud()
                .into_iter()
                .find(|view| view.id == *machine)
                .map(|view| {
                    let label = cloud_view(&view.info, &view.status, nexus_workbench::now_ms()).label;
                    away(label, is_asleep(&view.info))
                });
            let server = || {
                let view = machines.servers().into_iter().find(|view| view.id == *machine)?;
                Some(away(status_view(&view.status).label, false))
            };
            Some(cloud.or_else(server).unwrap_or_else(|| away("Offline", false)))
        })
    }

    pub fn place(&self) -> ServerPlace {
        ServerPlace {
            machines: self.machines.clone(),
            machine: self.machine.clone(),
            thread: Some(self.session.clone()),
            project: None,
        }
    }

    /// The session's title as its machine last said it. A sleeping machine's sessions may not be read yet.
    pub fn title(&self) -> String {
        self.machines
            .thread(&self.machine, &self.session)
            .map_or_else(|| "Session".into(), |thread| thread.title)
    }

    /// Whether the session works now, as its machine last said.
    pub fn running(&self) -> Option<bool> {
        let thread = self.machines.thread(&self.machine, &self.session)?;
        Some(crate::code::Status::of(thread.status) == crate::code::Status::Running)
    }
}

/// The line a machine's window shows while the machine does not answer. `label` is the sidebar's word for its state.
fn away(label: &str, asleep: bool) -> String {
    if asleep {
        "This session's machine is asleep. Send the session a message to wake it; this window updates then.".into()
    } else {
        format!("This session's machine is not connected ({label}). This window updates when it is back.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_window_says_whether_its_machine_sleeps_or_is_out_of_reach() {
        assert!(away("Asleep", true).contains("is asleep"));
        let offline = away("Reconnecting…", false);
        assert!(offline.contains("not connected (Reconnecting…)"), "{offline}");
    }
}
