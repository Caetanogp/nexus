//! The attached runs' sessions on the link host's `serve` socket: one computer on the session server, whichever
//! process runs a session (`nexus_link::local`, `serveUp` and `serveDown`).
//!
//! The host sends a run's messages on as its own and learns from them which sessions are the run's. Gateway's messages
//! for those sessions go to that run; `viewers` and a full store go to every run. When a run goes, a session it showed
//! as running shows as interrupted: no one runs it now.

use std::collections::HashMap;
use std::sync::Arc;

use nexus_link::local::{Carried, Hub};
use nexus_link::serve_message::{Down, Up};

/// What the host's `serve` socket knows about the sessions it carries for the attached runs.
pub(super) struct Carriage {
    hub: Arc<Hub>,
    /// The run that sent each session, by its id on the server.
    runs: HashMap<String, u64>,
    /// Each session's list row as its run last sent it.
    rows: HashMap<String, Up>,
}

impl Carriage {
    pub(super) fn new(hub: Arc<Hub>) -> Carriage {
        Carriage {
            hub,
            runs: HashMap::new(),
            rows: HashMap::new(),
        }
    }

    /// What goes up for a run's message: its sessions' rows, events, deletes and controls, and its commands' states.
    /// Its `hello`, replies and pings stay here: the host speaks for the computer.
    pub(super) fn up(&mut self, carried: Carried) -> Vec<Up> {
        match carried {
            Carried::Up { run, message } => self.run_message(run, *message).into_iter().collect(),
            Carried::Detached { run } => self.detached(run),
            // Not the session server's: the host sends it to Gateway itself (`session.rs`).
            Carried::Vouch { .. } => Vec::new(),
        }
    }

    fn run_message(&mut self, run: u64, message: Up) -> Option<Up> {
        match &message {
            Up::Session { session_id, .. } => {
                self.runs.insert(session_id.clone(), run);
                self.rows.insert(session_id.clone(), message.clone());
            }
            Up::Append { session_id, .. } | Up::Control { session_id, .. } => {
                self.runs.insert(session_id.clone(), run);
            }
            Up::Delete { session_id } => {
                self.runs.remove(session_id);
                self.rows.remove(session_id);
            }
            Up::CommandState { .. } => {}
            Up::Hello { .. } | Up::Reply { .. } | Up::Ping { .. } | Up::Pong { .. } | Up::Bye { .. } => return None,
        }
        Some(message)
    }

    /// Run `run` went: its sessions leave its hands, and a running one shows as interrupted.
    fn detached(&mut self, run: u64) -> Vec<Up> {
        let gone: Vec<String> = self
            .runs
            .iter()
            .filter(|(_, owner)| **owner == run)
            .map(|(session, _)| session.clone())
            .collect();
        let mut up = Vec::new();
        for session in gone {
            self.runs.remove(&session);
            if let Some(Up::Session {
                session_id,
                summary,
                status,
                archived,
            }) = self.rows.remove(&session)
                && status == "running"
            {
                up.push(Up::Session {
                    session_id,
                    summary,
                    status: "interrupted".into(),
                    archived,
                });
            }
        }
        up
    }

    /// The run Gateway's `down` is for, when it names a session an attached run holds. `own`: whether the host's own
    /// store holds that session. A session no run has sent yet is the run's that names it among its threads (a
    /// session's first id on the server is its sync id), unless the host holds it.
    pub(super) fn run_for(&self, down: &Down, own: impl Fn(&str) -> bool) -> Option<u64> {
        let session = match down {
            Down::Appended { session_id, .. }
            | Down::Watching { session_id, .. }
            | Down::Command { session_id, .. } => session_id,
            Down::Error {
                session_id: Some(session_id),
                ..
            } => session_id,
            _ => return None,
        };
        if let Some(run) = self.runs.get(session) {
            return Some(*run);
        }
        let run = self.hub.run_of(session)?;
        (!own(session)).then_some(run)
    }

    /// Whether every run gets Gateway's `down` too: it speaks of all sessions.
    pub(super) fn for_all(down: &Down) -> bool {
        match down {
            Down::Viewers { .. } => true,
            Down::Error { code, .. } => code == "session_store_full",
            _ => false,
        }
    }

    pub(super) fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }
}

#[cfg(test)]
mod tests {
    use nexus_link::serve_message::Summary;
    use serde_json::json;

    use super::*;

    fn row(session: &str, status: &str) -> Up {
        Up::Session {
            session_id: session.into(),
            summary: Summary::default(),
            status: status.into(),
            archived: None,
        }
    }

    fn watching(session: &str) -> Down {
        Down::Watching {
            session_id: session.into(),
            viewers: 1,
        }
    }

    #[test]
    fn gateways_messages_for_a_runs_session_go_to_that_run() {
        let mut carriage = Carriage::new(Arc::new(Hub::default()));
        assert_eq!(
            carriage.up(Carried::Up {
                run: 1,
                message: Box::new(row("s1", "running"))
            }),
            vec![row("s1", "running")]
        );
        assert_eq!(
            carriage.up(Carried::Up {
                run: 1,
                message: Box::new(Up::Hello {
                    name: "cli".into(),
                    generation: 1,
                    capabilities: Vec::new(),
                    features: Vec::new(),
                })
            }),
            Vec::new(),
            "the host says its own hello"
        );
        let command = Down::Command {
            id: "c1".into(),
            session_id: "s1".into(),
            action: json!({"kind": "stop"}),
            device: "dev_phone".into(),
            issued_at: json!(0),
            expires_at: json!(null),
        };
        assert_eq!(carriage.run_for(&command, |_| false), Some(1));
        assert_eq!(carriage.run_for(&watching("s1"), |_| false), Some(1));
        assert_eq!(carriage.run_for(&watching("s2"), |_| false), None, "the host's own");
        assert_eq!(carriage.run_for(&Down::Viewers { ready: true }, |_| false), None);
        assert!(Carriage::for_all(&Down::Viewers { ready: true }));
        carriage.up(Carried::Up {
            run: 1,
            message: Box::new(Up::Delete {
                session_id: "s1".into(),
            }),
        });
        assert_eq!(carriage.run_for(&watching("s1"), |_| false), None, "deleted");
    }

    #[test]
    fn a_run_that_goes_leaves_its_running_session_interrupted() {
        let mut carriage = Carriage::new(Arc::new(Hub::default()));
        carriage.up(Carried::Up {
            run: 1,
            message: Box::new(row("s1", "running")),
        });
        carriage.up(Carried::Up {
            run: 1,
            message: Box::new(row("s2", "completed")),
        });
        carriage.up(Carried::Up {
            run: 2,
            message: Box::new(row("s3", "running")),
        });
        assert_eq!(
            carriage.up(Carried::Detached { run: 1 }),
            vec![row("s1", "interrupted")]
        );
        assert_eq!(carriage.run_for(&watching("s1"), |_| false), None);
        assert_eq!(
            carriage.run_for(&watching("s3"), |_| false),
            Some(2),
            "another run's stays"
        );
    }
}
