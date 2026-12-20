//! The Nexus API's client core: everything a native client needs to talk to Nexus Gateway, and nothing about how it
//! shows it. The `nexus` CLI (`nexus-cli`) and Nexus Desktop (`desktop-gpui`) use it. The public API stays plain:
//! owned values, `serde_json::Value` bodies passed through as Gateway sends them, no printing, no terminal, no global
//! state besides the TLS provider.
//!
//! - [`Client`]: async (reqwest on tokio), one connection pool kept warm, HTTP/2 where the server offers it; raw
//!   exchanges for a bridge ([`Client::exchange`], [`Client::stream`]) and typed JSON calls.
//! - [`blocking::Client`] (feature `blocking`): the same calls, synchronous, for the CLI.
//! - [`sse`]: the server-sent events decoder and the chat stream's outcome, shared by both.
//! - [`device`]: the device-code sign-in (`nexus auth login`): start, poll, and what each answer means.
//! - [`config`]: the config file (`~/.nexus/factory/config.json`), the managed config (enterprise presets) and links.
//! - [`agent_entries`]: the coding agents, one entry each ([`agent_entries::Agent`]).
//! - [`agents`], [`agent_setup`]: how `nexus claude` / `nexus codex` launch on each route, and what each route needs.
//! - [`billing`]: Gateway's billing routes (balance, receipts, Stripe's pages), each path named once, with typed small
//!   answers.
//! - [`bot_sessions`]: Gateway's bot-mode session routes: the chat with a bot, its @-mention and its run cards.
//! - [`bots`]: Gateway's bot routes (the list, one bot, pause and resume, runs, memory, a new bot), each path named
//!   once, with typed answers.
//! - [`commit_trailer`]: the git hook that marks a commit made in a Nexus session with a `Co-authored-by` trailer.
//! - [`connectors`]: Gateway's connector routes (catalogue, accounts, organization rules), each path named once, with
//!   typed answers.
//! - [`team`]: Gateway's team routes (presence, team-visible sessions, the organization's settings), each path named
//!   once, with typed answers.
//! - [`devices`], [`agent_routes`], [`org_teams`], [`policies`], [`providers`], [`notifications`]: Gateway's device,
//!   coding agent, organization team, policy, model provider and notification routes, each path named once.
//! - [`account`], [`spend`], [`audit`], [`models`], [`github`], [`design_systems`]: Gateway's account and organization,
//!   spend and usage, audit log, model catalogue, GitHub and design system routes, each path named once.
//! - [`ops`]: typed Gateway operations the CLI and the MCP server share, each checked against the contract.
//! - [`chat`], [`library`], [`skills`], [`diagnostics`], [`guest`]: Gateway's chat, Library (artifacts and pages), skill,
//!   diagnostics and guest chat routes, each path named once.
//! - [`staff`]: whether the person signed in is one of Nexus's own people.
//! - [`auto_route`]: Gateway's auto pick for a coding agent's session before it starts.
//! - [`base`]: client-safe copies of Gateway's shared helpers (the CLI's version order, chat image limits).
//! - [`machine_key`]: a cloud machine's own Nexus sign-in, for `nexus mcp` there.
//! - [`session_share`]: a coding-session snapshot cut to Gateway's limits.
//! - [`qr`]: a QR code in a terminal.
//! - [`runner`]: the machine runner of "bring your own cloud": its messages with Gateway (always built) and, with the
//!   `runner` feature, the engine that runs a dispatch script for each job.
//! - [`url`]: paths and query strings encoded as the browser encodes them.
//! - [`local_agents`]: the coding agents on this machine (installed? signed in to the person's plan?), for
//!   `nexus agents` and Nexus for desktop.
//! - [`local_sessions`]: the agents' own conversations on this machine (Claude Code's transcripts, Codex's rollouts),
//!   with the command that resumes each, for Nexus for desktop.
//! - [`error`]: Gateway's errors and transport failures.
//! - [`fence`]: a runner's hold on a native session: the take, the renewals, and the fencing token on connector changes.
//! - [`e2e`]: end-to-end encryption of synced sessions: device keys, per-thread content keys, sealed events.
//! - `mcp` and `mcp_ask` (feature `mcp`): the Nexus MCP server's tools and protocol, for `nexus mcp` and Nexus Desktop.

pub mod account;
pub mod agent_entries;
pub mod agent_instructions;
pub mod agent_routes;
pub mod agent_setup;
pub mod agents;
pub mod audit;
pub mod auto_route;
pub mod base;
pub mod billing;
pub mod bot_admin;
pub mod bot_memory;
pub mod bot_sessions;
pub mod bot_triggers;
pub mod bot_work;
pub mod bots;
pub mod chat;
pub mod client_notices;
pub mod codes;
pub mod commit_trailer;
pub mod computers;
pub mod config;
pub mod connector_reads;
pub mod connectors;
pub mod countries;
pub mod design_systems;
pub mod device;
pub mod devices;
pub mod diagnostics;
pub mod e2e;
pub mod error;
mod etag;
pub mod fence;
pub mod github;
pub mod guest;
pub mod invite_seats;
mod lenient;
pub mod library;
pub use nexus_local_agents as local_agents;
pub mod local_sessions;
pub mod machine_key;
pub mod models;
pub mod notifications;
pub mod ops;
pub mod org_teams;
pub mod page_comments;
pub mod policies;
pub mod profile;
pub mod project_memory;
pub mod projects;
pub mod providers;
pub mod qr;
mod rate_limit;
pub mod runner;
pub mod session_share;
pub mod sessions;
mod shared_read;
pub mod skills;
pub mod spend;
pub mod sse;
pub mod staff;
pub mod team;
pub mod url;

mod client;
pub use client::{Answer, Client, ClientOptions, Exchange, Method, Observer, StatusCode};

#[cfg(feature = "blocking")]
pub mod blocking;
#[cfg(feature = "mcp")]
pub mod mcp;
#[cfg(feature = "mcp")]
pub mod mcp_ask;
pub mod mcp_catalog;
#[cfg(feature = "mcp")]
pub mod mcp_docs;

pub use error::{CoreError, Error, Result, Transport};
pub use sse::ChatOutcome;

/// `x-nexus-cli-version`: a CLI says which version it is, and Gateway answers 426 `cli_too_old` below its
/// minimum. Only the CLI sends it; other clients identify themselves with [`CLIENT_HEADER`] alone.
pub const CLI_VERSION_HEADER: &str = "x-nexus-cli-version";
/// `x-nexus-client: <surface>/<version>` (`cli/0.5.0+abc1234`, `desktop/0.5.0+abc1234`): the audit log's surface.
pub const CLIENT_HEADER: &str = "x-nexus-client";

/// The crypto provider rustls uses (aws-lc-rs, with the hybrid post-quantum key exchange offered first), installed once
/// per process. reqwest panics building
/// a client without one, so every client constructor calls this first.
pub fn install_tls() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

#[cfg(test)]
mod tls_tests;
