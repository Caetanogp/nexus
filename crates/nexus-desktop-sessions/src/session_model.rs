//! One model of this window's cloud sessions: their machines, and what the person sent each session that has not
//! shown in its own state yet.
//!
//! Every source of change feeds it one [`Event`] through [`CloudSessions::apply`]: the machines read again, a send,
//! the machine's answer, a list read, a machine gone. Views only read it. Before, each source changed flags on the
//! window and called its own subset of the passes that reconciled them, so a source that missed one left a session
//! working forever.

use std::collections::{HashMap, HashSet};

use crate::cloud::CloudState;
use crate::cloud::words::is_asleep;
use crate::machines::CloudView;

/// What happened to the cloud sessions.
#[derive(Debug, Clone)]
pub enum Event {
    /// The machines were read again.
    Machines(Vec<CloudView>),
    /// The person sent `session`, which runs on `machine`, a message. The session works from now on: a sleeping
    /// machine wakes first.
    Sent { session: String, machine: String },
    /// A start in this window made `session` on `machine`, and its machine took the first message.
    Made { session: String, machine: String },
    /// The machine took the message sent to `session` (`CodeEvent::Sent`).
    Taken(String),
    /// The message sent to `session` came back (`CodeEvent::Unsent`).
    Refused(String),
    /// The session lists were read after every ask. Each entry is one cloud session they list.
    Listed(Vec<Listed>),
    /// `machine` is gone with `sessions`, under every id they had.
    Gone { machine: String, sessions: HashSet<String> },
}

/// A cloud session a list read has: its machine, and every id it goes by.
#[derive(Debug, Clone)]
pub struct Listed {
    pub machine: String,
    pub ids: Vec<String>,
}

/// Where a message to a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// On its way: the machine has not taken it. It may be waking or connecting.
    Sending,
    /// The machine took it. The session's own state shows once a list read has the session.
    Taken,
}

#[derive(Debug, Clone)]
struct Sent {
    machine: String,
    delivery: Delivery,
}

/// The cloud sessions' model. See the module docs.
#[derive(Default)]
pub struct CloudSessions {
    machines: Vec<CloudView>,
    /// By the id the message was sent with.
    sent: HashMap<String, Sent>,
}

impl CloudSessions {
    /// The one way the model changes.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Machines(machines) => {
                self.machines = machines;
                // A message to a machine that failed or went can no longer arrive.
                let machines = &self.machines;
                self.sent.retain(|_, sent| {
                    machines
                        .iter()
                        .find(|machine| machine.id == sent.machine)
                        .is_some_and(can_arrive)
                });
            }
            Event::Sent { session, machine } => {
                let sent = Sent {
                    machine,
                    delivery: Delivery::Sending,
                };
                self.sent.insert(session, sent);
            }
            Event::Made { session, machine } => {
                let sent = Sent {
                    machine,
                    delivery: Delivery::Taken,
                };
                self.sent.insert(session, sent);
            }
            Event::Taken(session) => {
                if let Some(sent) = self.sent.get_mut(&session) {
                    sent.delivery = Delivery::Taken;
                }
            }
            Event::Refused(session) => {
                self.sent.remove(&session);
            }
            Event::Listed(listed) => {
                // A taken message shows in the session's own state once its machine lists it, or once the machine
                // sleeps again. One still on its way keeps the session working.
                let machines = &self.machines;
                self.sent.retain(|session, sent| {
                    let shown = listed
                        .iter()
                        .any(|one| one.machine == sent.machine && one.ids.iter().any(|id| id == session));
                    let asleep = machines
                        .iter()
                        .any(|machine| machine.id == sent.machine && is_asleep(&machine.info));
                    sent.delivery == Delivery::Sending || !(shown || asleep)
                });
            }
            Event::Gone { machine, sessions } => {
                self.machines.retain(|known| known.id != machine);
                self.sent
                    .retain(|session, sent| sent.machine != machine && !sessions.contains(session));
            }
        }
    }

    /// The cloud machines, as last read.
    pub fn machines(&self) -> &[CloudView] {
        &self.machines
    }

    /// Whether a message to `session` is on its way, or taken and not shown in its state yet: it works meanwhile.
    pub fn delivering(&self, session: &str) -> bool {
        self.sent.contains_key(session)
    }

    /// The sessions of [`Self::delivering`], by the id each message was sent with.
    pub fn sent_to(&self) -> impl Iterator<Item = &str> {
        self.sent.keys().map(String::as_str)
    }
}

/// Whether a message sent to `machine` can still arrive: not once its wake failed or the machine is gone.
fn can_arrive(machine: &CloudView) -> bool {
    let failed = machine
        .progress
        .as_ref()
        .is_some_and(|progress| progress.error.is_some())
        || matches!(machine.info.state, CloudState::Failed | CloudState::Gone);
    !failed
}

#[cfg(test)]
#[path = "session_model_tests.rs"]
mod tests;
