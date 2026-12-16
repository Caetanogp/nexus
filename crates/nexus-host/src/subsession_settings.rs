//! Settings' subsession settings on a server or a cloud machine (`host_subsessions`): the app hands them when it
//! connects and after each save, and the host applies them under its own ceiling, [`crate::SERVER_LIMITS`]. The app
//! can tighten the host's loop guard, never turn it off. The watch-notice cap has no ceiling of its own here: the app's
//! value applies. Until the app hands them, and after a restart, the host runs with its own limits.

use nexus_workbench::orchestra::handed_subsessions::{HandedSubsessions, capped};
use serde_json::Value;

/// Applies the app's settings in `args`. The app's own background service reads Settings itself, so it refuses them.
pub(crate) fn take(workbench: &nexus_workbench::Workbench, on_service: bool, args: Value) -> Result<(), String> {
    if on_service {
        return Err("The background service reads the app's Settings itself.".into());
    }
    let handed: HandedSubsessions =
        serde_json::from_value(args).map_err(|error| format!("Not subsession settings: {error}."))?;
    workbench.set_subsessions(capped(handed.settings()?, &crate::SERVER_LIMITS));
    Ok(())
}
