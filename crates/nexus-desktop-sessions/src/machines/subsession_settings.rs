//! Settings' subsession settings for servers and cloud machines: the limits, the watch-notice cap and the switches.
//! Each machine whose host takes them (`SUBSESSIONS_FEATURE`) gets them when it connects and after each save. The
//! host applies them under its own ceiling (nexus-workbench `orchestra::handed_subsessions`). A host that is older
//! keeps its fixed limits.

use nexus_task::SpawnBoxed;
use nexus_workbench::orchestra::handed_subsessions::{HandedSubsessions, SUBSESSIONS_CALL, SUBSESSIONS_FEATURE};
use serde_json::Value;

use super::Machines;

impl Machines {
    /// Settings' subsession settings: each connected machine that takes them gets them now, and each that connects
    /// later. A sleeping cloud machine is not woken.
    pub fn hand_subsessions(&self, settings: nexus_workbench::Subsessions) {
        let Ok(handed) = serde_json::to_value(HandedSubsessions::from(settings)) else {
            return;
        };
        if let Ok(mut held) = self.subsessions.lock() {
            *held = Some(handed.clone());
        }
        let ids: Vec<String> = self
            .state
            .lock()
            .map(|state| state.servers.iter().map(|server| server.setting.id.clone()).collect())
            .unwrap_or_default();
        for machine in ids {
            self.send_subsessions(&machine, handed.clone());
        }
    }

    /// Machine `machine` connected: it gets the settings as last handed.
    pub(super) fn hand_subsessions_to(&self, machine: &str) {
        let handed = self.subsessions.lock().ok().and_then(|held| held.clone());
        if let Some(handed) = handed {
            self.send_subsessions(machine, handed);
        }
    }

    fn send_subsessions(&self, machine: &str, handed: Value) {
        if !self.has_feature(machine, SUBSESSIONS_FEATURE) {
            return;
        }
        let Ok(remote) = self.remote(machine) else { return };
        let machine = machine.to_string();
        self.runtime.spawn_boxed(async move {
            if let Err(error) = remote.call(SUBSESSIONS_CALL, handed).await {
                eprintln!("nexus-desktop-gpui: {machine} took no subsession settings: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use nexus_workbench::api::PROTOCOL;

    use super::*;
    use crate::machines::tests::{Fake, machines, settings, until};

    fn took(fake: &Fake, max_starts: u32) -> bool {
        fake.host.lock().is_ok_and(|host| {
            host.handed
                .iter()
                .any(|(call, args)| call == SUBSESSIONS_CALL && args["limits"]["maxStarts"] == max_starts)
        })
    }

    fn with_starts(max_starts: u32) -> nexus_workbench::Subsessions {
        nexus_workbench::Subsessions {
            limits: nexus_workbench::Limits {
                max_starts: Some(max_starts),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A host that takes them gets Settings' subsession settings when it connects, and again when they change.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn subsession_settings_reach_each_host_that_takes_them() {
        let fake = Fake::with_features(PROTOCOL, &[SUBSESSIONS_FEATURE]);
        let machines = machines(&fake);
        machines.hand_subsessions(with_starts(3));
        machines.sync(&settings(&[("m1", "me@box")]));
        until("the hand-off at connect", || took(&fake, 3)).await;
        machines.hand_subsessions(with_starts(2));
        until("the change", || took(&fake, 2)).await;
        machines.shutdown();
    }

    /// An older host keeps its own limits: nothing is sent to it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_older_host_gets_no_subsession_settings() {
        let fake = Fake::new(PROTOCOL);
        let machines = machines(&fake);
        machines.hand_subsessions(with_starts(3));
        machines.sync(&settings(&[("m1", "me@box")]));
        until("connected", || {
            machines.has_feature("m1", nexus_workbench::clone::FEATURE)
        })
        .await;
        machines.hand_subsessions(with_starts(2));
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!took(&fake, 3) && !took(&fake, 2));
        machines.shutdown();
    }
}
