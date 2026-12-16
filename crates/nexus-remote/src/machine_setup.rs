//! A cloud machine's own setup and the silent update. The host clones and runs the project's setup script with no
//! session open. Stopping it then would cut the setup off, so a connect during the setup keeps the host
//! ([`setup_running`]). Once the setup ends, the host is idle until Gateway starts the session's first turn, and
//! Gateway holds that turn until the host is the one the app asked for. [`update_after_setup`] uses that gap: it
//! drops the connection, so the next connect updates the idle host before the first turn runs.

use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use crate::client::Connection;

/// How often the app asks whether the setup is over.
#[cfg(not(test))]
const SETUP_POLL: Duration = Duration::from_secs(2);
#[cfg(test)]
const SETUP_POLL: Duration = Duration::from_millis(20);

/// How long the app watches one setup. A setup that runs longer keeps the old host until a later connect.
const SETUP_WATCH: Duration = Duration::from_secs(30 * 60);

/// Whether the host clones or sets up the cloud machine's repository now (`wb_cloud_setup`). False for a host with no
/// such call, which has no machine setup.
pub(super) async fn setup_running(connection: &Connection) -> bool {
    let setup = connection.call("wb_cloud_setup", Value::Null).await;
    let state = setup
        .ok()
        .and_then(|setup| setup.get("state").and_then(Value::as_str).map(str::to_owned));
    matches!(state.as_deref(), Some("cloning" | "setup"))
}

/// Whether the host has no session open (`host_status`). False when it does not say.
pub(super) async fn no_session(connection: &Connection) -> bool {
    connection
        .call("host_status", Value::Null)
        .await
        .ok()
        .and_then(|status| status.get("sessions").and_then(Value::as_array).map(Vec::is_empty))
        .unwrap_or(false)
}

/// Waits for the setup to end on a host whose update it held. Then, when no session is open, it drops the connection:
/// the reconnect finds the host idle and updates it. A session that opened meanwhile keeps the host, as at any connect.
pub(super) async fn update_after_setup(connection: &Connection) {
    let end = Instant::now() + SETUP_WATCH;
    while Instant::now() < end {
        tokio::time::sleep(SETUP_POLL).await;
        if !connection.is_open() {
            return;
        }
        if setup_running(connection).await {
            continue;
        }
        if no_session(connection).await {
            connection.abort();
        }
        return;
    }
}
