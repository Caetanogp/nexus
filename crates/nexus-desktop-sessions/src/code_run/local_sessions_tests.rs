use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use futures::future::BoxFuture;
use nexus_workbench::{
    Emit, Host, Launch, LaunchRequest, ProcessEnd,
    acp_profile::LocalScope,
    api::Api,
    event::{TurnStatus, Usage, WbEvent},
    process::Spawn,
};

use super::*;
use crate::code_run::{
    GpuiHost, GpuiMachine,
    acp_runs::tests::{SessionFixture, wait_until},
};

/// Run the existing ACP peer through Antigravity's built-in protocol and the normal Workbench runtime.
struct PeerHost(Arc<GpuiHost>);

impl Host for PeerHost {
    fn launch(&self, request: LaunchRequest) -> BoxFuture<'static, Result<Launch, String>> {
        assert_eq!(request.agent, SessionAgent::Antigravity);
        let program = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexus-workbench/tests/fixtures/acp/load")
            .canonicalize()
            .unwrap();
        let path = std::env::var("PATH").unwrap();
        Box::pin(async move {
            Ok(Launch {
                spawn: Spawn {
                    program,
                    args: vec!["--stdio".into()],
                    env: [
                        ("PATH".into(), path),
                        ("HOME".into(), request.cwd.display().to_string()),
                    ]
                    .into(),
                    cwd: request.cwd,
                },
                attribution: None,
                nexus_session: None,
                subscription_usage: None,
                local_run: None,
                local_provider: None,
                model: None,
                session_mcp: Default::default(),
            })
        })
    }

    fn with_local_acp_owner(&self, action: &mut dyn FnMut(&str, LocalScope)) -> Result<(), String> {
        self.0.local_acp_owner(action)
    }

    fn with_local_acp_publication(&self, action: &mut dyn FnMut(&str, LocalScope)) -> Result<(), String> {
        self.0.local_acp_publication(action)
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        panic!("the fixture must not use Gateway")
    }

    fn price(&self, _: &str, _: &Usage) -> Option<f64> {
        None
    }

    fn emit(&self, _: Emit) {}
}

struct Pair {
    fixture: SessionFixture,
    layer: LocalSessions,
    service: Arc<AtomicBool>,
    builtin: LocalSession,
    custom: LocalSession,
}

impl Pair {
    async fn new() -> Self {
        let fixture = SessionFixture::with_host(|host| Arc::new(PeerHost(host))).await;
        let machine = Arc::new(GpuiMachine {
            host: fixture.bound.host.clone(),
            home: fixture.bound.dir.path().into(),
        });
        let engine = Engine::here(Arc::new(Api::new(fixture.bound.wb.clone(), machine)));
        let service = Arc::new(AtomicBool::new(false));
        let keep_running = {
            let service = service.clone();
            Arc::new(move || service.load(Ordering::SeqCst))
        };
        let layer = LocalSessions::new(engine, Some(fixture.runner.clone()), keep_running);
        assert!(fixture.runner.check_sidebar_admission(layer.keep_running.as_ref()));
        let builtin_identity = SessionIdentity::new(SessionAgent::Antigravity, None).unwrap();
        let custom_identity = SessionIdentity::Acp(fixture.approve("load", false).await);
        let builtin = layer
            .start(
                builtin_identity,
                start_args(SessionAgent::Antigravity, &fixture.project),
                None,
                None,
                None,
            )
            .await
            .expect("start the built-in agent");
        let custom = layer
            .start(
                custom_identity,
                start_args(SessionAgent::Acp, &fixture.project),
                None,
                None,
                None,
            )
            .await
            .expect("start the custom agent");
        let pair = Self {
            fixture,
            layer,
            service,
            builtin,
            custom,
        };
        for id in pair.ids() {
            pair.allow(id, 0).await;
            pair.turn(id, 0, TurnStatus::Completed).await;
        }
        pair
    }

    fn db_path(&self) -> std::path::PathBuf {
        self.fixture.bound.dir.path().join(nexus_workbench::reader::STORE_FILE)
    }

    fn sidebar_reader(&self) -> crate::code::CodeReader {
        crate::code::CodeStore::open_in(self.fixture.bound.dir.path(), self.fixture.bound.host.scope())
            .unwrap()
            .unwrap()
            .reader()
    }

    fn ids(&self) -> [&str; 2] {
        [&self.builtin.summary.id, &self.custom.summary.id]
    }

    async fn turn(&self, id: &str, after: i64, wanted: TurnStatus) {
        let turn = async {
            loop {
                let events = self.layer.events(id.into(), after).await.unwrap();
                if let Some(end) = events.iter().find_map(|row| match &row.event {
                    WbEvent::TurnEnd { status, .. } => Some(*status),
                    _ => None,
                }) {
                    assert_eq!(end, wanted, "session {id}: {events:#?}");
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        if tokio::time::timeout(std::time::Duration::from_secs(10), turn)
            .await
            .is_err()
        {
            panic!(
                "session {id} did not end its turn: {:#?}",
                self.layer.events(id.into(), after).await.unwrap()
            );
        }
    }

    async fn allow(&self, id: &str, after: i64) {
        if id == self.custom.summary.id {
            // Wait for the peer's approval to become answerable, then read it through the transcript.
            self.fixture.ask(id).await;
        }
        let request = wait_until(|| async {
            self.layer
                .events(id.into(), after)
                .await
                .unwrap()
                .into_iter()
                .find_map(|row| match row.event {
                    WbEvent::Approval { request_id, .. } => Some(request_id),
                    _ => None,
                })
        })
        .await;
        self.layer
            .approve(id.into(), request, Decision::Allow, None, None, None)
            .await
            .unwrap();
    }

    async fn send(&self, id: &str, text: &str) {
        self.layer.send(id, text, &Draft::default(), false, None).await.unwrap();
    }

    async fn update(&self, id: &str, args: UpdateArgs) -> ThreadSummary {
        self.layer
            .update(UpdateArgs {
                thread_id: id.into(),
                ..args
            })
            .await
            .unwrap()
            .summary
    }

    async fn finish(self) {
        self.fixture.bound.wb.shutdown().await;
        self.fixture.bound.wb.drain_local_acp().await;
    }
}

fn start_args(agent: SessionAgent, project: &str) -> CreateArgs {
    CreateArgs {
        request_id: None,
        project_id: project.into(),
        agent: agent.as_str().into(),
        model: None,
        permission_mode: PermissionMode::Default.as_str().into(),
        effort: None,
        fast: None,
        via: Via::Subscription.as_str().into(),
        provider: None,
        text: "ask".into(),
        images: Vec::new(),
        files: Vec::new(),
        worktree: None,
        orchestration: None,
        name: None,
    }
}

#[tokio::test]
async fn list_includes_both_agents_in_the_project() {
    let pair = Pair::new().await;
    let sessions = pair.layer.list().await.unwrap();
    assert_eq!(sessions.len(), 2);
    for id in pair.ids() {
        let row = sessions.iter().find(|row| row.summary.id == id).unwrap();
        assert_eq!(row.summary.project_id, pair.fixture.project);
    }
    pair.finish().await;
}

#[tokio::test]
async fn list_preserves_the_builtin_prefix_when_custom_activity_is_newer() {
    let pair = Pair::new().await;
    let id = &pair.builtin.summary.id;
    let store = nexus_workbench::store::Store::open(&pair.db_path()).unwrap();
    let mut older = store.thread(id).unwrap().unwrap();
    older.summary.id = "t_older".into();
    older.summary.updated_at -= 1;
    store.insert_thread(&older).unwrap();
    let db = rusqlite::Connection::open(pair.db_path()).unwrap();
    db.execute("update custom_threads set updated_at=?1", [i64::MAX])
        .unwrap();

    let (builtins, _, _) = pair.layer.engine.sessions().await.unwrap();
    assert_eq!(builtins.len(), 2);
    let listed = pair.layer.list().await.unwrap();
    assert_eq!(listed.len(), 3);
    for (actual, builtin) in listed.iter().zip(builtins) {
        assert_eq!(actual.summary.id, builtin.id);
    }
    pair.finish().await;
}

#[tokio::test]
async fn sidebar_projects_keep_the_builtin_rows_in_order() {
    let pair = Pair::new().await;
    let builtin = &pair.builtin.summary.id;
    let store = nexus_workbench::store::Store::open(&pair.db_path()).unwrap();
    let mut newer = store.thread(builtin).unwrap().unwrap();
    newer.summary.id = "t_newer".into();
    newer.summary.title = "A newer built-in".into();
    newer.summary.pinned = true;
    store.insert_thread(&newer).unwrap();

    let reader = pair.sidebar_reader();
    let (without, archived_without) = reader.overview();
    let (with, archived_with) = reader.sidebar_overview(Some(&pair.layer)).await;
    let mut with = with.unwrap();
    let rows = &mut with.iter_mut().find(|p| p.id == pair.fixture.project).unwrap().sessions;
    let custom = rows.remove(rows.iter().position(|row| row.id == pair.custom.summary.id).unwrap());
    assert_eq!(custom.title, pair.custom.summary.title);
    assert_eq!(custom.profile_name.as_deref(), Some("load"));
    assert_eq!(with, without.unwrap());
    assert_eq!(archived_with.unwrap(), archived_without.unwrap());
    pair.finish().await;
}

#[tokio::test]
async fn sidebar_reads_a_custom_session_created_after_the_first_read() {
    let pair = Pair::new().await;
    let reader = pair.sidebar_reader();
    let profile = pair.fixture.approve("load", false).await;
    let (before, _) = reader.sidebar_overview(Some(&pair.layer)).await;
    let history = pair.fixture.bound.wb.local_acp_history_changes();
    let id = pair.fixture.start(profile, "New custom session").await;
    assert!(history.has_changed().unwrap());
    let (after, _) = reader.sidebar_overview(Some(&pair.layer)).await;
    let count = |projects: Vec<crate::code::CodeProject>| {
        projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter(|row| row.id == id)
            .count()
    };
    assert_eq!(count(before.unwrap()), 0);
    assert_eq!(count(after.unwrap()), 1);
    pair.finish().await;
}

#[tokio::test]
async fn sidebar_commands_pin_rename_archive_and_delete_custom_history() {
    let pair = Pair::new().await;
    let helper_data = tempfile::tempdir().unwrap();
    let (mut runner, _) = crate::code_run::test_runner(helper_data.path().into(), &pair.fixture.bound.host.scope());
    runner.api = pair.layer.engine.clone();
    runner.host = pair.fixture.bound.host.clone();
    runner.runtime = tokio::runtime::Handle::current();
    let runs = crate::runs::Runs::Here(std::rc::Rc::new(runner));
    let reader = pair.sidebar_reader();
    let id = &pair.custom.summary.id;
    for args in [
        UpdateArgs {
            pinned: Some(true),
            ..UpdateArgs::default()
        },
        UpdateArgs {
            title: Some("A new title".into()),
            ..UpdateArgs::default()
        },
    ] {
        runs.update_session(UpdateArgs {
            thread_id: id.clone(),
            ..args.clone()
        });
        wait_until(|| async {
            let (projects, _) = reader.sidebar_overview(Some(&pair.layer)).await;
            projects.unwrap().into_iter().flat_map(|p| p.sessions).find(|row| {
                &row.id == id
                    && if args.pinned.is_some() {
                        row.pinned
                    } else {
                        Some(&row.title) == args.title.as_ref()
                    }
            })
        })
        .await;
    }

    let db = rusqlite::Connection::open(pair.db_path()).unwrap();
    db.execute("update custom_threads set profile='unreadable' where id=?1", [id])
        .unwrap();
    runs.update_session_answer(UpdateArgs {
        thread_id: id.clone(),
        pinned: Some(false),
        ..UpdateArgs::default()
    })
    .await
    .unwrap()
    .unwrap();
    let (projects, _) = reader.sidebar_overview(Some(&pair.layer)).await;
    let row = projects
        .unwrap()
        .into_iter()
        .flat_map(|p| p.sessions)
        .find(|row| &row.id == id)
        .unwrap();
    assert_eq!(row.profile_name.as_deref(), Some("Unreadable ACP profile"));
    runs.update_session_answer(UpdateArgs {
        thread_id: id.clone(),
        archived: Some(true),
        ..UpdateArgs::default()
    })
    .await
    .unwrap()
    .unwrap();
    let (_, archive) = reader.sidebar_overview(Some(&pair.layer)).await;
    assert!(archive.unwrap().iter().any(|row| &row.id == id));
    runs.delete_session_answer(id, false).await.unwrap().unwrap();
    let (_, archive) = reader.sidebar_overview(Some(&pair.layer)).await;
    assert!(archive.unwrap().iter().all(|row| &row.id != id));
    pair.finish().await;
    drop(runs);
}

#[tokio::test]
async fn the_builtin_list_survives_a_custom_store_read_error() {
    let pair = Pair::new().await;
    let db = rusqlite::Connection::open(pair.db_path()).unwrap();
    db.execute("alter table custom_threads rename to unreadable_threads", [])
        .unwrap();
    assert!(pair.fixture.runner.threads().await.is_err());
    let listed = pair.layer.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].summary.id, pair.builtin.summary.id);
    db.execute("alter table unreadable_threads rename to custom_threads", [])
        .unwrap();
    pair.finish().await;
}

#[tokio::test]
async fn a_session_with_an_unreadable_profile_remains_manageable() {
    let pair = Pair::new().await;
    let id = &pair.custom.summary.id;
    let db = rusqlite::Connection::open(pair.db_path()).unwrap();
    db.execute("update custom_threads set profile='unreadable' where id=?1", [id])
        .unwrap();
    let listed = pair.layer.list().await.unwrap();
    let row = listed.iter().find(|row| &row.summary.id == id).unwrap();
    assert!(row.identity.is_none());
    assert_eq!(row.summary.status, nexus_workbench::event::ThreadStatus::Error);
    assert!(
        pair.update(
            id,
            UpdateArgs {
                archived: Some(true),
                ..Default::default()
            }
        )
        .await
        .archived
    );
    pair.fixture.bound.wb.custom_acp_history().delete(id).unwrap();
    assert!(pair.layer.resolve(id).await.is_err());
    pair.finish().await;
}

#[tokio::test]
async fn resolve_keeps_the_session_identity() {
    let pair = Pair::new().await;
    for session in [&pair.builtin, &pair.custom] {
        let result = pair.layer.resolve(&session.summary.id).await.unwrap();
        assert_eq!(result.identity, session.identity);
        assert_eq!(result.summary.agent, session.identity.unwrap().agent());
        assert_eq!(result.summary.title, session.summary.title);
    }
    pair.finish().await;
}

#[tokio::test]
async fn start_refuses_mismatched_agent_identities() {
    let pair = Pair::new().await;
    for (identity, agent) in [
        (pair.builtin.identity.unwrap(), SessionAgent::Acp),
        (pair.custom.identity.unwrap(), SessionAgent::Antigravity),
    ] {
        assert!(
            pair.layer
                .start(identity, start_args(agent, &pair.fixture.project), None, None, None)
                .await
                .is_err()
        );
    }
    assert_eq!(pair.layer.list().await.unwrap().len(), 2);
    pair.finish().await;
}

#[tokio::test]
async fn transcript_preserves_the_prompt_and_cursor() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        let events = pair.layer.events(id.into(), 0).await.unwrap();
        assert!(events.iter().all(|row| row.thread_id == id && row.at > 0));
        let prompt = events
            .iter()
            .find(|row| matches!(&row.event, WbEvent::User { text, .. } if text == "ask"))
            .unwrap();
        let after = pair.layer.events(id.into(), prompt.seq).await.unwrap();
        assert!(after.iter().all(|row| row.seq > prompt.seq));
        assert!(after.iter().any(|row| matches!(row.event, WbEvent::Text { .. })));
    }
    pair.finish().await;
}

#[tokio::test]
async fn send_runs_another_turn() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        let after = pair.layer.events(id.into(), 0).await.unwrap().last().unwrap().seq;
        pair.send(id, "ask again").await;
        pair.allow(id, after).await;
        pair.turn(id, after, TurnStatus::Completed).await;
        let events = pair.layer.events(id.into(), after).await.unwrap();
        assert!(
            events
                .iter()
                .any(|row| matches!(&row.event, WbEvent::User { text, .. } if text == "ask again"))
        );
    }
    pair.finish().await;
}

#[tokio::test]
async fn interrupt_ends_the_current_turn() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        let after = pair.layer.events(id.into(), 0).await.unwrap().last().unwrap().seq;
        pair.send(id, "ask").await;
        wait_until(|| async {
            pair.layer
                .events(id.into(), after)
                .await
                .unwrap()
                .iter()
                .any(|row| matches!(row.event, WbEvent::Approval { .. }))
                .then_some(())
        })
        .await;
        pair.layer.interrupt(id.into()).await.unwrap();
        pair.turn(id, after, TurnStatus::Interrupted).await;
    }
    pair.finish().await;
}

#[tokio::test]
async fn approval_reaches_the_waiting_agent() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        let after = pair.layer.events(id.into(), 0).await.unwrap().last().unwrap().seq;
        pair.send(id, "ask").await;
        pair.allow(id, after).await;
        pair.turn(id, after, TurnStatus::Completed).await;
    }
    pair.finish().await;
}

#[tokio::test]
async fn archive_persists_in_the_session_list() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        pair.update(
            id,
            UpdateArgs {
                archived: Some(true),
                ..Default::default()
            },
        )
        .await;
    }
    let sessions = pair.layer.list().await.unwrap();
    for id in pair.ids() {
        assert!(
            sessions
                .iter()
                .find(|session| session.summary.id == id)
                .unwrap()
                .summary
                .archived
        );
    }
    pair.finish().await;
}

#[tokio::test]
async fn pin_persists_in_the_session_summary() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        pair.update(
            id,
            UpdateArgs {
                pinned: Some(true),
                ..Default::default()
            },
        )
        .await;
        assert!(pair.layer.resolve(id).await.unwrap().summary.pinned);
    }
    pair.finish().await;
}

#[tokio::test]
async fn name_can_be_set_and_cleared() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        pair.update(
            id,
            UpdateArgs {
                name: Some("saved-name".into()),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(
            pair.layer.resolve(id).await.unwrap().summary.name.as_deref(),
            Some("saved-name")
        );
        pair.update(
            id,
            UpdateArgs {
                name: Some(String::new()),
                ..Default::default()
            },
        )
        .await;
        assert!(pair.layer.resolve(id).await.unwrap().summary.name.is_none());
    }
    pair.finish().await;
}

#[tokio::test]
async fn switching_accounts_withdraws_the_custom_row() {
    let pair = Pair::new().await;
    let reader = pair.sidebar_reader();
    let scope = pair.fixture.bound.host.scope();
    let first = pair.layer.sidebar_epoch(&scope).unwrap();
    let switch = pair.fixture.bound.switch("account B");
    assert_ne!(pair.layer.sidebar_epoch(&scope), Some(first));
    switch.await.unwrap().unwrap();
    pair.fixture
        .runner
        .check_sidebar_admission(pair.layer.keep_running.as_ref());
    assert_ne!(pair.layer.sidebar_epoch(&scope).unwrap(), first);
    let rows = pair.layer.list().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].summary.id, pair.builtin.summary.id);
    assert!(pair.layer.sidebar_epoch("different scope").is_none());
    let (projects, archived) = reader.sidebar_overview(Some(&pair.layer)).await;
    assert!(
        projects
            .unwrap()
            .iter()
            .flat_map(|p| &p.sessions)
            .all(|row| row.profile_name.is_none())
    );
    assert!(archived.unwrap().is_empty());
    pair.finish().await;
}

#[tokio::test]
async fn a_stale_custom_id_cannot_send_after_switching_accounts() {
    let pair = Pair::new().await;
    pair.fixture.switch("account B").await;
    let id = &pair.custom.summary.id;
    assert!(
        pair.layer
            .send(id, "session-id", &Draft::default(), false, None)
            .await
            .is_err()
    );
    assert!(pair.layer.resolve(id).await.is_err());
    assert!(pair.layer.events(id.clone(), 0).await.is_err());
    pair.finish().await;
}

#[tokio::test]
async fn switching_to_service_mode_withdraws_custom_sessions_from_the_retained_layer() {
    let pair = Pair::new().await;
    let reader = pair.sidebar_reader();
    let scope = pair.fixture.bound.host.scope();
    assert!(pair.layer.sidebar_epoch(&scope).is_some());
    pair.service.store(true, Ordering::SeqCst);
    assert!(
        pair.fixture
            .runner
            .check_sidebar_admission(pair.layer.keep_running.as_ref())
    );
    assert!(pair.layer.sidebar_epoch(&scope).is_none());
    let rows = pair.layer.list().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].summary.id, pair.builtin.summary.id);
    assert_eq!(reader.sidebar_overview(Some(&pair.layer)).await, reader.overview());
    assert!(pair.layer.resolve(&pair.custom.summary.id).await.is_err());
    pair.finish().await;
}

#[tokio::test]
async fn policy_withdrawal_hides_custom_sessions() {
    let pair = Pair::new().await;
    pair.fixture.bound.disallow_by_policy();
    assert_eq!(pair.layer.list().await.unwrap().len(), 1);
    pair.finish().await;
}

#[tokio::test]
async fn the_legacy_engine_cannot_read_or_serialize_the_custom_session() {
    let pair = Pair::new().await;
    let wire = pair.layer.engine.call("wb_threads", Value::Null).await.unwrap();
    let threads: Vec<ThreadSummary> = serde_json::from_value(wire).unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].id, pair.builtin.summary.id);
    assert!(
        pair.layer
            .engine
            .thread_events(pair.custom.summary.id.clone(), 0)
            .await
            .is_err()
    );
    assert!(serde_json::to_value(&pair.custom.summary).is_err());
    pair.finish().await;
}

#[tokio::test]
async fn service_rejects_custom_ids_before_any_session_call() {
    use crate::machines::tests::{Fake, FakeLink};
    use nexus_remote::machine::{Backoff, Remote, Sink, Status};
    use nexus_workbench::{api::PROTOCOL, draft_boundary::DraftTarget};

    struct IgnorePushes;
    impl Sink for IgnorePushes {
        fn push(&self, _: &nexus_remote::client::Pushed) {}
        fn status(&self, _: &Status) {}
        fn retire_draft(&self, _: &str, _: DraftTarget<'_>) {}
    }

    let pair = Pair::new().await;
    let fake = Fake::new(PROTOCOL);
    let remote = Remote::start(
        Arc::new(FakeLink(fake.clone())),
        Arc::new(IgnorePushes),
        Backoff::default(),
    );
    wait_until(|| async { matches!(remote.status(), Status::Connected { .. }).then_some(()) }).await;
    let machine = Arc::new(GpuiMachine {
        host: pair.fixture.bound.host.clone(),
        home: pair.fixture.bound.dir.path().into(),
    });
    let engine = Engine::service(
        Arc::new(Api::new(pair.fixture.bound.wb.clone(), machine)),
        remote.clone(),
    );
    let layer = LocalSessions::new(engine, None, Arc::new(|| true));
    let id = &pair.custom.summary.id;
    assert_eq!(
        layer
            .send(id, "private", &Draft::default(), false, None)
            .await
            .unwrap_err(),
        LOCAL_ONLY
    );
    assert_eq!(layer.events(id.clone(), 0).await.unwrap_err(), LOCAL_ONLY);
    assert_eq!(
        layer
            .update(UpdateArgs {
                thread_id: id.clone(),
                ..Default::default()
            })
            .await
            .unwrap_err(),
        LOCAL_ONLY
    );
    assert_eq!(
        layer
            .approve(id.clone(), "private".into(), Decision::Deny, None, None, None)
            .await
            .unwrap_err(),
        LOCAL_ONLY
    );
    assert_eq!(layer.interrupt(id.clone()).await.unwrap_err(), LOCAL_ONLY);
    assert_eq!(layer.stop(id.clone()).await.unwrap_err(), LOCAL_ONLY);
    assert!(fake.host.lock().unwrap().calls.iter().all(|call| !matches!(
        call.as_str(),
        "wb_send_files" | "wb_thread_events" | "wb_thread_update" | "wb_approve" | "wb_interrupt" | "wb_stop"
    )));
    remote.close();
    pair.finish().await;
}

#[tokio::test]
async fn stop_ends_the_custom_process() {
    let pair = Pair::new().await;
    let id = &pair.custom.summary.id;
    pair.layer.stop(id.clone()).await.unwrap();
    assert!(pair.layer.interrupt(id.clone()).await.is_err());
    pair.finish().await;
}

#[tokio::test]
async fn the_custom_start_guard_is_rechecked_before_sending_the_prompt() {
    let pair = Pair::new().await;
    let guard_checks = std::sync::atomic::AtomicUsize::new(0);
    let current: Guard = Arc::new(move || guard_checks.fetch_add(1, Ordering::SeqCst) == 0);
    let identity = SessionIdentity::Acp(pair.fixture.approve("load", false).await);
    let result = pair
        .layer
        .start(
            identity,
            start_args(SessionAgent::Acp, &pair.fixture.project),
            None,
            None,
            Some(current),
        )
        .await;
    assert_eq!(result.unwrap_err(), EXPIRED);
    let original = &pair.custom.summary.id;
    let rows = pair.fixture.runner.threads().await.unwrap();
    let rejected = rows.iter().find(|row| &row.id != original).unwrap();
    let log = pair.layer.events(rejected.id.clone(), 0).await.unwrap();
    assert!(!log.iter().any(|row| matches!(row.event, WbEvent::User { .. })));
    pair.finish().await;
}

#[tokio::test]
async fn custom_transcript_keeps_the_prompt_and_marks_unreadable_history() {
    use crate::code::Block;

    let pair = Pair::new().await;
    let id = &pair.custom.summary.id;
    let db = rusqlite::Connection::open(pair.db_path()).unwrap();
    db.execute(
        "update custom_events set body='not json' where thread_id=?1 and seq=(
            select max(seq) from custom_events where thread_id=?1
        )",
        [id],
    )
    .unwrap();
    let transcript = pair.layer.transcript(id.clone(), None, false).await.unwrap();
    assert!(transcript.queue.waiting.is_empty());
    assert!(
        transcript
            .blocks
            .iter()
            .any(|block| matches!(block, Block::User { text, .. } if text == "ask"))
    );
    assert!(
        transcript
            .blocks
            .iter()
            .any(|block| { matches!(block, Block::Notice(text) if text == nexus_workbench::event::UNREADABLE) })
    );
    pair.finish().await;
}

#[test]
fn transcript_marks_unplaced_and_missing_history() {
    use nexus_workbench::store::custom::{CustomEvent, CustomEventBody};
    let rows = || {
        vec![
            CustomEvent {
                seq: None,
                at: None,
                body: CustomEventBody::Gap,
            },
            CustomEvent {
                seq: Some(2),
                at: None,
                body: CustomEventBody::Missing { through: 4 },
            },
        ]
    };
    let all = project::events("thread", 0, rows());
    assert_eq!(all.iter().map(|row| row.seq).collect::<Vec<_>>(), [0, 4]);
    assert!(
        all.iter()
            .all(|row| row.event == WbEvent::notice(nexus_workbench::event::UNREADABLE))
    );
    assert_eq!(project::events("thread", 2, rows())[0].seq, 4);
    assert!(project::events("thread", 4, rows()).is_empty());
}

#[tokio::test]
async fn a_session_title_can_contain_spaces() {
    let pair = Pair::new().await;
    for id in pair.ids() {
        let result = pair
            .update(
                id,
                UpdateArgs {
                    title: Some("A readable title".into()),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(result.title, "A readable title");
        assert!(result.name.is_none());
    }
    pair.finish().await;
}
