//! Where the composer reads the selected session's plan usage, and whether a reading made here is that session's.

use nexus_workbench::event::SessionAgent;

/// The machine the composer reads plans on: the session's machine when its host answers `wb_plans` (its hello names
/// [`nexus_workbench::plans::FEATURE`]). That host reads the sign-in its sessions really use, such as the Claude
/// sign-in a cloud machine got. None reads on this computer: no machine, an older host, a sleeping cloud machine, or
/// a machine the app does not list yet. Such a host never gets `wb_plans`, so it never answers "Unknown command".
pub(crate) fn remote(machine: Option<String>, answers_plans: impl FnOnce(&str) -> bool) -> Option<String> {
    machine.filter(|id| answers_plans(id))
}

/// Whether this computer's plan reading is the plan of a session on another machine, read here because that machine
/// did not answer. `on_server` is a server the app reaches over SSH; any other machine is a cloud machine, listed or
/// not yet.
///
/// A session that reports its account uses the local reading only when the local plan has that account. A server's
/// silent session runs on the server's own login, which this computer cannot read. A cloud session that reports none
/// runs Claude on the sign-in its machine got last. This computer puts its saved Claude sign-in for cloud machines
/// (`Cloud::account`, `claude.connected`) on the machine at each connect. Without one here, the machine keeps the
/// sign-in another device gave it, so it shows no local reading.
pub(crate) fn reading_here_is_ours(
    on_server: bool,
    agent: SessionAgent,
    reported: Option<&str>,
    local: Option<&str>,
    claude_sign_in_here: bool,
) -> bool {
    if reported.is_some_and(|email| !email.trim().is_empty()) {
        return account_matches(reported, local);
    }
    !on_server && agent == SessionAgent::Claude && claude_sign_in_here
}

fn account_matches(reported: Option<&str>, local: Option<&str>) -> bool {
    matches!((reported, local), (Some(a), Some(b)) if !a.trim().is_empty() && a.eq_ignore_ascii_case(b))
}

#[cfg(test)]
#[path = "plan_host_tests.rs"]
mod tests;
