//! Where the composer reads the selected machine's plan usage.

pub(crate) fn remote(machine: Option<String>, is_cloud: impl FnOnce(&str) -> bool) -> Option<String> {
    // Cloud receives the device's plan sign-in. Its workbench does not implement wb_plans.
    machine.filter(|id| !is_cloud(id))
}

/// Another device may have provisioned the cloud machine. Only use a local reading for a known account.
pub(crate) fn cloud_account_matches(reported: Option<&str>, local: Option<&str>) -> bool {
    matches!((reported, local), (Some(a), Some(b)) if !a.trim().is_empty() && a.eq_ignore_ascii_case(b))
}

#[cfg(test)]
mod tests {
    use super::{cloud_account_matches, remote};

    #[test]
    fn cloud_usage_requires_a_matching_account() {
        let account = Some("a@example.org");
        assert!(cloud_account_matches(account, Some("A@example.org")));
        assert!(!cloud_account_matches(account, Some("b@example.org")));
        assert!(!cloud_account_matches(None, account));
        assert!(!cloud_account_matches(account, None));
        assert!(!cloud_account_matches(Some(""), Some("")));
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
