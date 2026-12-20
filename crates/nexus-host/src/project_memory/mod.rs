//! A cloud machine's shared project memory, read and written at Gateway with the machine's own token. Only for a
//! machine made for a project whose memory Gateway has on; otherwise the notes' copy and the queue
//! (`crate::memory_queue`) answer, as before.
//!
//! - [`route`]: what Gateway's answers mean for the path a call takes.
//! - [`request`]: a write as one Gateway request, from its arguments alone.
//! - [`operations`]: the record that makes a retry send the same request.
//! - [`ports`]: what this module needs from Gateway and from the machine's cache.
//! - [`sync`]: one pull of the project's notes into the cache.
//! - [`cache`]: the shared cache behind [`ports::Cache`].
//! - [`write`]: a write sent at once, acknowledged only after Gateway commits it.
//! - [`service`]: the path each call takes, and the lock and bound around it.
//! - [`http`]: Gateway's routes behind [`ports::Gateway`], with the machine's own key.
//! - [`answers`]: what the tools answer.

pub(crate) mod answers;
pub(crate) mod cache;
#[cfg(test)]
pub(crate) mod fakes;
pub(crate) mod http;
pub(crate) mod operations;
pub(crate) mod ports;
pub(crate) mod request;
pub(crate) mod route;
pub(crate) mod service;
pub(crate) mod sync;
pub(crate) mod write;
