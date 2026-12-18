//! One model of this window's cloud sessions: their machines, the machines seen asleep, and the messages the person
//! sent them that have not shown in their own state yet (`outgoing.rs`), each by its message id.
//!
//! Every source of change feeds it one [`Event`] through [`CloudSessions::apply`]: the machines read again, a send,
//! the machine's answer, a list read, a machine gone. Views only read it. Before, each source changed flags on the
//! window and called its own subset of the passes that reconciled them, so a source that missed one left a session
//! working forever.

use std::collections::HashSet;

use crate::cloud::CloudState;
use crate::cloud::words::is_asleep;
use crate::machines::CloudView;
use crate::outgoing::{Delivery, Message, Outgoing, Place};
use nexus_remote::machine::Status;

/// What happened to the cloud sessions.
#[derive(Debug, Clone)]
pub enum Event {
    /// The machines were read again.
    Machines(Vec<CloudView>),
    /// The person sent a message. The session works from now on: a sleeping machine wakes first.
    Sent(Sent),
    /// A start in this window made `session` on `machine`, and its machine took the first message.
    Made { session: String, machine: String },
    /// The machine took the message with this id (`CodeEvent::Sent`).
    Taken(String),
    /// The message with this id came back (`CodeEvent::Unsent`).
    Refused(String),
    /// The session lists were read after every ask. Each entry is one cloud session they list.
    Listed(Vec<Listed>),
    /// `machine` is gone with `sessions`, under every id they had.
    Gone { machine: String, sessions: HashSet<String> },
    /// Gateway's session rows were read again (`GatewayTree`). The model keeps none of them, but they can name a
    /// session's own id (`session_key.rs`), so what reads the model follows.
    GatewayRows,
}

/// What an event changed that the window acts on.
#[derive(Debug, Default)]
pub struct Applied {
    /// The machines that answered again after they were seen asleep: their sessions' tabs read them again.
    pub woke: Vec<String>,
}

/// A message the person sent to a cloud session.
#[derive(Debug, Clone)]
pub struct Sent {
    /// The id its sends carry ([`crate::send_once::new_id`]).
    pub id: String,
    /// The id the message went to.
    pub session: String,
    /// The cloud machine the session runs on.
    pub machine: String,
    pub text: String,
    /// The log's last message when it went out ([`crate::outgoing::last_logged`]).
    pub after: Option<i64>,
    /// Where it shows until the log has it ([`Outgoing::place_for`]).
    pub place: Place,
}

/// A cloud session a list read has: its machine, and every id it goes by.
#[derive(Debug, Clone)]
pub struct Listed {
    pub machine: String,
    pub ids: Vec<String>,
}

/// The cloud sessions' model. See the module docs.
#[derive(Default)]
pub struct CloudSessions {
    machines: Vec<CloudView>,
    outgoing: Outgoing,
    /// The machines seen asleep that have not answered since.
    slept: HashSet<String>,
}

impl CloudSessions {
    /// The one way the model changes.
    pub fn apply(&mut self, event: Event) -> Applied {
        let mut applied = Applied::default();
        match event {
            Event::Machines(machines) => {
                for machine in &machines {
                    if is_asleep(&machine.info) {
                        self.slept.insert(machine.id.clone());
                    } else if matches!(machine.status, Status::Connected { .. }) && self.slept.remove(&machine.id) {
                        applied.woke.push(machine.id.clone());
                    }
                }
                self.slept.retain(|id| machines.iter().any(|machine| machine.id == *id));
                self.machines = machines;
                // A message to a machine that failed or went can no longer arrive.
                let machines = &self.machines;
                self.outgoing.retain(|message| {
                    machines
                        .iter()
                        .find(|machine| machine.id == message.machine)
                        .is_some_and(can_arrive)
                });
            }
            Event::Sent(sent) => self.outgoing.push(Message {
                id: sent.id,
                session: sent.session,
                machine: sent.machine,
                text: sent.text,
                after: sent.after,
                place: sent.place,
                delivery: Delivery::Sending,
            }),
            // The first message went with the start, so no answer names it: it is taken already.
            Event::Made { session, machine } => self.outgoing.push(Message {
                id: format!("made {session}"),
                session,
                machine,
                text: String::new(),
                after: None,
                place: Place::Transcript,
                delivery: Delivery::Taken,
            }),
            Event::Taken(id) => self.outgoing.taken(&id),
            Event::Refused(id) => self.outgoing.retain(|message| message.id != id),
            Event::Listed(listed) => {
                // A taken message shows in the session's own state once its machine lists it, or once the machine
                // sleeps again. One still on its way keeps the session working.
                let machines = &self.machines;
                self.outgoing.retain(|message| {
                    let shown = listed
                        .iter()
                        .any(|one| one.machine == message.machine && one.ids.iter().any(|id| *id == message.session));
                    let asleep = machines
                        .iter()
                        .any(|machine| machine.id == message.machine && is_asleep(&machine.info));
                    message.delivery == Delivery::Sending || !(shown || asleep)
                });
            }
            Event::Gone { machine, sessions } => {
                self.machines.retain(|known| known.id != machine);
                self.slept.remove(&machine);
                self.outgoing
                    .retain(|message| message.machine != machine && !sessions.contains(&message.session));
            }
            Event::GatewayRows => {}
        }
        applied
    }

    /// The cloud machines, as last read.
    pub fn machines(&self) -> &[CloudView] {
        &self.machines
    }

    /// The messages sent to the sessions that their state does not show yet.
    pub fn outgoing(&self) -> &Outgoing {
        &self.outgoing
    }

    /// Whether a message to `session` is on its way, or taken and not shown in its state yet: it works meanwhile.
    pub fn delivering(&self, session: &str) -> bool {
        self.outgoing.delivering(session)
    }

    /// The sessions of [`Self::delivering`], by the id each message was sent with.
    pub fn sent_to(&self) -> impl Iterator<Item = &str> {
        self.outgoing.sessions()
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
