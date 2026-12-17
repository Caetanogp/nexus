//! One test binary for the crate, so it links once: a new test file needs its `mod` line below.
//!
//! Run it with `cargo nextest run`, as CI does: each test gets a process of its own. Under `cargo test` they share one,
//! and a few fail on caches the crate keeps for the life of the process.

mod agent_context;
mod agent_switch;
mod antigravity_app_tools;
mod antigravity_session;
mod api;
#[cfg(unix)]
mod checkpoint_revert;
mod claude_session;
mod claude_trust;
mod claude_wake;
mod cli_control;
mod code_control;
mod codex_session;
#[cfg(unix)]
mod device_link;
#[cfg(feature = "grok")]
mod grok_session;
mod linked;
mod linked_agents;
mod linked_caller_trust;
mod linked_changes;
mod linked_cross_project;
mod linked_cross_project_edges;
mod linked_cross_project_hops;
mod linked_halts;
mod linked_handoff;
mod linked_inbox;
mod linked_inbox_child;
mod linked_inbox_notes;
mod linked_inbox_send_token;
mod linked_inbox_tools;
mod linked_interrupt;
mod linked_list_projects;
mod linked_merge;
#[cfg(unix)]
mod linked_merged;
mod linked_message_interrupt;
mod linked_messages;
mod linked_multi_repo;
mod linked_outbox;
mod linked_person;
mod linked_reports;
mod linked_results;
mod linked_review_children;
mod linked_safety;
mod linked_shown;
mod linked_steer;
mod linked_unlimited;
#[cfg(unix)]
mod linked_watch_results;
mod local_children;
mod message_rewind;
mod move_to_worktree;
#[cfg(unix)]
mod nexus_runtime;
mod nexus_session;
#[cfg(unix)]
mod offline_acp;
#[cfg(feature = "opencode")]
mod opencode_session;
mod orchestra;
mod orchestra_review;
mod plan_no_reading;
mod project_place;
#[cfg(unix)]
mod pull_request_link;
mod restart_resume_children;
mod schedules;
mod session_id;
mod session_name;
mod setup_script;
mod shared_memory;
mod support;
mod terminal;
#[cfg(unix)]
mod terminal_leftovers;
mod terminal_routing;
#[cfg(unix)]
mod terminal_watch_budget;
#[cfg(unix)]
mod terminal_watch_delivery;
#[cfg(unix)]
mod terminal_watch_gating;
#[cfg(unix)]
mod terminal_watch_restart;
#[cfg(unix)]
mod terminal_watch_silence;
#[cfg(unix)]
mod worktree_cleanup;

/// `autotests` is off, so cargo never reports a file that has no `mod` line: its tests would just not run.
#[test]
fn every_test_file_is_declared() {
    let declared = include_str!("it.rs");
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    for entry in std::fs::read_dir(tests).expect("read tests/") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let name = path.file_stem().expect("file name").to_string_lossy().into_owned();
        let line = format!("mod {name};");
        assert!(
            name == "it" || declared.lines().any(|l| l == line),
            "add `{line}` to tests/it.rs"
        );
    }
}
