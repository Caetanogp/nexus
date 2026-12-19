//! Which calls are the person using a machine, and which only read in the background. The desktop app and a cloud
//! machine's host share these lists:
//!
//! - The app does not wake a sleeping cloud machine for a [`NO_WAKE`] or [`READS`] call: it answers "asleep" instead
//!   ([`wakes`]). Only acting on a session (sending a message, starting one, git, a terminal) wakes it.
//! - The host does not count a [`background`] call as the person interacting (`interactedAt`), so the sidebar and the
//!   relay's own reads do not keep a machine awake.

/// Calls that only read what the Code screen shows in the background (the sidebar, the new-session sheet): they get
/// "asleep" from a sleeping machine instead of waking it. Anything else (opening or starting a session, sending,
/// git) is the person using the machine, and wakes it first.
pub const NO_WAKE: [&str; 15] = [
    "wb_overview",
    // A side chat's read of its own and its parent's summaries, every two seconds while it shows.
    "wb_threads",
    // The Keep awake page's look at a cloud machine's hold: a sleeping machine holds nothing.
    "host_keep_awake",
    // The pull request watch's look at the branches a session pushed: it runs at every watch read.
    "wb_pushed_branches",
    // The Resources page's "stops in" line, read while it is open.
    "wb_idle_holds",
    "wb_agent_models",
    "wb_schedules",
    "wb_pull_requests",
    "wb_session_start_preference",
    "wb_session_start_place",
    "wb_project_clone_progress",
    "wb_cloud_setup",
    "wb_mention_prs",
    "wb_connection",
    "wb_plans",
];

/// Reads the person makes by opening a session to look at it: its log and what its side panes show. They do not wake
/// a sleeping machine either: people often open a session only to read it, so "anything else" above means a call in
/// neither list ([`wakes`]). Unlike [`NO_WAKE`], they still count as the person using an awake machine (all but the
/// log's catch-up, `wb_thread_events`).
pub const READS: [&str; 23] = [
    // A transcript's trust notice and the project menu read these by themselves.
    nexus_workbench::code_skills::CALL,
    "wb_project_claude_trust",
    "wb_project_memory_sharing",
    "wb_project_setup",
    // The title's "Controlled from" tag.
    "wb_control_recent",
    "wb_file_search",
    "wb_thread_page",
    nexus_workbench::session_results::snapshot::CALL,
    "wb_thread_events",
    "wb_thread_stream",
    "wb_git_state",
    "wb_changed_turns",
    "wb_changes",
    "wb_turn_files",
    "wb_diff",
    "wb_diff_targets",
    "wb_worktrees",
    "wb_task_output",
    "wb_files",
    "wb_file_read",
    "wb_file_preview",
    "wb_file_media",
    "wb_project_scripts",
];

/// Whether `call` wakes a sleeping cloud machine: anything but a [`NO_WAKE`] or [`READS`] read, or a call of the
/// person's shells ([`nexus_workbench::shell_pty::CALLS`]). A terminal tab opens a shell as it shows, and showing a tab
/// must not start a machine; a sleeping machine's own shells are gone anyway.
pub fn wakes(call: &str) -> bool {
    !NO_WAKE.contains(&call) && !READS.contains(&call) && !nexus_workbench::shell_pty::CALLS.contains(&call)
}

/// The shared terminal's reads (`host_terminal`'s `op`): a Commands pane polls them while it is on screen.
pub const TERMINAL_READS: [&str; 3] = ["list", "read", "submissions"];

/// New terminal in a Commands pane (`host_terminal`'s `op`).
const TERMINAL_SHELL: &str = "stage_shell";

/// Whether a `host_terminal` action `op` wakes a sleeping cloud machine: the person's actions on a command (Run,
/// Decline, input, stop) do. The pane's polls ([`TERMINAL_READS`]) and New terminal do not.
pub fn terminal_wakes(op: &str) -> bool {
    !TERMINAL_READS.contains(&op) && op != TERMINAL_SHELL
}

/// Whether `call` is a read the app makes by itself, not the person using the machine: the [`NO_WAKE`] calls, the
/// host's own calls (`host_status`, which the relay reads on every connect), the relay's catch-up
/// (`wb_thread_events`), and a shell's reads, resizes and close. Every other call counts as interaction, terminal
/// input too, and opening a shell.
pub fn background(call: &str) -> bool {
    NO_WAKE.contains(&call)
        || call.starts_with("host_")
        || call == "wb_thread_events"
        || call == "wb_thread_stream"
        || nexus_workbench::shell_pty::QUIET.contains(&call)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_a_session_does_not_wake_its_machine_but_acting_does() {
        for call in NO_WAKE.iter().chain(&READS) {
            assert!(!wakes(call), "{call}");
        }
        for call in [
            "wb_send",
            "wb_send_files",
            "wb_thread_create",
            "wb_approve",
            "wb_commit",
            "term_write",
        ] {
            assert!(wakes(call), "{call}");
        }
        // Reading a session on an awake machine still keeps it awake.
        assert!(!background("wb_thread_page"));
    }

    #[test]
    fn opening_a_session_on_a_sleeping_machine_wakes_it_by_no_read() {
        // Everything an open session loads: its log, side panes and the project's commands (`wb_project_scripts`,
        // read by the top bar and the shortcuts sheet).
        for call in [
            "wb_thread_page",
            "wb_thread_events",
            "wb_git_state",
            "wb_changes",
            "wb_files",
            "wb_project_scripts",
            "wb_project_claude_trust",
            "wb_control_recent",
        ] {
            assert!(READS.contains(&call), "{call}");
            assert!(!wakes(call), "{call}");
        }
        // The composer's plan usage poll is the app's own read: it never wakes, and it is not interaction.
        assert!(!wakes("wb_plans"));
        assert!(background("wb_plans"));
        // So is a side chat's read of the sessions' summaries: an open side chat must not keep its machine awake.
        assert!(!wakes("wb_threads"));
        assert!(background("wb_threads"));
        // So is the pull request watch's look at the branches a session pushed.
        assert!(!wakes("wb_pushed_branches"));
        assert!(background("wb_pushed_branches"));
        // Saving commands, and opening or updating the pull request (commit, push), are acting.
        assert!(wakes("wb_project_scripts_set"));
        assert!(wakes("wb_pull_request"));
        assert!(wakes("wb_project_claude_trust_set"));
    }

    #[test]
    fn only_the_apps_own_reads_are_background() {
        for call in NO_WAKE {
            assert!(background(call), "{call}");
        }
        assert!(background("host_status"));
        assert!(background("wb_thread_events"));
        assert!(background("wb_thread_stream"));
        assert!(!wakes("wb_thread_stream"));
        for call in [
            "wb_send",
            "wb_thread_page",
            "wb_approve",
            "wb_git_state",
            "wb_commit",
            "term_write",
        ] {
            assert!(!background(call), "{call}");
        }
    }

    /// A Commands pane on screen polls its list and output, and its New terminal only opens a shell: that wakes no
    /// machine. Acting on a command does.
    #[test]
    fn a_commands_panes_polls_and_new_terminal_do_not_wake_and_its_actions_do() {
        for op in TERMINAL_READS.into_iter().chain(["stage_shell"]) {
            assert!(!terminal_wakes(op), "{op}");
        }
        for op in ["request_user", "run", "decline", "input", "stop", "interrupt"] {
            assert!(terminal_wakes(op), "{op}");
        }
    }

    /// A shell on screen polls its output: that keeps no machine awake. Typing, or opening one, is the person using
    /// an awake machine. None of it starts a sleeping one: a terminal tab opens its shell as it shows.
    #[test]
    fn a_shells_reads_are_background_and_its_input_is_not() {
        use nexus_workbench::shell_pty::{CLOSE, INPUT, OPEN, READ, RESIZE};
        for call in [READ, RESIZE, CLOSE] {
            assert!(background(call), "{call}");
            assert!(!wakes(call), "{call}");
        }
        for call in [INPUT, OPEN] {
            assert!(!background(call), "{call}");
            assert!(!wakes(call), "{call}");
        }
    }
}
