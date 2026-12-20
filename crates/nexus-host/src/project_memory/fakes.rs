//! A scripted Gateway and an in-memory cache with the contract's rules, for project memory's tests.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use futures::future::BoxFuture;
use nexus_client::project_memory::{Change, Note};
use serde_json::{Value, json};

use super::ports::{Cache, Gateway, Reply, Sent};
use super::request::WriteRequest;

/// Each route answers from its own script, in order. An empty script answers no answer.
#[derive(Default)]
pub(crate) struct FakeGateway {
    pub state: Mutex<VecDeque<Sent>>,
    pub snapshot: Mutex<VecDeque<Sent>>,
    pub changes: Mutex<VecDeque<Sent>>,
    pub write: Mutex<VecDeque<Sent>>,
    /// Every call: the route and its argument (page token, cursor, or the write's key).
    pub calls: Mutex<Vec<(&'static str, Option<String>)>>,
    pub writes: Mutex<Vec<WriteRequest>>,
}

pub(crate) fn ok(body: Value) -> Sent {
    Ok(Reply {
        status: 200,
        code: None,
        body,
        replayed: false,
    })
}

pub(crate) fn replayed(body: Value) -> Sent {
    Ok(Reply {
        status: 200,
        code: None,
        body,
        replayed: true,
    })
}

/// A refusal with the contract's `details`.
pub(crate) fn refused(status: u16, code: &str, details: Value) -> Sent {
    Ok(Reply {
        status,
        code: Some(code.into()),
        body: json!({ "error": { "code": code, "details": details } }),
        replayed: false,
    })
}

pub(crate) fn error(status: u16, code: &str) -> Sent {
    Ok(Reply {
        status,
        code: Some(code.into()),
        body: json!({ "error": { "code": code } }),
        replayed: false,
    })
}

pub(crate) fn note(id: &str, revision: u64, title: &str, body: &str) -> Value {
    json!({ "id": id, "projectId": "prj_1", "revision": revision, "title": title, "body": body, "tags": [] })
}

pub(crate) fn upsert(note: Value) -> Value {
    json!({ "op": "upsert", "note": note })
}

pub(crate) fn delete(id: &str, revision: u64) -> Value {
    json!({ "op": "delete", "tombstone": { "id": id, "revision": revision } })
}

impl FakeGateway {
    pub(crate) fn script(queue: &Mutex<VecDeque<Sent>>, answers: impl IntoIterator<Item = Sent>) {
        queue.lock().expect("script").extend(answers);
    }

    fn next(&self, queue: &Mutex<VecDeque<Sent>>, route: &'static str, argument: Option<String>) -> Sent {
        self.calls.lock().expect("calls").push((route, argument));
        queue
            .lock()
            .expect("script")
            .pop_front()
            .unwrap_or_else(|| Err("no answer scripted".into()))
    }

    pub(crate) fn called(&self, route: &str) -> usize {
        self.calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|(name, _)| *name == route)
            .count()
    }
}

impl Gateway for FakeGateway {
    fn state<'a>(&'a self, _project: &'a str) -> BoxFuture<'a, Sent> {
        Box::pin(async move { self.next(&self.state, "state", None) })
    }

    fn snapshot<'a>(&'a self, _project: &'a str, page: Option<&'a str>) -> BoxFuture<'a, Sent> {
        Box::pin(async move { self.next(&self.snapshot, "snapshot", page.map(String::from)) })
    }

    fn changes<'a>(&'a self, _project: &'a str, cursor: &'a str) -> BoxFuture<'a, Sent> {
        Box::pin(async move { self.next(&self.changes, "changes", Some(cursor.to_string())) })
    }

    fn write<'a>(&'a self, request: &'a WriteRequest) -> BoxFuture<'a, Sent> {
        Box::pin(async move {
            self.writes.lock().expect("writes").push(request.clone());
            self.next(&self.write, "write", Some(request.key.clone()))
        })
    }
}

/// The same fake, shared with the test that scripts it.
impl Gateway for std::sync::Arc<FakeGateway> {
    fn state<'a>(&'a self, project: &'a str) -> BoxFuture<'a, Sent> {
        self.as_ref().state(project)
    }

    fn snapshot<'a>(&'a self, project: &'a str, page: Option<&'a str>) -> BoxFuture<'a, Sent> {
        self.as_ref().snapshot(project, page)
    }

    fn changes<'a>(&'a self, project: &'a str, cursor: &'a str) -> BoxFuture<'a, Sent> {
        self.as_ref().changes(project, cursor)
    }

    fn write<'a>(&'a self, request: &'a WriteRequest) -> BoxFuture<'a, Sent> {
        self.as_ref().write(request)
    }
}

/// A cache the test can read after handing it over.
pub(crate) type SharedCache = std::sync::Arc<Mutex<FakeCache>>;

impl Cache for SharedCache {
    fn fence(&self) -> std::io::Result<i64> {
        self.lock().expect("cache").fence()
    }

    fn cursor(&self) -> std::io::Result<Option<String>> {
        Cache::cursor(&*self.lock().expect("cache"))
    }

    fn notes(&self) -> std::io::Result<Vec<Note>> {
        Cache::notes(&*self.lock().expect("cache"))
    }

    fn apply_snapshot_then_changes(
        &mut self,
        fence: i64,
        notes: &[Note],
        changes: &[Change],
        cursor: &str,
    ) -> std::io::Result<()> {
        self.lock()
            .expect("cache")
            .apply_snapshot_then_changes(fence, notes, changes, cursor)
    }

    fn apply_changes(&mut self, fence: i64, from: &str, changes: &[Change], to: &str) -> std::io::Result<()> {
        self.lock().expect("cache").apply_changes(fence, from, changes, to)
    }

    fn observe_generation(&mut self, generation: u64) -> std::io::Result<()> {
        self.lock().expect("cache").observe_generation(generation)
    }

    fn allow(&mut self, fence: i64, write: bool) -> std::io::Result<()> {
        self.lock().expect("cache").allow(fence, write)
    }

    fn reset(&mut self) -> std::io::Result<()> {
        self.lock().expect("cache").reset()
    }

    fn purge_notes(&mut self) -> std::io::Result<()> {
        self.lock().expect("cache").purge_notes()
    }

    fn instance(&self) -> std::io::Result<String> {
        Ok(FAKE_INSTANCE.into())
    }
}

/// The fake cache's instance, which its versions name.
pub(crate) const FAKE_INSTANCE: &str = "fake-instance";

/// Notes by ID, with the contract's rule: a change applies only with a higher revision.
#[derive(Default)]
pub(crate) struct FakeCache {
    pub notes: BTreeMap<String, Value>,
    pub gone: BTreeMap<String, u64>,
    pub cursor: Option<String>,
    pub fence: i64,
    /// None: no access known. Some(write).
    pub access: Option<bool>,
    /// The memory generation observed last.
    pub generation: Option<u64>,
    /// How many purges (and drops of an old generation's notes) fail before one succeeds.
    pub purges_failing: usize,
    /// The cache file cannot be named.
    pub no_instance: bool,
    /// How many times the notes were read.
    pub note_reads: std::sync::atomic::AtomicUsize,
}

fn stale() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "stale")
}

impl FakeCache {
    fn current(&self, fence: i64) -> std::io::Result<()> {
        if fence == self.fence { Ok(()) } else { Err(stale()) }
    }

    fn drop_notes(&mut self) {
        // The generation stays, as in the shared cache.
        let (fence, generation) = (self.fence + 1, self.generation);
        *self = Self {
            fence,
            generation,
            ..Self::default()
        };
    }

    fn apply(&mut self, change: &Value) {
        let (id, revision, live) = match change["op"].as_str() {
            Some("upsert") => (&change["note"]["id"], &change["note"]["revision"], true),
            _ => (&change["tombstone"]["id"], &change["tombstone"]["revision"], false),
        };
        let (Some(id), Some(revision)) = (id.as_str(), revision.as_u64()) else {
            return;
        };
        let held = self.notes.get(id).and_then(|note| note["revision"].as_u64());
        if held
            .max(self.gone.get(id).copied())
            .is_some_and(|held| held >= revision)
        {
            return;
        }
        if live {
            self.notes.insert(id.into(), change["note"].clone());
        } else {
            self.notes.remove(id);
            self.gone.insert(id.into(), revision);
        }
    }

    pub(crate) fn texts(&self) -> Vec<String> {
        self.notes
            .values()
            .filter_map(|note| note["body"].as_str().map(String::from))
            .collect()
    }
}

impl Cache for FakeCache {
    fn fence(&self) -> std::io::Result<i64> {
        Ok(self.fence)
    }

    fn cursor(&self) -> std::io::Result<Option<String>> {
        Ok(self.cursor.clone())
    }

    /// As the shared cache: nothing shows without access.
    fn notes(&self) -> std::io::Result<Vec<Note>> {
        self.note_reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.access.is_none() {
            return Ok(Vec::new());
        }
        Ok(self
            .notes
            .values()
            .map(|note| serde_json::from_value(note.clone()).expect("a note"))
            .collect())
    }

    fn apply_snapshot_then_changes(
        &mut self,
        fence: i64,
        notes: &[Note],
        changes: &[Change],
        cursor: &str,
    ) -> std::io::Result<()> {
        self.current(fence)?;
        self.notes.clear();
        self.gone.clear();
        for note in notes {
            self.apply(&upsert(json!(note)));
        }
        for change in changes {
            self.apply(&json!(change));
        }
        self.cursor = Some(cursor.into());
        Ok(())
    }

    fn apply_changes(&mut self, fence: i64, from: &str, changes: &[Change], to: &str) -> std::io::Result<()> {
        self.current(fence)?;
        if self.cursor.as_deref() != Some(from) {
            return Err(stale());
        }
        for change in changes {
            self.apply(&json!(change));
        }
        self.cursor = Some(to.into());
        Ok(())
    }

    fn observe_generation(&mut self, generation: u64) -> std::io::Result<()> {
        if self.generation.is_some_and(|known| known >= generation) {
            return Ok(());
        }
        if self.generation.is_some() {
            // Dropping the old generation's notes is a purge: it fails as one does.
            if self.purges_failing > 0 {
                self.purges_failing -= 1;
                return Err(std::io::Error::other("the disk refused"));
            }
            let access = self.access;
            self.drop_notes();
            self.access = access;
        }
        self.generation = Some(generation);
        Ok(())
    }

    fn allow(&mut self, fence: i64, write: bool) -> std::io::Result<()> {
        self.current(fence)?;
        self.access = Some(write);
        Ok(())
    }

    fn reset(&mut self) -> std::io::Result<()> {
        let access = self.access;
        self.drop_notes();
        self.access = access;
        Ok(())
    }

    fn instance(&self) -> std::io::Result<String> {
        if self.no_instance {
            return Err(std::io::Error::other("no instance"));
        }
        Ok(FAKE_INSTANCE.into())
    }

    fn purge_notes(&mut self) -> std::io::Result<()> {
        if self.purges_failing > 0 {
            self.purges_failing -= 1;
            return Err(std::io::Error::other("the disk refused"));
        }
        self.drop_notes();
        Ok(())
    }
}
