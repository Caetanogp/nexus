//! Desktop's sync of a project's shared memory with Gateway: one account's cache of one project
//! ([`nexus_agent_memory::project::ProjectCache`]), kept up with Gateway's snapshot and change feed, and its outbox
//! sent.
//!
//! A pass ([`sync_once`]) reads the project's memory state, then the notes, then sends the queued edits. It runs when
//! a project opens, on each reconnect, on Gateway's wake signal ([`events`]) and on a slow timer ([`engine`]). The
//! wake signal is a hint only: the pulls on open and reconnect are what keep the cache right.
//!
//! The pass talks to Gateway through [`Gateway`], so tests drive it against a fake.

mod cleanup;
mod client;
pub mod engine;
pub mod events;
mod gate;
pub mod linked;
mod pass;
mod removal;
mod send;

use futures::future::BoxFuture;
use serde_json::Value;

pub use pass::{Removal, Status, confirm_removed, sync_once};

/// The verbs the memory routes take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Get,
    Post,
    Put,
    Delete,
}

/// One call: the route, its extra headers and its JSON body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub verb: Verb,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

/// Gateway's answer: its status, headers and JSON body (Null when empty or not JSON).
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// How the pass reaches Gateway. An `Err` is a transport failure (no answer): the pass tries again later.
pub trait Gateway: Send + Sync {
    fn call(&self, call: Call) -> BoxFuture<'_, Result<Reply, String>>;
}

#[cfg(test)]
mod fake_gateway;
#[cfg(test)]
#[path = "pass_tests.rs"]
mod pass_tests;
