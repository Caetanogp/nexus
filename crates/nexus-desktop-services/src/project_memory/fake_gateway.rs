//! A fake of Gateway's project memory routes for the sync tests: one project, its notes, tombstones, change log and
//! write receipts, as the contract describes them.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use futures::FutureExt;
use futures::future::BoxFuture;
use nexus_client::project_memory as routes;
use serde_json::{Value, json};

use super::{Call, Gateway, Reply, Verb};

pub const PROJECT: &str = "prj_1";

#[derive(Default)]
pub struct State {
    pub enabled: bool,
    pub read: bool,
    pub write: bool,
    pub generation: i64,
    /// Live notes by ID.
    pub notes: BTreeMap<String, Value>,
    /// Deleted notes' last revisions.
    pub tombstones: BTreeMap<String, i64>,
    /// The change feed; cursor `cN` is after its first N entries.
    pub log: Vec<Value>,
    /// Write answers by `Idempotency-Key`.
    pub receipts: HashMap<String, Value>,
    /// The next write commits, then its answer is lost.
    pub lose_next_answer: bool,
    /// The change feed's next answer is 410 with this reason.
    pub reset: Option<&'static str>,
    /// The snapshot fails (503).
    pub snapshot_fails: bool,
    /// The memory routes are not served (an older Gateway).
    pub not_served: bool,
    /// The project is gone for this sign-in (404 `project_not_found`).
    pub gone: bool,
    /// The next this many calls fail (503).
    pub state_fails: u32,
    /// The state route answers this body instead of the state.
    pub state_answer: Option<Value>,
    /// The state route refuses with 409 `project_memory_off`.
    pub state_says_off: bool,
}

pub struct Fake {
    pub state: Mutex<State>,
    pub calls: Mutex<Vec<Call>>,
}

impl Fake {
    pub fn new() -> Fake {
        Fake {
            state: Mutex::new(State {
                enabled: true,
                read: true,
                write: true,
                generation: 1,
                ..State::default()
            }),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn with<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        change(&mut self.state.lock().expect("state"))
    }

    /// Someone else writes a note at the next revision.
    pub fn put_note(&self, id: &str, body: &str) {
        self.with(|state| state.upsert(id, body));
    }

    /// Someone else deletes a note.
    pub fn delete_note(&self, id: &str) {
        self.with(|state| state.delete(id));
    }
}

impl State {
    fn upsert(&mut self, id: &str, body: &str) -> Value {
        let revision = self
            .notes
            .get(id)
            .map_or(0, |note| note["revision"].as_i64().unwrap_or(0))
            + 1;
        let note = json!({"id": id, "projectId": PROJECT, "revision": revision, "title": id, "body": body, "tags": []});
        self.notes.insert(id.into(), note.clone());
        self.log.push(json!({"op": "upsert", "note": note}));
        note
    }

    fn delete(&mut self, id: &str) -> Value {
        let note = self.notes.remove(id).expect("a live note");
        let revision = note["revision"].as_i64().unwrap_or(0) + 1;
        self.tombstones.insert(id.into(), revision);
        let tombstone = json!({"id": id, "projectId": PROJECT, "revision": revision});
        self.log.push(json!({"op": "delete", "tombstone": tombstone}));
        tombstone
    }

    /// Gateway's purge: every note goes, and the generation moves.
    pub fn purge(&mut self) {
        self.notes.clear();
        self.tombstones.clear();
        self.log.clear();
        self.receipts.clear();
        self.generation += 1;
    }

    fn answer(&mut self, call: &Call) -> Result<Reply, String> {
        let base = routes::memory(PROJECT);
        if self.not_served {
            return Ok(refused(404, "not_found", json!({})));
        }
        if self.state_fails > 0 {
            self.state_fails -= 1;
            return Ok(refused(503, "unavailable", json!({})));
        }
        if self.gone {
            return Ok(refused(404, "project_not_found", json!({})));
        }
        if call.verb == Verb::Get && call.path == base && self.state_says_off {
            return Ok(refused(409, "project_memory_off", json!({})));
        }
        if call.verb == Verb::Get
            && call.path == base
            && let Some(body) = self.state_answer.clone()
        {
            return Ok(ok(body));
        }
        if call.verb == Verb::Get && call.path == base {
            let access = json!({"read": self.read, "write": self.write, "admin": false});
            let state = json!({"projectId": PROJECT, "enabled": self.enabled, "generation": self.generation,
                "version": 1, "access": access, "caller": "human"});
            return Ok(ok(state));
        }
        if !self.read {
            return Ok(refused(403, "memory_read_forbidden", json!({})));
        }
        if let Some(query) = call.path.strip_prefix(&format!("{base}/changes?")) {
            if let Some(reason) = self.reset.take() {
                return Ok(refused(410, "memory_reset_required", json!({"reason": reason})));
            }
            if !self.enabled {
                return Ok(refused(409, "project_memory_off", json!({})));
            }
            let from: usize = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("cursor=c"))
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            let changes = self.log.get(from..).unwrap_or_default().to_vec();
            return Ok(ok(json!({"changes": changes, "generation": self.generation,
                "cursor": format!("c{}", self.log.len()), "hasMore": false})));
        }
        if call.path.starts_with(&format!("{base}/snapshot")) {
            if self.snapshot_fails || !self.enabled {
                return Ok(refused(503, "project_memory_unavailable", json!({})));
            }
            let notes: Vec<Value> = self.notes.values().cloned().collect();
            return Ok(ok(json!({"notes": notes, "generation": self.generation,
                "cursor": format!("c{}", self.log.len()), "nextPageToken": null})));
        }
        self.write(call)
    }

    fn write(&mut self, call: &Call) -> Result<Reply, String> {
        let header = |name: &str| {
            call.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.clone())
        };
        let key = header(routes::IDEMPOTENCY_KEY).expect("every write names its key");
        if let Some(receipt) = self.receipts.get(&key) {
            let mut reply = ok(receipt.clone());
            reply.headers.push((routes::REPLAYED.into(), "true".into()));
            return Ok(reply);
        }
        let generation: i64 = header(routes::GENERATION).and_then(|g| g.parse().ok()).unwrap_or(0);
        if generation != self.generation {
            return Ok(refused(
                409,
                "memory_generation_changed",
                json!({"generation": self.generation}),
            ));
        }
        let body: Value = call
            .body
            .as_deref()
            .map_or(Value::Null, |body| serde_json::from_slice(body).expect("json"));
        let id = call.path.rsplit('/').next().unwrap_or_default().to_owned();
        let answer = match call.verb {
            Verb::Post => {
                let id = body["id"].as_str().expect("an id").to_owned();
                self.upsert(&id, body["body"].as_str().unwrap_or_default())
            }
            Verb::Put | Verb::Delete => {
                let expected = header("if-match").and_then(|tag| routes::revision_of(&tag));
                if let Some(&revision) = self.tombstones.get(&id) {
                    return Ok(refused(409, "note_deleted", json!({"revision": revision})));
                }
                let Some(live) = self.notes.get(&id).map(|note| note["revision"].as_i64().unwrap_or(0)) else {
                    return Ok(refused(404, "note_not_found", json!({})));
                };
                if expected != Some(live) {
                    return Ok(refused(412, "version_mismatch", json!({"revision": live})));
                }
                if call.verb == Verb::Put {
                    self.upsert(&id, body["body"].as_str().unwrap_or_default())
                } else {
                    self.delete(&id)
                }
            }
            Verb::Get => return Ok(refused(404, "not_found", json!({}))),
        };
        let receipt = json!({"id": answer["id"], "projectId": PROJECT, "revision": answer["revision"],
            "deleted": call.verb == Verb::Delete, "replayed": true});
        self.receipts.insert(key, receipt);
        if std::mem::take(&mut self.lose_next_answer) {
            return Err("the connection closed".into());
        }
        Ok(ok(answer))
    }
}

fn ok(body: Value) -> Reply {
    Reply {
        status: 200,
        headers: Vec::new(),
        body,
    }
}

fn refused(status: u16, code: &str, details: Value) -> Reply {
    Reply {
        status,
        headers: Vec::new(),
        body: json!({"error": {"code": code, "message": code, "details": details}}),
    }
}

impl Gateway for Fake {
    fn call(&self, call: Call) -> BoxFuture<'_, Result<Reply, String>> {
        self.calls.lock().expect("calls").push(call.clone());
        let answer = self.with(|state| state.answer(&call));
        async move { answer }.boxed()
    }
}
