//! Nexus Desktop's Code sessions: the store, runs on this computer, SSH servers, cloud machines, the agents' socket,
//! the background service and the pull request watch. The app keeps the old `crate::code_run` (and other) paths
//! through re-exports in `main.rs`.

// Tests start git, sshd and stand-in agents with `Command::new`, as the app's tests do (`apps/desktop/src/main.rs`).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod answer_links;
pub mod app_socket;
pub mod cloud;
pub mod code;
pub mod code_folds;
pub mod code_media;
pub mod code_run;
pub mod editor_choice;
pub mod held_back;
pub mod machine_source;
pub mod machines;
pub mod now_line;
pub mod outgoing;
pub mod outside;
pub mod pr_watch;
pub mod project_commands;
pub mod project_host;
pub mod pull_badge;
pub mod pull_page;
pub mod queue_hold;
pub mod repo_groups;
mod result_revisions;
pub mod runs;
pub mod send_once;
pub mod service;
pub mod session_key;
pub mod session_model;
pub mod transcript_reading;
pub mod transcript_sync;

// The app's names for the base and feature crates, so the moved code keeps its paths.
use nexus_desktop_agents as agents;
#[allow(unused_imports)]
use nexus_desktop_gateway as gateway;
use nexus_desktop_gateway::backend;
use nexus_desktop_keep_awake as keep_awake;
use nexus_desktop_models as models;
use nexus_desktop_services as services;
use nexus_desktop_setup as setup;
use nexus_desktop_ui as ui;
#[allow(unused_imports)]
use nexus_desktop_web as web;
#[rustfmt::skip]
#[allow(unused_imports)]
use services::{app_id, artifact_refs, attachments, canon_keys, canon_preview, catalog, channel, computer_name, connectivity, connector_gap, crash, desktop_settings, dictation, docs, feedback, http, keychain, launch, layout_dump, library, links, live_fields, local_providers_opt_in, local_store, logging, managed, mcp, measure, microphones, model, notify, outbox, owner, paths, redact, revoked, settings, single_instance, sounds, stream, ui_thread, update_recovery, updates, vault_device, wakeups, watchdog};
use code_run::secret_request;
#[allow(unused_imports)]
use models::{agent, inbox, plan_book, project_create, project_import, project_store, projects_mode};
#[allow(unused_imports)]
use setup::{github_cli, limit_stop, pay_notice};
#[allow(unused_imports)]
use ui::{machine_view, palette, tokens};
