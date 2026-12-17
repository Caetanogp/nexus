//! Where the composer reads the selected machine's plan usage.

use nexus_workbench::event::SessionAgent;

pub(crate) fn remote(machine: Option<String>, is_cloud: impl FnOnce(&str) -> bool) -> Option<String> {
    // Cloud receives the device's plan sign-in. Its workbench does not implement wb_plans.
    machine.filter(|id| !is_cloud(id))
}

/// Whether this computer's plan reading is a cloud session's own.
///
/// A session that reports its account uses the local reading only when the local plan has that account. A session
/// that reports none runs Claude on the sign-in its machine got last. This computer puts its saved Claude sign-in for
/// cloud machines (`Cloud::account`, `claude.connected`) on the machine at each connect. Without one here, the machine
/// keeps the sign-in another device gave it, so it shows no local reading.
pub(crate) fn cloud_reading_is_ours(
    agent: SessionAgent,
    reported: Option<&str>,
    local: Option<&str>,
    claude_sign_in_here: bool,
) -> bool {
    if reported.is_some_and(|email| !email.trim().is_empty()) {
        return account_matches(reported, local);
    }
    agent == SessionAgent::Claude && claude_sign_in_here
}

fn account_matches(reported: Option<&str>, local: Option<&str>) -> bool {
    matches!((reported, local), (Some(a), Some(b)) if !a.trim().is_empty() && a.eq_ignore_ascii_case(b))
}

#[cfg(test)]
mod tests {
    use super::{SessionAgent, account_matches, cloud_reading_is_ours, remote};

    #[test]
    fn a_cloud_session_that_reports_its_account_needs_the_local_plans() {
        let ours = Some("a@example.org");
        for here in [true, false] {
            assert!(cloud_reading_is_ours(
                SessionAgent::Claude,
                ours,
                Some("A@example.org"),
                here
            ));
            assert!(
                !cloud_reading_is_ours(SessionAgent::Claude, ours, Some("b@example.org"), here),
                "another account, whatever sign-in this computer gave"
            );
            assert!(!cloud_reading_is_ours(SessionAgent::Claude, ours, None, here));
        }
    }

    #[test]
    fn a_silent_cloud_session_reads_here_only_on_this_computers_claude_sign_in() {
        let local = Some("a@example.org");
        assert!(cloud_reading_is_ours(SessionAgent::Claude, None, local, true));
        assert!(cloud_reading_is_ours(SessionAgent::Claude, Some(" "), local, true));
        assert!(cloud_reading_is_ours(SessionAgent::Claude, None, None, true));
        // Another device's machine: this computer saved no Claude sign-in, so the machine kept that device's.
        assert!(!cloud_reading_is_ours(SessionAgent::Claude, None, local, false));
        // The sign-in this computer gives cloud machines is Claude's only.
        assert!(!cloud_reading_is_ours(SessionAgent::Codex, None, local, true));
    }

    #[test]
    fn cloud_usage_requires_a_matching_account() {
        let account = Some("a@example.org");
        assert!(account_matches(account, Some("A@example.org")));
        assert!(!account_matches(account, Some("b@example.org")));
        assert!(!account_matches(None, account));
        assert!(!account_matches(account, None));
        assert!(!account_matches(Some(""), Some("")));
    }

    #[test]
    fn cloud_does_not_send_wb_plans_to_the_session_host() {
        assert_eq!(remote(Some("cloud-a".into()), |id| id == "cloud-a"), None);
    }

    #[test]
    fn ssh_keeps_its_own_plan_reader() {
        assert_eq!(remote(Some("ssh-a".into()), |_| false).as_deref(), Some("ssh-a"));
    }

    #[test]
    fn local_needs_no_machine_lookup() {
        assert_eq!(remote(None, |_| unreachable!()), None);
    }
}
