//! Gateway, config and OS integrations: what the app talks to. No views live here.

// Moved from the app as they were, under the shared crates' stricter clippy (`-D warnings` in the crates job). The
// style lints below are the app's, left for follow-ups so this move stays a move. The files that start processes with
// `std::process::Command::new` allow it at their top, for the same reason.
#![allow(
    clippy::redundant_closure,
    clippy::field_reassign_with_default,
    clippy::new_without_default,
    clippy::collapsible_if,
    clippy::items_after_test_module,
    clippy::needless_return
)]

pub mod agent_sandbox;
pub mod app_id;
pub mod artifact_refs;
pub mod attachments;
pub mod auto_preview;
pub mod browser_calls;
pub mod canon_keys;
pub mod canon_preview;
pub mod catalog;
pub mod channel;
pub mod client_notices;
pub mod clock;
pub mod computer_name;
pub mod config;
pub mod connectivity;
pub mod connector_gap;
pub mod contacts;
pub mod crash;
pub mod desktop_settings;
pub mod dictation;
pub mod docs;
pub mod feedback;
pub mod frame_prefetch;
pub mod gateway_call;
pub mod gateway_identity;
#[cfg(any(test, feature = "test-support"))]
pub mod guest;
pub mod http;
pub mod idle;
pub mod keychain;
pub mod launch;
pub mod layout_dump;
// Debug builds only: a release build has no driver socket at all.
#[cfg(debug_assertions)]
pub mod debug_driver;
pub mod library;
pub mod links;
pub mod live_fields;
pub mod local_acp;
pub mod local_providers_opt_in;
pub mod local_store;
pub mod logging;
pub mod managed;
pub mod mcp;
pub mod mcp_setup;
pub mod measure;
pub mod microphone_access;
pub mod microphones;
pub mod model;
pub mod notify;
pub mod org_rename;
pub mod outbox;
pub mod owner;
pub mod paths;
pub mod phone_presence;
pub mod prefs;
pub mod put_back;
pub mod redact;
pub mod resources;
pub mod revoked;
pub mod runtime;
pub mod server_notice;
pub mod settings;
pub mod single_instance;
pub mod sounds;
#[cfg(unix)]
pub mod stdio;
pub mod stream;
pub mod text_paste;
pub mod theme_prefs;
pub mod touch_id;
pub mod ui_saved;
pub mod ui_thread;
pub mod update_recovery;
pub mod updates;
pub mod vault_device;
pub mod wakeups;
pub mod warm_cache;
pub mod watchdog;
pub mod will_sleep;
