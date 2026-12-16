//! What Nexus Desktop uses of this computer, apart from what its agents and their tools use.
//!
//! A [`Sampler`] reads every process and sorts each one into a [`Role`]: the app itself, its web
//! processes, the background service, Nexus's own MCP helpers, an agent harness (Claude Code, Codex, ...) or a
//! tool that a harness runs (cargo, rustc, a shell). It ties harnesses and tools to a session by the
//! `NEXUS_SESSION_ID` they inherit. Each [`Snapshot`] sums CPU, memory, disk I/O and page faults per role and
//! session, with the system's memory and pressure (PSI) beside them.
//!
//! The app writes a snapshot every few seconds to a log that rotates ([`recorder`]). After a freeze,
//! `nexus-desktop-gpui resources --log` reads that log back and shows which role grew and which resource ran out.
//! Only Linux has a process table to read today; elsewhere [`Sampler::sample`] returns an error.

pub mod breakdown;
mod classify;
pub mod cli;
pub mod disk;
pub mod history;
mod model;
mod procfs;
pub mod recorder;
pub mod report;
mod sampler;
pub mod tree;

pub use classify::{Facts, classify, find_app};
pub use model::{Category, GroupUsage, ProcSample, ProcUsage, Role, SessionInfo, Snapshot, SystemUsage};
pub use sampler::Sampler;
