//! A server's dev servers, reached from this computer for its sessions' Browser (`side/browser/server_preview.rs`):
//! one `ssh -N -L` forward per port (`nexus_remote::forward`), on the server's own SSH destination. The forwards
//! close when the server is removed or gets another address, when its connection is lost or closed, when the app
//! signs in to another Gateway, and when the app quits.

use std::sync::Arc;

use nexus_remote::forward::Forwards;
use nexus_remote::ssh::Target;

use super::{Machines, Reach};

impl Machines {
    /// Whether `machine` is a server reached over SSH, not a cloud machine.
    pub fn is_server(&self, machine: &str) -> bool {
        self.server_target(machine).is_some()
    }

    /// Server `machine`'s name, as saved.
    pub fn server_name(&self, machine: &str) -> Option<String> {
        self.with_server(machine, |server| server.setting.name.clone())
    }

    fn server_target(&self, machine: &str) -> Option<Target> {
        self.with_server(machine, |server| match server.reach {
            Reach::Ssh(_) => Some(Target::Ssh {
                destination: server.setting.ssh.trim().to_string(),
            }),
            Reach::Cloud => None,
        })
        .flatten()
    }

    /// Whether a session on `machine` opens its `localhost` addresses through a forward to the machine: a server's,
    /// or a cloud machine's.
    pub fn forwards_previews(&self, machine: &str) -> bool {
        self.is_server(machine) || self.is_cloud(machine)
    }

    /// The port on this computer that reaches `port` on `machine`: a live forward's, else a new one. A server's
    /// forwards are kept here; a cloud machine's are the cloud machines' (`Cloud::preview`). Run it on the app's Tokio
    /// runtime: it starts `ssh` and waits until the forward accepts.
    pub async fn preview(&self, machine: &str, port: u16) -> Result<u16, String> {
        if self.is_cloud(machine) {
            let cloud = self.cloud_machines().ok_or_else(|| super::NOT_HERE.to_string())?;
            let address = cloud.preview(machine, port).await?;
            return local_port(&address).ok_or_else(|| "The preview address is invalid.".to_string());
        }
        let target = self
            .server_target(machine)
            .ok_or_else(|| "This server is no longer in your servers.".to_string())?;
        let forwards = {
            let mut previews = self
                .previews
                .lock()
                .map_err(|_| "The previews are unavailable.".to_string())?;
            Arc::clone(previews.entry(machine.to_string()).or_default())
        };
        forwards.get(&target, port).await
    }

    /// Closes the forwards to server `machine`, or to every server.
    /// A cloud machine's forwards close with the machine (`Cloud`), not here.
    pub(super) fn close_previews(&self, machine: Option<&str>) {
        let closed: Vec<Arc<Forwards>> = match self.previews.lock() {
            Ok(mut previews) => match machine {
                Some(machine) => previews.remove(machine).into_iter().collect(),
                None => previews.drain().map(|(_, forwards)| forwards).collect(),
            },
            Err(_) => return,
        };
        // Outside the lock: a forward in the middle of starting still holds its own copy.
        for forwards in closed {
            forwards.close();
        }
    }
}

/// The port of a cloud forward's address, `http://127.0.0.1:<port>`.
fn local_port(address: &str) -> Option<u16> {
    address
        .strip_prefix("http://127.0.0.1:")
        .map(|rest| rest.trim_end_matches('/'))
        .and_then(|port| port.parse().ok())
        .filter(|port| *port != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::tests::{Fake, machines, settings};

    #[test]
    fn a_cloud_forwards_address_names_its_port_here() {
        assert_eq!(local_port("http://127.0.0.1:41234"), Some(41234));
        assert_eq!(local_port("http://127.0.0.1:41234/"), Some(41234));
        for bad in [
            "http://127.0.0.1:0",
            "http://127.0.0.1:x",
            "http://localhost:3000",
            "",
            "41234",
        ] {
            assert_eq!(local_port(bad), None, "{bad:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cloud_machines_previews_go_through_the_cloud_machines() {
        let machines = machines(&Fake::new(nexus_workbench::api::PROTOCOL));
        let mut saved = settings(&[("c1", "cloud")]);
        saved.machines[0].kind = "cloud".into();
        machines.sync(&saved);
        assert!(machines.is_cloud("c1"));
        assert!(!machines.is_server("c1"));
        assert!(machines.forwards_previews("c1"));
        // No SSH forward of its own: the cloud machines hold it, and they do not run here yet.
        assert_eq!(
            machines.preview("c1", 3000).await,
            Err(crate::machines::NOT_HERE.to_string())
        );
        assert!(machines.previews.lock().is_ok_and(|previews| previews.is_empty()));
        machines.shutdown();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_a_server_gets_previews_and_they_close_with_it() {
        let machines = machines(&Fake::new(nexus_workbench::api::PROTOCOL));
        machines.sync(&settings(&[("m1", "me@box")]));
        assert_eq!(machines.server_name("m1").as_deref(), Some("m1"));
        assert!(machines.is_server("m1"));
        assert!(!machines.is_server("m2"));
        assert!(machines.forwards_previews("m1"));
        assert!(!machines.forwards_previews("m2"));
        assert_eq!(
            machines.server_target("m1"),
            Some(Target::Ssh {
                destination: "me@box".into()
            })
        );
        if let Ok(mut previews) = machines.previews.lock() {
            previews.insert("m1".into(), Arc::default());
        }
        machines.sync(&settings(&[]));
        assert!(machines.previews.lock().is_ok_and(|previews| previews.is_empty()));
        assert!(!machines.is_server("m1"));
        machines.shutdown();
    }
}
