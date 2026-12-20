use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt};
use nexus_remote::machine::Status;
use nexus_task::SpawnBoxed;
use nexus_workbench::session_results::snapshot::{self, Failure, Reply, Request};
use serde_json::Value;

use super::{CALL_LIMIT, Runs, Settled, settle};
use crate::services::browser_calls::Guard;

/// A result read stays on the same runner or named machine.
pub struct ResultReader {
    runs: Runs,
    current: Guard,
}

impl Runs {
    pub fn result_reader(&self, current: Guard) -> Result<ResultReader, Failure> {
        if let Self::There(relay) = self
            && relay
                .machines
                .remote(&relay.machine)
                .is_ok_and(|remote| matches!(remote.status(), Status::NeedsUpdate { .. }))
        {
            return Err(Failure::UpdateRequired);
        }
        Ok(ResultReader {
            runs: self.clone(),
            current,
        })
    }
}

impl ResultReader {
    pub fn snapshot(&self, request: Request) -> BoxFuture<'static, Reply> {
        let args = serde_json::to_value(request).expect("Result snapshot request serializes");
        let read = self.read(args);
        #[cfg(any(test, feature = "test-support"))]
        if matches!(&self.runs, Runs::There(relay) if relay.calls.is_some()) {
            return super::settle_here(read, decode);
        }
        let settled = settle(read, Some(CALL_LIMIT), |answer| answer);
        let (send, receive) = oneshot::channel();
        crate::code_run::runtime().spawn_boxed(async move {
            let _ = send.send(decode(settled.await.unwrap_or(Settled::Lost)));
        });
        async move { receive.await.unwrap_or(Err(Failure::Retryable)) }.boxed()
    }

    fn read(&self, args: Value) -> oneshot::Receiver<Result<Value, String>> {
        let current = self.current.clone();
        match &self.runs {
            Runs::Here(runner) => runner.git(move |api| async move { api.result_snapshot(args, &*current).await }),
            Runs::There(relay) if current() => relay.request(snapshot::CALL, args),
            Runs::There(_) => {
                let (send, receive) = oneshot::channel();
                let _ = send.send(Err("The result's original source is unavailable.".into()));
                receive
            }
        }
    }
}

fn decode(answer: Settled) -> Reply {
    match answer {
        Settled::Answered(Ok(value)) => {
            let answer = serde_json::from_value::<Reply>(value).unwrap_or(Err(Failure::Unavailable))?;
            match answer {
                snapshot::Answer::Body(ref body) if !body.matches_digest() => Err(Failure::Unavailable),
                answer => Ok(answer),
            }
        }
        Settled::Answered(Err(error)) if error == nexus_cloud::desktop::ASLEEP => Err(Failure::Asleep),
        Settled::Answered(Err(error)) => Err(snapshot::transport_failure(&error)),
        Settled::Lost | Settled::TimedOut => Err(Failure::Retryable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::tests::{Fake, machines, settings, until};
    use crate::runs::Relay;
    use std::rc::Rc;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::Duration;

    #[tokio::test]
    async fn a_local_runner_fetches_the_snapshot_and_invalidates_it_after_child_rewind() {
        use nexus_workbench::{
            event::{Sender, SessionAgent, TurnStatus, WbEvent},
            linked::results::{RESULTS_HEADER, ResultStatus, SessionResult, cut_message},
            store::{Store, ThreadRecord},
        };
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let (runner, _events) = crate::code_run::test_runner(dir.path().into(), "scope");
        let store = Store::open(&dir.path().join("workbench.sqlite3")).unwrap();
        let at = nexus_workbench::now_ms();
        let project = store.add_project(dir.path(), at).unwrap();
        for (id, parent) in [("parent", None), ("child", Some("parent"))] {
            let summary = serde_json::from_value(json!({
                "id": id, "projectId": project.id, "title": id, "agent": "codex", "permissionMode": "default",
                "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [], "model": null,
                "contextTokens": null, "contextWindow": null, "createdAt": at, "updatedAt": at, "archived": false,
                "parentThreadId": parent, "orchestration": true
            }))
            .unwrap();
            store
                .insert_thread(&ThreadRecord {
                    summary,
                    native_id: format!("native-{id}"),
                    native_started: false,
                    scope: "scope".into(),
                    fork_from: None,
                    seed: None,
                    automatic_title: false,
                    delivered_seq: 0,
                    halt: None,
                })
                .unwrap();
        }
        let append = |thread, event| store.append(thread, at, &event).unwrap().seq;
        let message = |from: &str, text: String| WbEvent::User {
            text,
            images: vec![],
            inbox_ids: vec![],
            from: Some(Sender::Session {
                thread_id: from.into(),
                title: from.into(),
            }),
        };
        let text = "line & 🙂\n".repeat(1_000);
        let rewind = append(
            "child",
            WbEvent::User {
                text: "Earlier instruction".into(),
                images: vec![],
                inbox_ids: vec![],
                from: None,
            },
        );
        append(
            "child",
            WbEvent::TurnStart {
                turn_id: "earlier".into(),
            },
        );
        append("child", WbEvent::Read { seq: rewind });
        append(
            "child",
            WbEvent::TurnEnd {
                turn_id: "earlier".into(),
                status: TurnStatus::Completed,
                cost_usd: None,
                duration_ms: 0,
                error: None,
                cursor: None,
            },
        );
        append("child", message("parent", "Write a result".into()));
        append("child", WbEvent::TurnStart { turn_id: "turn".into() });
        append(
            "child",
            WbEvent::Text {
                id: "answer".into(),
                text: text.clone(),
                parent: None,
            },
        );
        let seq = append(
            "child",
            WbEvent::TurnEnd {
                turn_id: "turn".into(),
                status: TurnStatus::Completed,
                cost_usd: None,
                duration_ms: 0,
                error: None,
                cursor: None,
            },
        );
        let result = SessionResult {
            session_id: "child".into(),
            title: "child".into(),
            agent: SessionAgent::Codex,
            status: ResultStatus::Completed,
            last_message: cut_message(&text),
            availability: Default::default(),
            cost_usd: 0.0,
            branch: None,
            base: None,
            changes: None,
            tests: None,
            seq,
        };
        let row = append(
            "parent",
            message("child", format!("{RESULTS_HEADER}\n{}", result.frame())),
        );
        append("parent", WbEvent::Read { seq: row });

        let runner = Rc::new(runner);
        let runs = Runs::Here(runner.clone());
        let reader = runs.result_reader(runner.source_guard()).unwrap();
        let revision = runs.result_revision("child", seq);
        let mut request = Request {
            thread_id: "parent".into(),
            child_id: "child".into(),
            turn_end_seq: seq.try_into().unwrap(),
            expected: None,
        };
        let snapshot::Answer::Body(body) = reader.snapshot(request.clone()).await.unwrap() else {
            panic!("expected a complete snapshot");
        };
        assert_eq!(body.text, text);
        request.expected = Some(body.digest);
        assert_eq!(reader.snapshot(request.clone()).await, Ok(snapshot::Answer::Confirmed));
        store.set_halt("parent", Some("person")).unwrap();
        assert_eq!(reader.snapshot(request.clone()).await, Err(Failure::Halted));
        store.set_halt("parent", None).unwrap();
        assert_eq!(reader.snapshot(request.clone()).await, Ok(snapshot::Answer::Confirmed));
        runner
            .git(move |api| async move { api.rewind_message("child", rewind).await })
            .await
            .unwrap()
            .unwrap();
        assert!(!revision());
        assert_eq!(reader.snapshot(request).await, Err(Failure::Unavailable));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_child_revert_invalidates_only_its_removed_turns_through_the_relay() {
        use serde_json::json;

        let fake = Fake::new(nexus_workbench::api::PROTOCOL);
        let machines = machines(&fake);
        machines.sync(&settings(&[("m1", "me@box")]));
        until("connected", || machines.connected_as("m1").is_some()).await;
        let kept = machines.result_revision("m1", "child", 5);
        let cut = machines.result_revision("m1", "child", 7);
        let other = machines.result_revision("m2", "child", 7);
        let ordering = machines.result_revision("m1", "marker", 7);
        let parent_delivery = machines.result_revision("m1", "parent", 7);
        let other_delivery = machines.result_revision("m2", "parent", 7);
        let push = |thread, seq, event| {
            fake.push(
                "wb:event",
                json!({ "threadId": thread, "seq": seq, "at": seq, "event": event }),
            );
        };
        push("child", 8, json!({ "kind": "read", "seq": 7 }));
        push("marker", 9, json!({ "kind": "revert", "turn": 5, "files": 0 }));
        until("ordinary append handled", || !ordering()).await;
        assert!(cut());
        push("child", 9, json!({ "kind": "revert", "turn": 5, "files": 0 }));
        until("unfollowed child revert handled", || !cut()).await;
        assert!(kept());
        assert!(other());
        assert!(parent_delivery());
        push("parent", 9, json!({ "kind": "rewind", "before": 7 }));
        until("parent delivery revoked", || !parent_delivery()).await;
        assert!(other_delivery());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_result_snapshot_maps_an_old_host_and_refuses_a_revoked_machine_source() {
        let fake = Fake::new(nexus_workbench::api::PROTOCOL);
        let machines = machines(&fake);
        machines.sync(&settings(&[("m1", "me@box")]));
        until("connected", || machines.connected_as("m1").is_some()).await;
        let (send, _events) = futures::channel::mpsc::unbounded();
        let runs = Runs::There(Relay::new("m1".into(), machines, send));
        let valid = Arc::new(AtomicBool::new(true));
        let proof = valid.clone();
        let reader = runs
            .result_reader(Arc::new(move || proof.load(Ordering::SeqCst)))
            .unwrap();
        let request = Request {
            thread_id: "parent".into(),
            child_id: "child".into(),
            turn_end_seq: 22.try_into().unwrap(),
            expected: None,
        };
        assert_eq!(reader.snapshot(request.clone()).await, Err(Failure::UpdateRequired));
        valid.store(false, Ordering::SeqCst);
        assert_eq!(reader.snapshot(request).await, Err(Failure::Retryable));
        assert_eq!(fake.host.lock().unwrap().result_reads, 1);
    }

    #[tokio::test]
    async fn a_result_snapshot_transport_timeout_allows_an_explicit_retry() {
        let (_send, read) = oneshot::channel();
        assert_eq!(
            settle(read, Some(Duration::from_millis(1)), decode).await.unwrap(),
            Err(Failure::Retryable)
        );
    }
}
