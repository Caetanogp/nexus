//! Desktop policy for local ACP.

pub fn allowed_policy() -> bool {
    let (policy, path) = nexus_desktop_core::settings::managed();
    let default = nexus_client::config::managed_config_path(&|_| None);
    policy.allow_local_cache
        && policy.errors.is_empty()
        && policy.forced.is_empty()
        && policy.managed.is_none()
        && policy.organization.is_none()
        && path == default
        && std::fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}
