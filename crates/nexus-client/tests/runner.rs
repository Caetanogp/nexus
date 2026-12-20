//! The machine runner: a dispatch script run per job (exit codes, environment, scrub, timeout), and the whole line
//! against a fake Gateway in this process.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use nexus_client::runner::protocol::{Inputs, Job, JobKind, Outcome, Stream};
use nexus_client::runner::{Config, Event, Limits, Waits, run, run_job};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "boot-s3cret-value";

/// A script file of its own, executable.
fn script(name: &str, body: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("runner-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("ok");
    let path = dir.join(format!("{}-{name}.sh", NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("ok");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("ok");
    path
}

fn job(kind: JobKind) -> Job {
    Job {
        job_id: "job-1".into(),
        job: kind,
        machine_id: "cm_7".into(),
        attempt: 1,
        deadline: None,
        contract: 1,
        inputs: Inputs {
            machine_size: Some("small".into()),
            image_version: Some("2026.12.1".into()),
            snapshot_id: None,
            bootstrap_token: Some(TOKEN.into()),
            url: Some("https://gw.example".into()),
        },
    }
}

async fn run_script(
    body: &str,
    job: &Job,
    limits: Limits,
) -> (nexus_client::runner::Finished, Vec<(Stream, String, bool)>) {
    let path = script("job", body);
    let mut lines = Vec::new();
    let finished = run_job(&path, job, TOKEN, limits, |stream, line, send| {
        lines.push((stream, line.to_string(), send));
    })
    .await;
    (finished, lines)
}

#[tokio::test]
async fn exit_codes_are_reported_as_they_are() {
    for (code, outcome) in [
        (0, Outcome::Done),
        (75, Outcome::TryLater),
        (64, Outcome::Unsupported),
        (3, Outcome::Failed),
    ] {
        let (finished, _) = run_script(&format!("exit {code}"), &job(JobKind::Start), Limits::default()).await;
        assert_eq!(finished.exit_code, code);
        assert!(!finished.timed_out);
        assert_eq!(Outcome::of(finished.exit_code), outcome);
    }
}

#[tokio::test]
async fn a_script_ended_by_a_signal_is_128_plus_the_signal() {
    let (finished, _) = run_script("kill -9 $$", &job(JobKind::Start), Limits::default()).await;
    assert_eq!(finished.exit_code, 137);
}

#[tokio::test]
async fn a_missing_or_unrunnable_script_says_what_to_fix() {
    let missing = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("no-such-dispatch.sh");
    let finished = run_job(&missing, &job(JobKind::Start), TOKEN, Limits::default(), |_, _, _| {}).await;
    assert_eq!(finished.exit_code, 127);
    assert!(finished.log.contains("executable"));
    let plain = script("plain", "");
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).expect("ok");
    let finished = run_job(&plain, &job(JobKind::Start), TOKEN, Limits::default(), |_, _, _| {}).await;
    assert_eq!(finished.exit_code, 126);
}

#[tokio::test]
async fn the_script_inherits_the_runners_environment_and_the_job_inputs_win() {
    let (finished, _) = run_script("env", &job(JobKind::Start), Limits::default()).await;
    let seen: Vec<(&str, &str)> = finished.log.lines().filter_map(|line| line.split_once('=')).collect();
    let get = |name: &str| seen.iter().find(|(have, _)| *have == name).map(|(_, value)| *value);
    // Cargo sets this for the test process, so the runner has it, and the script gets it.
    assert!(get("CARGO_MANIFEST_DIR").is_some());
    assert!(get("PATH").is_some() && get("HOME").is_some());
    assert_eq!(get("NEXUS_JOB"), Some("start"));
    assert_eq!(get("NEXUS_JOB_ID"), Some("job-1"));
    assert_eq!(get("NEXUS_MACHINE_SIZE"), Some("small"));
    assert_eq!(get("NEXUS_SNAPSHOT_ID"), None);
    assert_eq!(get("NEXUS_RUNNER_TOKEN"), None);
    // The scrub also covered the token's own line.
    assert_eq!(get("NEXUS_BOOTSTRAP_TOKEN"), Some("[redacted]"));
}

#[tokio::test]
async fn the_token_never_leaves_in_a_line_the_tail_or_the_result() {
    let body = format!(
        "echo \"token $NEXUS_BOOTSTRAP_TOKEN\"\necho \"err $NEXUS_BOOTSTRAP_TOKEN\" >&2\n\
         echo 'nexus-result {{\"ref\":\"i-0abc\",\"message\":\"used {TOKEN}\",\"disk\":\"kept\"}}'"
    );
    let (finished, lines) = run_script(&body, &job(JobKind::Start), Limits::default()).await;
    for (_, line, _) in &lines {
        assert!(!line.contains(TOKEN), "{line}");
    }
    assert!(!finished.log.contains(TOKEN));
    let result = finished.result.expect("ok");
    assert_eq!(result.reference.as_deref(), Some("i-0abc"));
    assert_eq!(result.message.as_deref(), Some("used [redacted]"));
    assert_eq!(result.disk.as_deref(), Some("kept"));
    assert!(
        lines
            .iter()
            .any(|(stream, line, _)| *stream == Stream::Stderr && line == "err [redacted]")
    );
}

#[tokio::test]
async fn only_the_last_64_kb_is_kept_and_only_64_kb_of_lines_are_streamed() {
    // 2000 lines of about 100 bytes: 200 KB.
    let body = "i=0\nwhile [ $i -lt 2000 ]; do echo \"line $i xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"; i=$((i+1)); done";
    let (finished, lines) = run_script(body, &job(JobKind::Delete), Limits::default()).await;
    assert!(finished.log_truncated);
    assert!(finished.log.len() <= 64 * 1024);
    assert!(finished.log.trim_end().ends_with("xxxxxxxx"));
    assert!(finished.log.contains("line 1999 "));
    assert!(!finished.log.contains("line 0 "));
    assert_eq!(lines.len(), 2000);
    let sent: usize = lines
        .iter()
        .filter(|(_, _, send)| *send)
        .map(|(_, line, _)| line.len() + 1)
        .sum();
    assert!((64 * 1024..66 * 1024).contains(&sent), "{sent}");
}

#[tokio::test]
async fn a_job_past_its_limit_gets_sigterm_and_ends_as_75() {
    let limits = Limits {
        timeout: Some(Duration::from_millis(300)),
        grace: Duration::from_secs(5),
    };
    let started = std::time::Instant::now();
    let (finished, _) = run_script("echo start\nsleep 30", &job(JobKind::Sleep), limits).await;
    assert!(started.elapsed() < Duration::from_secs(4), "SIGTERM should end it");
    assert!(finished.timed_out);
    assert_eq!(finished.exit_code, 75);
    assert!(finished.log.starts_with("start\n"));
    assert!(finished.log.contains("limit and was stopped"));
}

#[tokio::test]
async fn a_job_that_ignores_sigterm_is_killed_after_the_grace() {
    let limits = Limits {
        timeout: Some(Duration::from_millis(300)),
        grace: Duration::from_millis(500),
    };
    let started = std::time::Instant::now();
    let (finished, _) = run_script("trap '' TERM\nwhile :; do sleep 1; done", &job(JobKind::Start), limits).await;
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(750) && took < Duration::from_secs(5),
        "{took:?}"
    );
    assert!(finished.timed_out);
    assert_eq!(finished.exit_code, 75);
}

#[tokio::test]
async fn a_daemon_that_keeps_the_pipes_open_does_not_hold_the_job() {
    let started = std::time::Instant::now();
    let (finished, _) = run_script("sleep 5 &\necho booted", &job(JobKind::Start), Limits::default()).await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(finished.exit_code, 0);
    assert_eq!(finished.log, "booted\n");
}

// The whole line, against a fake Gateway.

async fn next_json(socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), socket.next())
            .await
            .expect("a message in time")
        {
            Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).expect("ok"),
            Some(Ok(_)) => continue,
            other => panic!("the runner went away: {other:?}"),
        }
    }
}

fn config(gateway: String, script: PathBuf, token: &str, events: Arc<Mutex<Vec<Event>>>) -> Config {
    Config {
        gateway,
        token: token.into(),
        name: "test-box".into(),
        concurrency: 2,
        script,
        version: "9.9.9".into(),
        waits: Waits {
            first: Duration::from_millis(50),
            max: Duration::from_millis(100),
            healthy: Duration::from_secs(60),
            refused: Duration::from_secs(60),
            stop_grace: Duration::from_secs(5),
        },
        limits: Limits::default(),
        on_event: Arc::new(move |event| events.lock().expect("ok").push(event)),
    }
}

// The handshake callback's error type is tungstenite's, and large.
#[allow(clippy::result_large_err)]
#[tokio::test]
async fn a_start_job_runs_the_script_and_reports_accepted_log_and_done() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("ok");
    let address = listener.local_addr().expect("ok");
    let seen_headers = Arc::new(Mutex::new(Vec::new()));
    let headers = seen_headers.clone();
    let server = nexus_task::spawn(async move {
        let (tcp, _) = listener.accept().await.expect("ok");
        let mut socket = tokio_tungstenite::accept_hdr_async(
            tcp,
            |request: &tokio_tungstenite::tungstenite::handshake::server::Request, response| {
                *headers.lock().expect("ok") = vec![
                    request.uri().path().to_string(),
                    request.headers()["authorization"].to_str().expect("ok").to_string(),
                ];
                Ok(response)
            },
        )
        .await
        .expect("ok");
        let hello = next_json(&mut socket).await;
        let job = json!({
            "type": "job", "jobId": "j-1", "job": "start", "machineId": "cm_7", "attempt": 1,
            "inputs": { "machineSize": "small", "imageVersion": "2026.12.1", "bootstrapToken": TOKEN, "url": "https://gw.example" }
        });
        socket.send(Message::text(job.to_string())).await.expect("ok");
        let mut got = Vec::new();
        loop {
            let message = next_json(&mut socket).await;
            let done = message["type"] == "done";
            got.push(message);
            if done {
                break;
            }
        }
        socket.close(None).await.ok();
        (hello, got)
    });

    let path = script(
        "start",
        "echo \"starting $NEXUS_MACHINE_ID size $NEXUS_MACHINE_SIZE\"\necho \"token $NEXUS_BOOTSTRAP_TOKEN\" >&2\n\
         echo 'nexus-result {\"ref\":\"i-0abc\"}'",
    );
    let events = Arc::new(Mutex::new(Vec::new()));
    let (stop_tx, stop_rx) = watch::channel(false);
    let config = config(format!("http://{address}"), path, "nxr_test", events.clone());
    let runner = nexus_task::spawn(run(config, stop_rx));

    let (hello, got) = server.await.expect("ok");
    assert_eq!(
        *seen_headers.lock().expect("ok"),
        vec!["/v1/cloud/runners/connect".to_string(), "Bearer nxr_test".to_string()]
    );
    assert_eq!(
        hello,
        json!({ "type": "hello", "contract": 1, "version": "9.9.9", "name": "test-box", "concurrency": 2, "running": [] })
    );
    assert_eq!(got[0], json!({ "type": "accepted", "jobId": "j-1", "attempt": 1 }));
    let logs: Vec<&str> = got
        .iter()
        .filter(|m| m["type"] == "log")
        .map(|m| m["line"].as_str().expect("ok"))
        .collect();
    assert!(logs.contains(&"starting cm_7 size small"));
    assert!(logs.contains(&"token [redacted]"));
    let done = got.last().expect("ok");
    assert_eq!(
        (done["exitCode"].clone(), done["timedOut"].clone()),
        (json!(0), json!(false))
    );
    assert_eq!(done["result"], json!({ "ref": "i-0abc" }));
    assert!(done["log"].as_str().expect("ok").contains("starting cm_7 size small"));
    assert!(!done.to_string().contains(TOKEN));
    assert!(
        events
            .lock()
            .expect("ok")
            .iter()
            .any(|event| matches!(event, Event::JobDone { exit_code: 0, .. }))
    );

    stop_tx.send(true).expect("ok");
    runner.await.expect("ok").expect("ok");
}

#[tokio::test]
async fn a_refused_first_connection_ends_the_runner_with_the_reason() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("ok");
    let address = listener.local_addr().expect("ok");
    nexus_task::spawn(async move {
        let (tcp, _) = listener.accept().await.expect("ok");
        let mut tcp = tcp;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buffer = [0u8; 2048];
        let _ = tcp.read(&mut buffer).await;
        let body = "Revoke the token and make a new one.";
        let reply = format!(
            "HTTP/1.1 401 Unauthorized\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        tcp.write_all(reply.as_bytes()).await.expect("ok");
    });
    let (_stop_tx, stop_rx) = watch::channel(false);
    let config = config(
        format!("http://{address}"),
        script("never", "exit 0"),
        "nxr_wrong",
        Arc::default(),
    );
    let error = run(config, stop_rx).await.expect_err("an error");
    assert!(error.to_string().contains("401"), "{error}");
    assert!(error.to_string().contains("Revoke the token"), "{error}");
}

#[tokio::test]
async fn a_job_that_ends_while_the_line_is_down_is_reported_after_the_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("ok");
    let address = listener.local_addr().expect("ok");
    let server = nexus_task::spawn(async move {
        // First connection: a job that takes a moment, then the line is dropped.
        let (tcp, _) = listener.accept().await.expect("ok");
        let mut socket = tokio_tungstenite::accept_async(tcp).await.expect("ok");
        next_json(&mut socket).await;
        let job = json!({ "type": "job", "jobId": "slow", "job": "sleep", "machineId": "cm_1", "attempt": 1 });
        socket.send(Message::text(job.to_string())).await.expect("ok");
        assert_eq!(next_json(&mut socket).await["type"], "accepted");
        drop(socket);
        // Second connection: hello lists the job, then its done arrives.
        let (tcp, _) = listener.accept().await.expect("ok");
        let mut socket = tokio_tungstenite::accept_async(tcp).await.expect("ok");
        let hello = next_json(&mut socket).await;
        let mut done = None;
        while done.is_none() {
            let message = next_json(&mut socket).await;
            if message["type"] == "done" {
                done = Some(message);
            }
        }
        (hello, done.expect("ok"))
    });
    let (stop_tx, stop_rx) = watch::channel(false);
    let config = config(
        format!("http://{address}"),
        script("slow", "sleep 1\necho finished"),
        "nxr_test",
        Arc::default(),
    );
    let runner = nexus_task::spawn(run(config, stop_rx));
    let (hello, done) = server.await.expect("ok");
    assert_eq!(hello["running"], json!([{ "jobId": "slow", "attempt": 1 }]));
    assert_eq!(done["jobId"], "slow");
    assert_eq!(done["exitCode"], 0);
    stop_tx.send(true).expect("ok");
    runner.await.expect("ok").expect("ok");
}

#[tokio::test]
async fn a_job_over_the_concurrency_is_rejected_at_once_and_not_run() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("addr");
    let server = nexus_task::spawn(async move {
        let (tcp, _) = listener.accept().await.expect("accept");
        let mut socket = tokio_tungstenite::accept_async(tcp).await.expect("handshake");
        next_json(&mut socket).await;
        for id in ["a", "b", "c"] {
            let job = json!({ "type": "job", "jobId": id, "job": "delete", "machineId": "cm_1", "attempt": 1 });
            socket.send(Message::text(job.to_string())).await.expect("send");
        }
        let mut got = Vec::new();
        let mut done = 0;
        while done < 2 {
            let message = next_json(&mut socket).await;
            if message["type"] == "done" {
                done += 1;
            }
            got.push(message);
        }
        got
    });
    let (stop_tx, stop_rx) = watch::channel(false);
    let mut config = config(
        format!("http://{address}"),
        script("busy", "sleep 1"),
        "nxr_test",
        Arc::default(),
    );
    config.concurrency = 2;
    let runner = nexus_task::spawn(run(config, stop_rx));
    let got = server.await.expect("server");
    let rejected: Vec<&Value> = got.iter().filter(|m| m["type"] == "rejected").collect();
    assert_eq!(
        rejected,
        [&json!({ "type": "rejected", "jobId": "c", "attempt": 1, "reason": "at_capacity" })]
    );
    assert!(got.iter().all(|m| m["jobId"] != "c" || m["type"] == "rejected"));
    assert_eq!(got.iter().filter(|m| m["type"] == "accepted").count(), 2);
    stop_tx.send(true).expect("stop");
    runner.await.expect("runner").expect("clean stop");
}
