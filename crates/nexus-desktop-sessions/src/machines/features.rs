//! What a machine's host offers while its connection is down. A cloud machine sleeps between uses, and the person's
//! action wakes it (`nexus_remote::activity::wakes`). So the controls for its sessions (Allow subsessions, Move to a
//! new worktree, the Terminal tab, Run) stay offered with the features its host named at its last connect. A server
//! reached over SSH does not wake for a call, so its controls still need it connected ([`Machines::has_feature`]).
//!
//! The features are kept in memory only: after the app starts, a sleeping machine's controls show once it has
//! connected once.

use std::collections::HashMap;
use std::sync::Mutex;

use super::Machines;

/// The features each machine's host named at its last connect, by machine id.
#[derive(Default)]
pub(super) struct KnownFeatures(Mutex<HashMap<String, Vec<String>>>);

impl KnownFeatures {
    pub(super) fn keep(&self, machine: &str, features: &[String]) {
        if let Ok(mut known) = self.0.lock() {
            known.insert(machine.to_string(), features.to_vec());
        }
    }

    pub(super) fn forget(&self, machine: &str) {
        if let Ok(mut known) = self.0.lock() {
            known.remove(machine);
        }
    }

    fn names(&self, machine: &str, feature: &str) -> bool {
        self.0.lock().is_ok_and(|known| {
            known
                .get(machine)
                .is_some_and(|features| features.iter().any(|f| f == feature))
        })
    }
}

/// Whether a session's control is offered: its host offers `feature` now, or the machine is a cloud machine whose
/// host offered it at its last connect, since acting wakes it.
fn offered(live: bool, cloud: bool, known: bool) -> bool {
    live || (cloud && known)
}

impl Machines {
    /// Whether the controls that need `feature` are offered for machine `machine`'s sessions ([`offered`]). Use it
    /// for a control whose action wakes the machine; use [`Machines::has_feature`] when the call needs the live
    /// connection.
    pub fn offers(&self, machine: &str, feature: &str) -> bool {
        let live = self.has_feature(machine, feature);
        offered(
            live,
            self.is_cloud(machine),
            self.known_features.names(machine, feature),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleeping_cloud_machine_keeps_the_controls_its_host_offered() {
        assert!(offered(true, false, false), "a connected host's feature");
        assert!(
            offered(false, true, true),
            "a cloud machine asleep: its last connect's feature"
        );
        assert!(
            !offered(false, true, false),
            "a cloud machine whose host never named it"
        );
        assert!(
            !offered(false, false, true),
            "a server out of reach does not wake for a call"
        );
    }

    #[test]
    fn the_features_kept_are_the_last_connects_and_go_with_the_machine() {
        let known = KnownFeatures::default();
        assert!(!known.names("m1", "orchestra"));
        known.keep("m1", &["orchestra".into(), "moving".into()]);
        assert!(known.names("m1", "orchestra"));
        assert!(!known.names("m2", "orchestra"));
        known.keep("m1", &["moving".into()]);
        assert!(!known.names("m1", "orchestra"), "an updated host that dropped it");
        known.forget("m1");
        assert!(!known.names("m1", "moving"));
    }
}
