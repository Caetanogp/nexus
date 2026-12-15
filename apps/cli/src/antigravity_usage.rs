//! Reports the calls Antigravity made during this CLI run before closing the Gateway session.

use std::time::{Duration, Instant};

use nexus_client::agent_entries::Agent;
use nexus_workbench::antigravity_usage::Record;
pub use nexus_workbench::antigravity_usage::{Before, Usage};
use nexus_workbench::subscription_usage::{BATCH, antigravity_record, body};

use crate::client::Client;

const REPORT_DEADLINE: Duration = Duration::from_secs(10);

pub fn counts_from_conversation(agent: Agent) -> bool {
    agent == Agent::Antigravity
}

pub fn report(
    connect: impl Fn(Duration) -> Client + Send + 'static,
    session_id: &str,
    before: &Before,
    conversation: Option<&str>,
) -> Usage {
    let usage = before.read(conversation);
    if let (Some(id), Usage::Known(records)) = (conversation, &usage)
        && !post(connect, session_id, id, records)
    {
        return Usage::unknown("not every record reached Gateway");
    }
    usage
}

/// Posts `records` to the session, [`BATCH`] per request, within [`REPORT_DEADLINE`] in all. The client sends a batch
/// up to three times under one idempotency key when Gateway answers 502, 503 or 504 or the connection drops after
/// sending (nexus-client's `attempts` and `retryable`); any other failure, or the third, ends the report, quietly.
/// Gateway counts a `request_id` once, so a batch sent again counts nothing twice. The requests run on their own
/// thread, so `/end` waits for them no longer than the deadline. No batch starts after it, and each batch's client
/// times out at it; only a retry the client starts just before it can still reach Gateway after `/end`. Answers
/// whether all landed in time.
pub fn post(
    connect: impl Fn(Duration) -> Client + Send + 'static,
    session_id: &str,
    conversation: &str,
    records: &[Record],
) -> bool {
    post_within(connect, session_id, conversation, records, REPORT_DEADLINE)
}

fn post_within(
    connect: impl Fn(Duration) -> Client + Send + 'static,
    session_id: &str,
    conversation: &str,
    records: &[Record],
    deadline: Duration,
) -> bool {
    let started = Instant::now();
    let path = nexus_client::agent_routes::session_usage(session_id);
    let bodies: Vec<_> = records
        .chunks(BATCH)
        .map(|batch| {
            body(
                batch
                    .iter()
                    .map(|record| antigravity_record(conversation, record, None)),
            )
        })
        .collect();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let landed = bodies.into_iter().all(|body| {
            let left = deadline.saturating_sub(started.elapsed());
            !left.is_zero() && connect(left).post(&path, body).is_ok()
        });
        let _ = sender.send(landed);
    });
    receiver
        .recv_timeout(deadline.saturating_sub(started.elapsed()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(idx: i64, input: u64, output: u64) -> Record {
        Record {
            idx,
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
        }
    }

    #[test]
    fn report_gives_up_at_its_deadline() {
        // A Gateway that takes the request and never answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let timeouts: std::sync::Arc<std::sync::Mutex<Vec<Duration>>> = Default::default();
        let seen = timeouts.clone();
        let connect = move |timeout| {
            seen.lock().expect("timeouts").push(timeout);
            crate::cli::cli_client_with_timeout(&url, Some("nx_test"), timeout)
        };
        // Two batches: the second never starts.
        let records: Vec<Record> = (0..=BATCH as i64).map(|idx| record(idx, 1, 2)).collect();
        let started = Instant::now();
        let deadline = Duration::from_millis(300);
        assert!(!post_within(connect, "ags_1", "id", &records, deadline));
        let took = started.elapsed();
        assert!(took >= deadline && took < Duration::from_secs(5), "{took:?}");
        // The first batch's request times out at the deadline too, and is not sent again.
        std::thread::sleep(Duration::from_millis(500));
        let timeouts = timeouts.lock().expect("timeouts").clone();
        assert_eq!(timeouts.len(), 1, "{timeouts:?}");
        assert!(timeouts[0] <= deadline, "{timeouts:?}");
        drop(listener);
    }
}
