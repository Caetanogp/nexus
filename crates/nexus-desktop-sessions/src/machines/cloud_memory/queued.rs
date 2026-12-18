//! The note changes a cloud machine kept while no app was connected (`host_memory_changes`). At each connect, before
//! the fresh copy goes, this build takes them oldest first and writes each one to the person's own store
//! (`Store::apply_queued`). It tells the machine it is done with a change only after the store has it, or left it out.
//! The store remembers what it applied, so a link that drops between the two applies nothing twice.
//!
//! The changes of another organization's machine wait. So does every change from the first one that could not be
//! judged: they keep their order for the next connect. The log names a change by its id, never by its words.

use std::future::Future;
use std::path::Path;

use nexus_agent_memory::{Applied, QueuedChange, Store};
use nexus_workbench::provision::MEMORY_CHANGES_CALL;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{machine_repository, repository_of, sharing_here};
use crate::machines::Machines;

/// The machine's answer: its organization, and the oldest change that waits.
#[derive(Deserialize)]
struct Waiting {
    scope: String,
    #[serde(default)]
    next: Option<QueuedChange>,
}

/// Takes the changes of a machine of organization `scope` until none waits: `call` is `host_memory_changes`, and
/// `apply` writes one change here. Answers the ids of the changes that were left out, and why.
async fn take<Answer, Written>(
    scope: &str,
    call: impl Fn(Value) -> Answer,
    apply: impl Fn(QueuedChange) -> Written,
) -> Result<Vec<String>, String>
where
    Answer: Future<Output = Result<Value, String>>,
    Written: Future<Output = Result<Applied, String>>,
{
    let (mut done, mut left_out) = (None, Vec::new());
    loop {
        let answer = call(json!({ "done": done })).await?;
        let waiting: Waiting = serde_json::from_value(answer).map_err(|error| error.to_string())?;
        let Some(change) = waiting.next else {
            return Ok(left_out);
        };
        if waiting.scope != scope {
            return Err("the machine is another organization's".into());
        }
        if done == Some(change.id) {
            return Err("the machine did not let go of a change".into());
        }
        let id = change.id;
        if let Applied::LeftOut(why) = apply(change).await? {
            left_out.push(format!("{id}: {why}"));
        }
        done = Some(id);
    }
}

impl Machines {
    /// Takes what cloud machine `machine` kept. An older host keeps nothing: it does not know the call.
    pub(super) async fn take_queued_notes(&self, machine: &str) {
        let Some(tools) = self.server_tools.lock().ok().and_then(|held| held.tools()) else {
            return;
        };
        let data = tools.data.as_path();
        let taken = take(
            &(tools.scope)(),
            |args| async move { Ok(self.caller(machine)?.call(MEMORY_CHANGES_CALL, args).await?) },
            |change| self.apply_here(machine, data, change),
        )
        .await;
        match taken {
            Ok(left_out) => {
                for change in left_out {
                    eprintln!("nexus-desktop-gpui: {machine}'s note change was left out: {change}");
                }
            }
            Err(error) => eprintln!("nexus-desktop-gpui: {machine}'s kept note changes were not all taken: {error}"),
        }
    }

    /// Writes `change` to this computer's notes, for its session's repository. A session that is gone from the machine
    /// leaves the machine's repository.
    async fn apply_here(&self, machine: &str, data: &Path, change: QueuedChange) -> Result<Applied, String> {
        let repository = self
            .with_server(machine, |server| match server.threads.get(&change.session) {
                Some(thread) => repository_of(&server.projects, thread),
                None => machine_repository(&server.projects, server.threads.values()),
            })
            .flatten();
        let data = data.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let sharing = sharing_here(&data, repository.as_ref());
            Store::local()?.apply_queued(&change, repository.as_ref(), sharing)
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::future::{Ready, ready};
    use std::sync::Mutex;

    use nexus_agent_memory::{ChangeQueue, Scope, Sharing, Source};

    use super::*;

    fn remember(text: &str) -> QueuedChange {
        QueuedChange::from_call("remember", &json!({ "text": text }), &[], None, ("claude", "t1")).expect("a change")
    }

    /// The machine's `host_memory_changes`, on its queue. The call numbered `drop_at` is done there, and its answer is
    /// lost with the link.
    struct Machine {
        queue: ChangeQueue,
        calls: Mutex<usize>,
        drop_at: Option<usize>,
    }

    impl Machine {
        async fn answer(&self, args: Value) -> Result<Value, String> {
            let call = {
                let mut calls = self.calls.lock().expect("calls");
                *calls += 1;
                *calls
            };
            if let Some(done) = args["done"].as_str() {
                self.queue.done(done.parse().expect("an id")).expect("removed");
            }
            if self.drop_at == Some(call) {
                return Err("the link dropped".into());
            }
            let next = self.queue.changes().expect("read").into_iter().next();
            Ok(json!({ "scope": "gw|acme", "next": next }))
        }
    }

    #[tokio::test]
    async fn every_kept_change_lands_once_whenever_the_link_drops() {
        // No drop, then a drop at each call of the first try.
        for drop_at in [None, Some(1), Some(2), Some(3), Some(4)] {
            let tmp = tempfile::tempdir().expect("a folder");
            let store = Store::new(tmp.path().join("memory"));
            store.set_enabled(true).expect("memory on");
            let queue = ChangeQueue::new(tmp.path().join("queue.json"));
            for text in ["one", "two", "three"] {
                queue.push(remember(text)).expect("kept");
            }
            let apply = |change: QueuedChange| {
                let applied = store.apply_queued(&change, None, Sharing::Shared);
                ready(applied.map_err(|error| error.to_string()))
            };
            let mut machine = Machine {
                queue: queue.clone(),
                calls: Mutex::new(0),
                drop_at,
            };
            let first = take("gw|acme", |args| machine.answer(args), apply).await;
            assert_eq!(first.is_err(), drop_at.is_some());
            machine.drop_at = None;
            let second = take("gw|acme", |args| machine.answer(args), apply).await;
            assert_eq!(second, Ok(Vec::new()));
            assert!(queue.changes().expect("read").is_empty());
            let mut saved: Vec<String> = store
                .all_entries()
                .expect("read")
                .entries
                .into_iter()
                .map(|note| note.text)
                .collect();
            saved.sort();
            assert_eq!(saved, ["one", "three", "two"], "{drop_at:?}");
        }
    }

    #[tokio::test]
    async fn changes_wait_when_they_are_not_this_apps_or_could_not_be_judged() {
        let tmp = tempfile::tempdir().expect("a folder");
        let machine = Machine {
            queue: ChangeQueue::new(tmp.path().join("queue.json")),
            calls: Mutex::new(0),
            drop_at: None,
        };
        machine.queue.push(remember("wait")).expect("kept");
        let never = |_: QueuedChange| -> Ready<Result<Applied, String>> { panic!("another organization's change") };
        let other = take("gw|other", |args| machine.answer(args), never).await;
        assert!(other.is_err());
        let broken = |_: QueuedChange| ready(Err("the disk is full".to_string()));
        let failed = take("gw|acme", |args| machine.answer(args), broken).await;
        assert_eq!(failed, Err("the disk is full".into()));
        assert_eq!(machine.queue.changes().expect("read").len(), 1);
        // An older host does not know the call: nothing is taken, and the connect goes on.
        let old = take("gw|acme", |_| ready(Err("Unknown command".to_string())), broken).await;
        assert!(old.is_err());
    }

    #[tokio::test]
    async fn a_change_the_person_overtook_is_left_out_and_does_not_hold_the_rest() {
        let tmp = tempfile::tempdir().expect("a folder");
        let store = Store::new(tmp.path().join("memory"));
        store.set_enabled(true).expect("memory on");
        let note = store.remember(Scope::Shared, Source::Person, "Theirs").expect("a note");
        let seen = store.all_entries().expect("read").entries;
        let edit = json!({ "id": note.id, "text": "Agent's" });
        let edit = QueuedChange::from_call("edit", &edit, &seen, None, ("claude", "t1")).expect("a change");
        store.edit_by_id(note.id, "Theirs, changed").expect("edited");
        let machine = Machine {
            queue: ChangeQueue::new(tmp.path().join("queue.json")),
            calls: Mutex::new(0),
            drop_at: None,
        };
        machine.queue.push(edit.clone()).expect("kept");
        machine.queue.push(remember("Next")).expect("kept");
        let apply = |change: QueuedChange| {
            let applied = store.apply_queued(&change, None, Sharing::Shared);
            ready(applied.map_err(|error| error.to_string()))
        };
        let left_out = take("gw|acme", |args| machine.answer(args), apply)
            .await
            .expect("taken");
        assert_eq!(left_out.len(), 1);
        assert!(left_out[0].starts_with(&edit.id.to_string()), "{left_out:?}");
        assert!(!left_out[0].contains("Agent's"), "{left_out:?}");
        let mut saved: Vec<String> = store
            .all_entries()
            .expect("read")
            .entries
            .into_iter()
            .map(|note| note.text)
            .collect();
        saved.sort();
        assert_eq!(saved, ["Next", "Theirs, changed"]);
    }
}
