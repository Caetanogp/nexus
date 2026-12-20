//! One DevTools Protocol connection to the machine's headless Chromium: a WebSocket on loopback, with each call
//! matched to its answer by id and every other message passed on as an event. Page sessions are flat
//! (`Target.attachToTarget` with `flatten`): a call names its page by `sessionId` on the same connection.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// How long a call waits for the browser's answer.
pub(crate) const CALL_WAIT: Duration = Duration::from_secs(10);

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

pub(crate) struct Devtools {
    next: AtomicU64,
    waiting: Waiting,
    out: mpsc::UnboundedSender<String>,
    events: broadcast::Sender<Value>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

/// The loopback `host:port` of a DevTools WebSocket address. Nothing else is reached.
pub(crate) fn loopback(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url).map_err(|_| "The browser's DevTools address is not valid.".to_string())?;
    let host = parsed.host_str().unwrap_or_default();
    if parsed.scheme() != "ws" || !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Err("The browser's DevTools address is not on this machine.".into());
    }
    let port = parsed.port().ok_or("The browser's DevTools address has no port.")?;
    Ok(format!("{host}:{port}"))
}

impl Devtools {
    /// Connects to the browser at `url` (`ws://127.0.0.1:<port>/devtools/browser/<id>`).
    pub(crate) async fn connect(url: &str) -> Result<Devtools, String> {
        let address = loopback(url)?;
        let stream = tokio::net::TcpStream::connect(&address)
            .await
            .map_err(|error| format!("The browser did not accept a connection: {error}"))?;
        let (socket, _) = tokio_tungstenite::client_async(url, stream)
            .await
            .map_err(|error| format!("The browser refused the DevTools connection: {error}"))?;
        let (mut sink, mut source) = socket.split();
        let (out, mut outgoing) = mpsc::unbounded_channel::<String>();
        let (events, _) = broadcast::channel(256);
        let waiting: Waiting = Arc::default();
        let writer = nexus_task::spawn(async move {
            while let Some(text) = outgoing.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        });
        let reader = {
            let (waiting, events) = (waiting.clone(), events.clone());
            nexus_task::spawn(async move {
                while let Some(Ok(message)) = source.next().await {
                    let Ok(text) = message.to_text() else { continue };
                    let Ok(value) = serde_json::from_str::<Value>(text) else {
                        continue;
                    };
                    match value["id"].as_u64() {
                        Some(id) => {
                            let waiter = lock(&waiting).remove(&id);
                            if let Some(waiter) = waiter {
                                let _ = waiter.send(answer(&value));
                            }
                        }
                        None => {
                            let _ = events.send(value);
                        }
                    }
                }
                // The browser closed: every call still waiting hears it.
                lock(&waiting).clear();
            })
        };
        Ok(Devtools {
            next: AtomicU64::new(1),
            waiting,
            out,
            events,
            tasks: vec![writer, reader],
        })
    }

    /// Calls `method` with `params`, on the page `session` or on the browser, and waits for its result.
    pub(crate) async fn call(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let (waiter, answered) = oneshot::channel();
        lock(&self.waiting).insert(id, waiter);
        if self.out.send(message.to_string()).is_err() {
            lock(&self.waiting).remove(&id);
            return Err(CLOSED.into());
        }
        match tokio::time::timeout(CALL_WAIT, answered).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(CLOSED.into()),
            Err(_) => {
                lock(&self.waiting).remove(&id);
                Err("The browser did not answer.".into())
            }
        }
    }

    /// The browser's events from now on.
    pub(crate) fn events(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    /// Whether the connection still runs.
    pub(crate) fn open(&self) -> bool {
        !self.out.is_closed() && self.tasks.iter().all(|task| !task.is_finished())
    }
}

impl Drop for Devtools {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

const CLOSED: &str = "The machine's browser closed.";

/// A call's result, or its error's message.
fn answer(value: &Value) -> Result<Value, String> {
    match value.get("error") {
        Some(error) => Err(error["message"]
            .as_str()
            .unwrap_or("The browser refused the call.")
            .to_string()),
        None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
