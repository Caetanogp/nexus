//! Sends only token counts and call identity from ACP subscription runs to Gateway.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nexus_client::{Client, Error as ClientError, agent_routes::session_usage};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::antigravity_usage::{self, Before};
use crate::event::{SessionAgent, Usage, Via};

pub const BATCH: usize = 200;
const DEADLINE: Duration = Duration::from_secs(10);

pub struct ApiRequest {
    request_id: String,
    usage: Usage,
    observation: Option<(String, i64)>,
}

pub fn antigravity_record(
    conversation: &str,
    record: &antigravity_usage::Record,
    observation: Option<(String, i64)>,
) -> ApiRequest {
    ApiRequest {
        request_id: format!("antigravity:{conversation}:{}", record.idx),
        usage: Usage {
            input_tokens: record.input_tokens,
            output_tokens: record.output_tokens,
            cache_read_tokens: record.cache_read_tokens,
            cache_write_tokens: record.cache_creation_tokens,
            cache_writes: None,
        },
        observation,
    }
}

pub fn body(records: impl IntoIterator<Item = ApiRequest>) -> Value {
    let string = |key: &str, value: &str| json!({ "key": key, "value": { "stringValue": value } });
    let count = |key: &str, value: u64| json!({ "key": key, "value": { "intValue": value } });
    let records: Vec<_> = records
        .into_iter()
        .map(|record| {
            let mut attributes = vec![
                string("event.name", "api_request"),
                string("request_id", &record.request_id),
                count("input_tokens", record.usage.input_tokens),
                count("output_tokens", record.usage.output_tokens),
                count("cache_read_tokens", record.usage.cache_read_tokens),
                count("cache_creation_tokens", record.usage.cache_write_tokens),
            ];
            if let Some((model, at)) = record.observation {
                attributes.push(string("model", &model));
                let time = chrono::DateTime::from_timestamp_millis(at).unwrap_or_default();
                attributes.push(string("event.timestamp", &time.to_rfc3339()));
            }
            json!({ "body": { "stringValue": "api_request" }, "attributes": attributes })
        })
        .collect();
    json!({ "resourceLogs": [{ "scopeLogs": [{ "logRecords": records }] }] })
}

/// The Gateway connection that opened the run, kept out of the agent process.
#[derive(Clone)]
pub struct Reporter {
    client: Arc<Client>,
    path: String,
    agent: SessionAgent,
}

impl fmt::Debug for Reporter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reporter").field("agent", &self.agent).finish()
    }
}

impl PartialEq for Reporter {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.client, &other.client) && self.path == other.path && self.agent == other.agent
    }
}

enum Turn {
    Acp(ApiRequest),
    Antigravity {
        conversation: String,
        model: String,
        at: i64,
        through: JoinHandle<Option<i64>>,
    },
}

pub(crate) struct Run {
    agent: SessionAgent,
    next: u64,
    agy_before: Option<Arc<Before>>,
    sender: mpsc::UnboundedSender<Turn>,
    worker: JoinHandle<()>,
}

impl Reporter {
    pub(crate) fn for_session(client: &Client, agent: SessionAgent, via: Via, session: &str) -> Option<Self> {
        (via == Via::Subscription && Self::supports(agent) && !session.is_empty()).then(|| Self {
            client: Arc::new(client.clone()),
            path: session_usage(session),
            agent,
        })
    }

    fn supports(agent: SessionAgent) -> bool {
        matches!(
            agent.coding(),
            Some(nexus_agents::Agent::Antigravity | nexus_agents::Agent::Opencode | nexus_agents::Agent::Grok)
        )
    }

    pub(crate) async fn prepare(
        self,
        workbench: &crate::Workbench,
        thread: &str,
        spawn: &crate::process::Spawn,
        resumed: Option<&str>,
    ) -> Option<Run> {
        if self.agent == SessionAgent::Antigravity {
            let conversations = agy_conversations(spawn);
            let resumed = resumed.map(str::to_owned);
            let before = nexus_task::spawn_blocking(move || Before::take(conversations, resumed.as_deref(), false))
                .await
                .ok()?;
            Some(self.start(0, Some(before)))
        } else {
            let next = workbench.store().subscription_usage_turns(thread).ok()?;
            Some(self.start(next, None))
        }
    }

    pub(crate) fn start(self, next: u64, agy_before: Option<Before>) -> Run {
        let (sender, receiver) = mpsc::unbounded_channel();
        let agent = self.agent;
        let agy_before = agy_before.map(Arc::new);
        let worker = nexus_task::spawn(self.send_turns(receiver, agy_before.clone()));
        Run {
            agent,
            next,
            agy_before,
            sender,
            worker,
        }
    }

    async fn send_turns(self, mut receiver: mpsc::UnboundedReceiver<Turn>, before: Option<Arc<Before>>) {
        let mut agy_cursor = None;
        while let Some(turn) = receiver.recv().await {
            let supported = match turn {
                Turn::Acp(record) => self.post(body([record])).await,
                Turn::Antigravity {
                    conversation,
                    model,
                    at,
                    through,
                } => {
                    let Ok(Some(through)) = through.await else {
                        continue;
                    };
                    let Some((path, baseline)) = before.as_ref().and_then(|before| {
                        let path = before.path(&conversation)?;
                        let baseline = agy_cursor
                            .as_ref()
                            .filter(|(id, _)| id == &conversation)
                            .map(|(_, idx)| *idx)
                            .or_else(|| before.baseline(&conversation))?;
                        Some((path, baseline))
                    }) else {
                        continue;
                    };
                    let read = nexus_task::spawn_blocking(move || {
                        antigravity_usage::read_through(&path, Some(baseline), through)
                    })
                    .await;
                    let Ok(antigravity_usage::Usage::Known(records)) = read else {
                        continue;
                    };
                    let mut supported = true;
                    for chunk in records.chunks(BATCH) {
                        let batch = body(
                            chunk
                                .iter()
                                .map(|record| antigravity_record(&conversation, record, Some((model.clone(), at)))),
                        );
                        if !self.post(batch).await {
                            supported = false;
                            break;
                        }
                    }
                    if let Some(record) = records.last() {
                        agy_cursor = Some((conversation, record.idx));
                    }
                    supported
                }
            };
            if !supported {
                return;
            }
        }
    }

    /// An older Gateway refuses usage for this agent for the entire run.
    async fn post(&self, body: Value) -> bool {
        let sent = tokio::time::timeout(DEADLINE, self.client.post(&self.path, body)).await;
        match sent {
            Ok(Ok(_)) => true,
            Ok(Err(error)) if error.is_not_offered() => false,
            Ok(Err(ClientError::Core(core)))
                if core.status == 409 && core.code.as_deref() == Some("usage_unsupported") =>
            {
                false
            }
            _ => {
                eprintln!(
                    "nexus-workbench: {} subscription usage did not reach Gateway",
                    self.agent.as_str()
                );
                true
            }
        }
    }
}

impl Run {
    pub(crate) fn call(&mut self, conversation: &str, model: &str, usage: Usage, at: i64) {
        if self.agent == SessionAgent::Antigravity {
            return;
        }
        let record = ApiRequest {
            request_id: format!("{}:{conversation}:{}", self.agent.as_str(), self.next),
            usage,
            observation: Some((model.to_string(), at)),
        };
        self.next += 1;
        let _ = self.sender.send(Turn::Acp(record));
    }

    pub(crate) fn turn_ended(&self, conversation: &str, model: Option<&str>, at: i64) {
        let Some(path) = self.agy_before.as_ref().and_then(|before| before.path(conversation)) else {
            return;
        };
        // Take the turn's high-water mark even while the previous turn's export is still in flight.
        let through = nexus_task::spawn_blocking(move || antigravity_usage::max_idx(&path));
        let _ = self.sender.send(Turn::Antigravity {
            conversation: conversation.to_string(),
            model: model.unwrap_or("unknown").to_string(),
            at,
            through,
        });
    }

    pub(crate) async fn finish(self) {
        let Self { sender, mut worker, .. } = self;
        drop(sender);
        if tokio::time::timeout(DEADLINE, &mut worker).await.is_err() {
            worker.abort();
            let _ = worker.await;
        }
    }
}

fn agy_conversations(spawn: &crate::process::Spawn) -> Option<PathBuf> {
    let home = crate::plan_tier::agy_home(&spawn.env)?;
    let profile = nexus_agents::Agent::Antigravity.entry().profile.dir;
    Some(home.join(profile).join("conversations"))
}

#[cfg(all(test, unix))]
#[path = "subscription_usage_tests.rs"]
mod tests;
