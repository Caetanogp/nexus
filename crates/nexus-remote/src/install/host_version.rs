//! The version a new cloud machine's host must report before Gateway starts the session's first turn (`hostVersion`
//! in `POST /v1/sessions`). Gateway holds the turn until the machine's host says this version, for a bounded time.
//! The app names a version only when that host can reach the machine:
//!
//! - A signed release build names its own version. Gateway installs that published host during the hold.
//! - A build with its own host ([`Source::Local`]) names that host's version (`+hst-…`, never published). Gateway then
//!   also holds the machine's setup for it (`heldSetup` in `cloud.json`): the image's host clones nothing and stays idle,
//!   so this app installs its host over SSH at once (`machine_setup.rs`), and that host clones and runs the setup.
//! - A keyless build of a release version names none: its version is usually not published, so nothing could
//!   install it, and the hold would only delay the turn.

use std::path::Path;
use std::time::Duration;

use super::Source;

/// How long a local host may take to say its version.
const ASK_LIMIT: Duration = Duration::from_secs(5);

impl Source {
    /// The version the host this source installs reports (`nexus-host version`), when this app can bring that host
    /// to a cloud machine. None otherwise, and for a local host that does not run on this computer (another OS).
    pub async fn cloud_host_version(&self) -> Option<String> {
        match self {
            Source::Release {
                version,
                pubkey: Some(_),
                ..
            } => Some(version.clone()),
            Source::Release { pubkey: None, .. } => None,
            Source::Local { path } => local_version(path).await,
        }
    }
}

/// `<path> version`: the local host's own version.
async fn local_version(path: &Path) -> Option<String> {
    let mut command = nexus_workbench::process::async_command(path);
    command.arg("version").kill_on_drop(true);
    let output = tokio::time::timeout(ASK_LIMIT, command.output()).await.ok()?.ok()?;
    if !output.status.success() {
        return None;
    }
    reported_version(&String::from_utf8_lossy(&output.stdout))
}

/// The version in `nexus-host version`'s answer (`nexus-host 0.15.2+abc1234`), when it is one Gateway takes: at
/// most 128 characters of letters, digits, `.`, `+` and `-`.
pub fn reported_version(answer: &str) -> Option<String> {
    let version = answer.trim().strip_prefix("nexus-host ")?.trim();
    let usable = !version.is_empty()
        && version.len() <= 128
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'));
    usable.then(|| version.to_string())
}

#[cfg(test)]
#[path = "host_version_tests.rs"]
mod tests;
