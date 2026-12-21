use crate::Result;

type CheckLaunchPolicy = fn() -> Result<()>;
pub(super) type PreparedLaunch = (CheckLaunchPolicy, Option<crate::agent_cli_config::EmptyConfig>);

#[derive(Clone, Copy)]
struct LaunchSetup {
    check_policy: CheckLaunchPolicy,
    prepare_config: fn() -> Option<crate::agent_cli_config::EmptyConfig>,
}

static LAUNCH_SETUP: std::sync::OnceLock<LaunchSetup> = std::sync::OnceLock::new();

/// Install the Desktop launch policy and CLI config preparation. Only the first call counts.
#[cfg(target_os = "linux")]
pub fn install_launch_setup(
    check_policy: CheckLaunchPolicy,
    prepare_config: fn() -> Option<crate::agent_cli_config::EmptyConfig>,
) {
    let _ = LAUNCH_SETUP.set(LaunchSetup {
        check_policy,
        prepare_config,
    });
}

/// Whether the app installed a launch policy for custom ACP.
#[cfg(target_os = "linux")]
pub fn launch_configured() -> bool {
    LAUNCH_SETUP.get().is_some()
}

#[cfg(target_os = "linux")]
pub fn check_launch_policy() -> Result<()> {
    (LAUNCH_SETUP.get().ok_or(crate::local_acp::UNAVAILABLE)?.check_policy)()
}

pub(super) async fn prepare_launch() -> Result<PreparedLaunch> {
    // Desktop installs the launch setup on Linux only. macOS stays unavailable until it has a policy.
    let setup = *LAUNCH_SETUP.get().ok_or(crate::local_acp::UNAVAILABLE)?;
    nexus_task::spawn_blocking(move || {
        (setup.check_policy)()?;
        Ok((setup.check_policy, (setup.prepare_config)()))
    })
    .await
    .map_err(|error| format!("Could not prepare the local ACP agent: {error}"))?
}
