//! What an agent run left behind, found by its mark, and the ties that end a run with its owner.
//!
//! A harness (Claude Code, Codex, OpenCode) starts MCP servers and shells. Some of them leave the harness's process
//! group (Codex gives each MCP server a group of its own, OpenCode a session of its own), so a signal to the group
//! misses them, and they outlive the run. Every process inherits its parent's environment, though: the app puts a
//! mark there when it starts the harness (`NEXUS_RUN=<id>`), and [`with_env`] finds each process that still carries it.
//!
//! - Linux reads `/proc/<pid>/environ`.
//! - macOS reads `sysctl(KERN_PROCARGS2)`, which holds the arguments and then the environment.
//! - Windows has no such reader: a [`Job`] Object holds the run's tree there instead.
//!
//! The environment read is the one a process started with. A process that drops the mark (`env -u`, `env -i`)
//! escapes; that is the documented way out.
//!
//! [`parent`] walks a process's ancestors.
//!
//! [`start_time`] tells a living owner from a dead one whose pid was reused. On Linux, [`term_on_parent_death`] makes
//! a harness get SIGTERM when its owner ends, a crash included.

mod environ;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(test, target_os = "macos"))]
mod macos_parse;
mod parent;
#[cfg(windows)]
pub mod restricted;
mod start_time;
#[cfg(windows)]
mod windows;

pub use environ::{env_value, has_env, with_env};
#[cfg(target_os = "linux")]
pub use linux::{close_inherited_on_exec, not_dumpable, term_on_parent_death};
#[cfg(target_os = "macos")]
pub use macos::close_inherited_on_exec;
pub use parent::parent;
pub use start_time::start_time;
#[cfg(windows)]
pub use windows::Job;
