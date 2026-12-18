//! The first step of the desktop's browser sign-in: asking Nexus for a code and its approval page, within a limit.
//! Until the code arrives the page has no link to show, so a slow or silent Nexus must end in a plain error the
//! person can act on, not in the client's two-minute timeout.

use std::time::Duration;

use nexus_client::Client;
use nexus_client::device::{self, DeviceCode};

/// How long the desktop waits for Nexus to give a sign-in code.
pub(crate) const CODE_LIMIT: Duration = Duration::from_secs(20);

/// What the sign-in page says when the code did not come in time.
pub(crate) const SLOW_CODE: &str =
    "Nexus didn't answer within 20 seconds. Check your internet connection, then try again.";

/// Why no code came.
#[derive(Debug)]
pub(crate) enum CodeFailed {
    /// Nexus did not answer within the limit.
    Slow,
    /// Nexus answered with an error, or could not be reached.
    Answered(nexus_client::Error),
}

/// `POST /v1/auth/device`, cut at `limit`.
pub(crate) async fn start_device_code(
    client: &Client,
    label: &str,
    client_id: Option<&str>,
    ui_url: &str,
    limit: Duration,
) -> Result<DeviceCode, CodeFailed> {
    match tokio::time::timeout(limit, device::start(client, label, client_id, ui_url)).await {
        Ok(Ok(code)) => Ok(code),
        Ok(Err(error)) => Err(CodeFailed::Answered(error)),
        Err(_) => Err(CodeFailed::Slow),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_client::ClientOptions;

    /// A Nexus that takes the connection and never answers: the sign-in ends at the limit, not at the client's own
    /// timeout. The listener is never accepted, so the kernel holds the connection open in its backlog.
    #[tokio::test]
    async fn a_silent_nexus_ends_at_the_limit() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
        let url = format!("http://{}", listener.local_addr().expect("its address"));
        let client = Client::new(ClientOptions::new(&url));
        let started = std::time::Instant::now();
        let answer = start_device_code(&client, "test", None, &url, Duration::from_millis(300)).await;
        assert!(matches!(answer, Err(CodeFailed::Slow)), "{answer:?}");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        drop(listener);
    }

    /// A refused connection is an error from the client, said in the sign-in's words, not the slow one.
    #[tokio::test]
    async fn an_unreachable_nexus_is_not_the_slow_error() {
        let url = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
            format!("http://{}", listener.local_addr().expect("its address"))
        };
        let client = Client::new(ClientOptions::new(&url));
        let answer = start_device_code(&client, "test", None, &url, Duration::from_secs(10)).await;
        assert!(matches!(answer, Err(CodeFailed::Answered(_))), "{answer:?}");
    }
}
