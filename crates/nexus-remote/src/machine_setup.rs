//! When a machine's outdated host may be replaced. Stopping a host ends its turns, its commands and the machine's own
//! setup, so a connect keeps a busy one ([`idle`], [`setup_running`]). The connection then watches it
//! ([`until_replaceable`]) and drops once nothing runs: the next connect finds the host idle, reserves it
//! ([`reserve`]) and updates it.
//!
//! A new cloud machine's setup is the short case. The host clones and runs the project's setup script with no session
//! open, and is idle from its end until Gateway starts the session's first turn. Gateway holds that turn until the host
//! is the one the app asked for, so the update starts as soon as the setup ends. For a developer build's host, Gateway
//! holds the setup for that host instead: the image's host runs none, so the first connect finds it idle and updates it.

use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use crate::client::Connection;

/// How often the app asks whether the setup is over.
#[cfg(not(test))]
const SETUP_POLL: Duration = Duration::from_secs(2);
#[cfg(test)]
const SETUP_POLL: Duration = Duration::from_millis(20);

/// How often the app asks whether a busy host is idle.
#[cfg(not(test))]
const IDLE_POLL: Duration = Duration::from_secs(15);
#[cfg(test)]
const IDLE_POLL: Duration = Duration::from_millis(20);

/// How long a host stays idle and unused before the app replaces it: the person may be between two messages, or typing
/// in a terminal.
#[cfg(not(test))]
const QUIET: Duration = Duration::from_secs(60);
#[cfg(test)]
const QUIET: Duration = Duration::from_millis(100);

/// Whether the host clones or sets up the cloud machine's repository now (`wb_cloud_setup`). False for a host with no
/// such call, which has no machine setup.
pub(super) async fn setup_running(connection: &Connection) -> bool {
    let setup = connection.call("wb_cloud_setup", Value::Null).await;
    let state = setup
        .ok()
        .and_then(|setup| setup.get("state").and_then(Value::as_str).map(str::to_owned));
    matches!(state.as_deref(), Some("cloning" | "setup"))
}

/// What `host_status` says of work a replacement would end.
#[derive(Debug, PartialEq)]
struct Work {
    /// No session's turn runs, no command, sub-agent or wake-up is left, and no session waits on another.
    idle: bool,
    /// When the person last used the machine, on its own clock. Only compared with an earlier answer.
    used: Option<i64>,
}

/// None when the host does not say.
async fn work(connection: &Connection) -> Option<Work> {
    let status = connection.call("host_status", Value::Null).await.ok()?;
    let no_session = status.get("sessions")?.as_array()?.is_empty();
    // A host too old for `activeWork` says only its sessions.
    let active = status.get("activeWork").and_then(Value::as_bool).unwrap_or(false);
    Some(Work {
        idle: no_session && !active,
        used: status.get("interactedAt").and_then(Value::as_i64),
    })
}

/// Whether nothing runs on the host. False when it does not say.
pub(super) async fn idle(connection: &Connection) -> bool {
    work(connection).await.is_some_and(|work| work.idle)
}

/// Reserves the idle host for its replacement (`host_reserve`): the host refuses while work holds its machine, and
/// keeps new turns out once it grants it. So a turn that starts between [`idle`] and the stop is not cut. True for an
/// older host, which has no reservation: [`idle`] alone decides there, as before.
pub(super) async fn reserve(connection: &Connection, features: &[String]) -> bool {
    if !features
        .iter()
        .any(|feature| feature == nexus_workbench::lease::RESERVE_FEATURE)
    {
        return true;
    }
    connection
        .call(
            nexus_workbench::lease::RESERVE_CALL,
            serde_json::json!({ "for": "update" }),
        )
        .await
        .is_ok()
}

/// Waits until the outdated host behind `connection` may be replaced. `setup_held`: only the machine's setup keeps it,
/// so it goes as soon as that ends. Any other host goes once it was idle and unused for [`QUIET`]. `wait` comes first:
/// a try that failed is not repeated at once. False: the connection ended first.
pub(super) async fn until_replaceable(connection: &Connection, setup_held: bool, wait: Duration) -> bool {
    tokio::time::sleep(wait).await;
    let mut setup_held = setup_held;
    let mut quiet: Option<(Option<i64>, Instant)> = None;
    loop {
        tokio::time::sleep(if setup_held { SETUP_POLL } else { IDLE_POLL }).await;
        if !connection.is_open() {
            return false;
        }
        if setup_held && setup_running(connection).await {
            continue;
        }
        let Some(Work { idle: true, used }) = work(connection).await else {
            // A session took the host when the setup ended: it is busy as any other.
            setup_held = false;
            quiet = None;
            continue;
        };
        if setup_held {
            return true;
        }
        match quiet {
            Some((before, since)) if before == used => {
                // "Try again" can start the setup with no session open.
                if since.elapsed() >= QUIET && !setup_running(connection).await {
                    return true;
                }
            }
            _ => quiet = Some((used, Instant::now())),
        }
    }
}
