//! A chat send to a busy model (529 `overloaded`) against a stand-in Gateway: how many times it is sent, with which
//! `Idempotency-Key`, and what the turn ends with. `Retry-After: 0` keeps the waits out of the test's time.

use super::{ChatChoices, Event, Gateway};
use crate::attachments::Draft;
use futures::StreamExt as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// Answers each send with `answers[n]` (the last one repeats), and records each send's key.
async fn serve(answers: Vec<(u16, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("listener");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let keys = Arc::new(Mutex::new(Vec::new()));
    let seen = keys.clone();
    nexus_task::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let seen = seen.clone();
            let answers = answers.clone();
            nexus_task::spawn(async move {
                let mut request = Vec::new();
                loop {
                    let mut buffer = [0; 4096];
                    let Ok(count) = stream.read(&mut buffer).await else {
                        return;
                    };
                    if count == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..count]);
                    let text = String::from_utf8_lossy(&request).to_string();
                    let Some(end) = text.find("\r\n\r\n") else { continue };
                    let length = text[..end]
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&request).to_string();
                let key = text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("idempotency-key")
                            .then(|| value.trim().to_string())
                    })
                    .unwrap_or_default();
                let n = {
                    let mut keys = seen.lock().expect("keys");
                    keys.push(key);
                    keys.len() - 1
                };
                let (status, body) = answers[n.min(answers.len() - 1)];
                let response = format!(
                    "HTTP/1.1 {status} x\r\ncontent-type: application/json\r\nretry-after: 0\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    (url, keys)
}

const BUSY: (u16, &str) = (529, r#"{"error":{"message":"busy","code":"overloaded"}}"#);
const BROKEN: (u16, &str) = (400, r#"{"error":{"message":"bad","code":"invalid_request"}}"#);

/// Sends one question in session `chs_1` and answers the sends' keys and how the turn ended.
fn send(answers: Vec<(u16, &'static str)>) -> (Vec<String>, Option<String>) {
    nexus_client::install_tls();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let (url, keys) = serve(answers).await;
            let (gateway, mut events) = Gateway::at(tokio::runtime::Handle::current(), &url);
            gateway.set_token(Some("key".into()));
            gateway.ask(
                1,
                Some("chs_1".into()),
                "hi".into(),
                None,
                Draft::default(),
                ChatChoices::default(),
            );
            let ended = tokio::time::timeout(Duration::from_secs(20), async {
                while let Some(event) = events.next().await {
                    let mut event = event;
                    while let Event::ReadSnapshot { event: inner, .. } = event {
                        event = *inner;
                    }
                    match event {
                        Event::AnswerFailed { error, .. } => return Some(format!("failed: {error:?}")),
                        Event::Answered { .. } => return Some("answered".into()),
                        _ => {}
                    }
                }
                None
            })
            .await
            .expect("the turn ended");
            let keys = keys.lock().expect("keys").clone();
            println!(
                "TRACE busy sends={} keys_equal={} ended={ended:?}",
                keys.len(),
                keys.windows(2).all(|k| k[0] == k[1])
            );
            (keys, ended)
        })
}

#[test]
fn a_busy_model_is_sent_five_times_with_one_key_then_fails() {
    let (keys, ended) = send(vec![BUSY]);
    assert_eq!(keys.len(), 5);
    assert!(
        !keys[0].is_empty() && keys.iter().all(|key| *key == keys[0]),
        "{keys:?}"
    );
    assert!(ended.is_some_and(|ended| ended.starts_with("failed")));
}

#[test]
fn an_error_that_is_not_busy_is_sent_once() {
    let (keys, ended) = send(vec![BROKEN]);
    assert_eq!(keys.len(), 1);
    assert!(ended.is_some_and(|ended| ended.starts_with("failed")));
}

#[test]
fn busy_then_another_refusal_stops_at_the_refusal() {
    // Busy twice, then a refusal that is not busy: three sends, all with one key.
    let (keys, _) = send(vec![BUSY, BUSY, BROKEN]);
    assert_eq!(keys.len(), 3);
    assert!(keys.iter().all(|key| *key == keys[0]));
}
