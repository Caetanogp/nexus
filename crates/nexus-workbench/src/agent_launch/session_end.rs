//! Ends a Gateway agent session once its process has exited: the call every host makes from [`crate::Host::ended`].

use nexus_client::Client;
use serde_json::{Value, json};

use crate::ProcessEnd;

/// Gateway's route that ends agent session `session_id`.
pub fn path(session_id: &str) -> String {
    format!("/v1/agents/sessions/{}/end", nexus_client::url::enc(session_id))
}

/// What Gateway is told about the end. An exit code outside 0 to 255 (a signal's, say) is sent as 1.
pub fn body(end: &ProcessEnd) -> Value {
    let exit_code = if (0..=255).contains(&end.exit_code) {
        end.exit_code
    } else {
        1
    };
    json!({ "exitCode": exit_code, "durationMs": end.duration_ms, "signal": end.signal })
}

/// Tells Gateway that session `session_id` ended.
pub async fn end(client: &Client, session_id: &str, end: &ProcessEnd) -> Result<(), nexus_client::Error> {
    client.post(&path(session_id), body(end)).await.map(drop)
}

/// Whether Gateway refused an end for good (an unknown session, say). Anything else is worth asking again: a sign-in
/// problem, a timeout, a rate limit or a server error.
pub fn refused_for_good(error: &nexus_client::Error) -> bool {
    matches!(error, nexus_client::Error::Core(core)
        if (400..500).contains(&core.status) && !matches!(core.status, 401 | 403 | 408 | 429))
}

#[cfg(test)]
#[path = "session_end_tests.rs"]
mod tests;
