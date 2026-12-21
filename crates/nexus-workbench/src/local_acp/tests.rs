use super::*;
use crate::event::Via;
use crate::harness::Harness;
use crate::{Config, Emit, Host, Launch, ProcessEnd, Result, Store, Workbench};
use futures::future::BoxFuture;
use std::path::Path;
use std::sync::{Arc, Mutex};

struct TestHost(Mutex<LocalScope>);

impl Host for TestHost {
    fn with_local_acp_owner(&self, f: &mut dyn FnMut(&str, LocalScope)) -> Result<()> {
        let owner = self.0.lock().expect("owner");
        f("shared-org", *owner);
        Ok(())
    }

    fn launch(&self, _: crate::LaunchRequest) -> BoxFuture<'static, Result<Launch>> {
        panic!("local ACP tests cannot launch a process")
    }

    fn ended(&self, _: String, _: ProcessEnd) -> BoxFuture<'static, bool> {
        panic!("local ACP history cannot end a remote session")
    }

    fn price(&self, _: &str, _: &crate::event::Usage) -> Option<f64> {
        panic!("local ACP sessions cannot call accounting")
    }

    fn emit(&self, _: Emit) {}
}

#[test]
fn parses_builtin_and_profile_identities() {
    let id = ProfileId::generate();
    assert_eq!(
        SessionIdentity::parse("codex"),
        Some(SessionIdentity::Builtin(Builtin(SessionAgent::Codex)))
    );
    assert_eq!(SessionIdentity::parse(&id.to_string()), Some(SessionIdentity::Acp(id)));
    assert_eq!(SessionIdentity::parse("acp"), None);
    assert_eq!(
        SessionIdentity::parse("local-00000000-0000-7000-8000-000000000001"),
        None
    );
}

#[test]
fn local_identity_requires_the_pair_and_has_no_builtin_route() {
    let id = ProfileId::generate();
    assert!(SessionIdentity::new(SessionAgent::Acp, None).is_err());
    for builtin in SessionAgent::ALL {
        assert!(SessionIdentity::new(builtin, Some(id)).is_err());
        assert_eq!(SessionIdentity::new(builtin, None).expect("built-in").agent(), builtin);
    }
    assert_eq!(
        SessionIdentity::new(SessionAgent::Acp, Some(id)),
        Ok(SessionIdentity::Acp(id))
    );
    assert_eq!(SessionAgent::parse("acp"), None);
    assert!(serde_json::from_str::<SessionAgent>(r#""acp""#).is_err());
    assert!(serde_json::to_string(&SessionAgent::Acp).is_err());
    assert!(!crate::linked::SubsessionAgents::all().allows(SessionAgent::Acp));
    assert!(require_builtin(SessionAgent::Acp).is_err());
    for command in [
        "wb_thread_create",
        "wb_thread_create_files",
        "wb_thread_create_bound",
        "wb_thread_create_once",
    ] {
        for body in [
            serde_json::json!({"agent":"acp"}),
            serde_json::json!({"agent":id.to_string()}),
            serde_json::json!({"agent":"claude","profileId":id.to_string()}),
        ] {
            assert_eq!(crate::api::check_legacy_create(command, &body), Err(LOCAL_ONLY.into()));
        }
        assert!(crate::api::check_legacy_create(command, &serde_json::json!({"agent":"claude"})).is_ok());
    }
    let cloud = crate::cloud_agent::cloud_agent(SessionAgent::Acp);
    for via in [Via::Nexus, Via::Subscription] {
        assert!(crate::allowance::source(SessionAgent::Acp, via, None).is_none());
        assert_eq!(cloud.refused(via), Some(LOCAL_ONLY));
        assert!(
            crate::harness::harness(SessionAgent::Acp)
                .launch_refusal(via, None)
                .is_err()
        );
    }
    assert!(cloud.plan_sign_in().is_none());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::acp_profile::{LocalProfile, Profile};
    use crate::event::{ThreadStatus, WbEvent};
    use crate::harness::{AppTools, PlanSeen};
    use crate::store::custom::{CustomEventBody, CustomThreadStatus};
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    struct TestHarness {
        registry: Profiles,
        owner: LocalScope,
        executable: std::path::PathBuf,
    }

    impl TestHarness {
        fn new(dir: &Path) -> Result<Self> {
            let owner = LocalScope {
                installation: Uuid::new_v4(),
                user: Uuid::new_v4(),
            };
            let executable = dir.join("offline-acp");
            std::fs::write(&executable, "fixture").map_err(crate::store::sql)?;
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).map_err(crate::store::sql)?;
            Ok(Self {
                registry: Profiles::new(owner)?,
                owner,
                executable,
            })
        }

        fn approve(&mut self, id: ProfileId, name: &str) -> Result<()> {
            let profile = Profile::parse(
                &json!({
                    "version": 1, "name": name, "command": self.executable,
                    "protocol": "acp", "args": [name], "env": ["MODE"]
                })
                .to_string(),
            )?;
            let local = LocalProfile::new(profile, [("MODE".into(), name.into())].into())?;
            self.registry.insert(id, self.owner, local)?;
            let review = self.registry.review(id, self.owner)?;
            self.registry.approve(id, self.owner, review)?;
            Ok(())
        }

        fn start<'a>(&'a mut self, wb: &Workbench, id: ProfileId) -> Result<Start<'a>> {
            let history = wb.custom_acp_history();
            let request = history.select(SessionIdentity::Acp(id), &mut self.registry)?;
            history.prepare(request, &mut self.registry)
        }
    }

    fn assert_harness<T: Harness>(adapter: &T, start: &Start<'_>, name: &str) {
        assert_eq!(start.name(), name);
        assert_eq!(start.harness().label(), adapter.label());
        assert_eq!(start.profile.declaration().args, [name]);
        assert_eq!(start.profile.declaration().environment["MODE"], name);
        assert!(adapter.session_features().local_only);
        assert!(!adapter.session_features().effort_selection);
        assert!(!adapter.session_features().reads_account);
        assert!(!adapter.session_features().steers_mid_turn);
        for depth in [
            crate::harness::PlanDepth::Limits,
            crate::harness::PlanDepth::CachedOnly,
            crate::harness::PlanDepth::TierOnly,
        ] {
            let probe = crate::harness::PlanProbe {
                program: start.profile.declaration().resolved.clone(),
                env: Default::default(),
                account: None,
                dir: None,
                cwd: None,
            };
            assert!(adapter.read_plan(probe, depth).is_none());
        }
        assert!(!adapter.reads_plan_usage());
        assert!(!adapter.reads_plan_on_demand());
        assert!(!adapter.uses_plan_limits_for_launch());
        assert!(!adapter.plan_reading_updates_login());
        assert!(!adapter.plan_reading_matches_email());
        assert!(!adapter.reports_plan_snapshots());
        assert!(!adapter.offers_local_plan());
        assert!(!adapter.allows_subscription_fork());
        assert!(!adapter.syncs());
        assert!(!adapter.answers_asks());
        assert!(adapter.offered_modes().is_empty());
        assert!(adapter.plan_payer().is_none());
        assert!(adapter.plan_tier("fixture").is_none());
        assert!(matches!(
            adapter.observed_plan(&json!({"plan":"fixture"})),
            PlanSeen::Keep
        ));
        assert!(matches!(adapter.app_tools(), AppTools::NotOffered));
    }

    fn open(path: &Path, host: &Arc<TestHost>) -> Result<Workbench> {
        Workbench::new(
            Store::open(path)?,
            host.clone(),
            Config {
                scope: "shared-org".into(),
                ..Config::default()
            },
        )
    }

    fn text(value: &str) -> WbEvent {
        WbEvent::Text {
            id: "message".into(),
            text: value.into(),
            parent: None,
        }
    }

    #[tokio::test]
    async fn separate_profiles_can_share_a_native_id_and_resume_only_the_original_approval() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&dir.path().join("history.sqlite3"), &host)?;
        let history = wb.custom_acp_history();
        let first = ProfileId::generate();
        let second = ProfileId::generate();
        fixture.approve(first, "First")?;
        fixture.approve(second, "Second")?;
        let start = fixture.start(&wb, first)?;
        assert_harness(&Acp, &start, "First");
        let run1 = history.record_start(&start, "project", "First")?;
        let start = fixture.start(&wb, second)?;
        assert_harness(&Acp, &start, "Second");
        let run2 = history.record_start(&start, "project", "Second")?;
        assert_ne!(run1.id(), run2.id());
        let record = |run: &Run, value: &str| -> Result<()> {
            history.bind_native(run, "same")?;
            assert_eq!(history.append(run, 1, &text(value), ThreadStatus::Idle)?, 1);
            history.finish(run)
        };
        std::thread::scope(|scope| -> Result<()> {
            let one = scope.spawn(|| record(&run1, "first only"));
            let two = scope.spawn(|| record(&run2, "second only"));
            one.join().expect("first writer")?;
            two.join().expect("second writer")
        })?;
        assert_eq!(
            history.events(run1.id())?[0].body,
            CustomEventBody::Event(Box::new(text("first only")))
        );
        assert_eq!(
            history.events(run2.id())?[0].body,
            CustomEventBody::Event(Box::new(text("second only")))
        );

        assert!(history.claim_resume(run1.id(), &mut fixture.registry, false).is_err());
        let (resumed, claim) = history.claim_resume(run1.id(), &mut fixture.registry, true)?;
        assert_eq!(resumed.native_id(), Some("same"));
        assert_eq!(resumed.identity(), SessionIdentity::Acp(first));
        history.fail_start(&claim)?;
        fixture.registry.remove(first, fixture.owner)?;
        assert!(history.claim_resume(run1.id(), &mut fixture.registry, true).is_err());
        fixture.approve(first, "First")?;
        assert!(history.claim_resume(run1.id(), &mut fixture.registry, true).is_err());
        assert_eq!(
            history
                .claim_resume(run2.id(), &mut fixture.registry, true)?
                .0
                .identity(),
            SessionIdentity::Acp(second)
        );
        Ok(())
    }

    #[tokio::test]
    async fn reopen_interrupts_only_the_active_owners_custom_runs() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let path = dir.path().join("history.sqlite3");
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let profile = ProfileId::generate();
        fixture.approve(profile, "Peer")?;
        let start = fixture.start(&wb, profile)?;
        let startup = history.record_start(&start, "project", "Startup")?;
        let streaming = history.record_start(&start, "project", "Streaming")?;
        history.bind_native(&streaming, "streaming")?;
        history.append(&streaming, 1, &text("safe"), ThreadStatus::Running)?;
        let approval = history.record_start(&start, "project", "Approval")?;
        history.bind_native(&approval, "approval")?;
        let ask = WbEvent::Approval {
            request_id: "pending".into(),
            tool_use_id: None,
            tool: "tool".into(),
            input: json!({}),
            description: None,
            suggestions: Vec::new(),
            parent: None,
        };
        history.append(&approval, 2, &ask, ThreadStatus::Approval)?;
        let idle = history.record_start(&start, "project", "Idle at restart")?;
        history.bind_native(&idle, "idle")?;
        drop(wb);

        let config = Config {
            scope: "shared-org".into(),
            ..Config::default()
        };
        let attached = Workbench::attach(Store::open(&path)?, host.clone(), config)?;
        assert!(attached.custom_acp_history().events(streaming.id()).is_err());
        drop(attached);

        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        host.0.lock().expect("owner").user = Uuid::new_v4();
        assert!(history.threads()?.is_empty());
        assert!(
            history
                .append(&streaming, 3, &text("wrong owner"), ThreadStatus::Idle)
                .is_err()
        );
        assert!(history.delete(streaming.id()).is_err());
        *host.0.lock().expect("owner") = fixture.owner;
        wb.set_scope("another-org");
        assert!(history.threads().is_err());
        wb.set_scope("shared-org");
        let saved = history.threads()?;
        assert_eq!(saved.len(), 4);
        for thread in saved {
            let expected = if thread.id == idle.id() {
                ThreadStatus::Idle
            } else {
                ThreadStatus::Interrupted
            };
            assert_eq!(thread.status, CustomThreadStatus::Known(expected));
        }
        let (_, reclaimed_idle) = history.claim_resume(idle.id(), &mut fixture.registry, true)?;
        assert!(history.finish(&idle).is_err());
        history.fail_start(&reclaimed_idle)?;
        assert!(history.claim_resume(startup.id(), &mut fixture.registry, true).is_err());
        assert!(
            history
                .append(&streaming, 3, &text("abandoned run"), ThreadStatus::Idle)
                .is_err()
        );
        assert_eq!(
            history.events(approval.id())?[0].body,
            CustomEventBody::Event(Box::new(ask))
        );
        assert_eq!(
            history
                .claim_resume(approval.id(), &mut fixture.registry, true)?
                .0
                .native_id(),
            Some("approval")
        );
        Ok(())
    }
    #[tokio::test]
    async fn gaps_and_unknown_profiles_survive_reopen_and_allow_owner_deletion() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let path = dir.path().join("history.sqlite3");
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let profile = ProfileId::generate();
        fixture.approve(profile, "Peer")?;
        let start = fixture.start(&wb, profile)?;
        let gap = history.record_start(&start, "project", "Has a gap")?;
        history.bind_native(&gap, "gap")?;
        let unknown = history.record_start(&start, "project", "Unknown profile")?;
        history.bind_native(&unknown, "unknown")?;
        history.append(&unknown, 1, &text("still readable"), ThreadStatus::Idle)?;
        for (at, message) in [(1, "before"), (2, "future"), (3, "after")] {
            history.append(&gap, at, &text(message), ThreadStatus::Idle)?;
        }
        history.finish(&gap)?;
        history.finish(&unknown)?;
        drop(wb);

        let db = rusqlite::Connection::open(&path).map_err(crate::store::sql)?;
        let future = r#"{"kind":"future-event","value":"preserve"}"#;
        db.execute(
            "update custom_events set body=?1 where thread_id=?2 and seq=2",
            (future, gap.id()),
        )
        .map_err(crate::store::sql)?;
        db.execute(
            "update custom_threads set profile='future-profile' where id=?1",
            [unknown.id()],
        )
        .map_err(crate::store::sql)?;
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let bodies = history
            .events(gap.id())?
            .into_iter()
            .map(|event| event.body)
            .collect::<Vec<_>>();
        assert_eq!(
            bodies,
            [
                CustomEventBody::Event(Box::new(text("before"))),
                CustomEventBody::Gap,
                CustomEventBody::Event(Box::new(text("after")))
            ]
        );
        let persisted: String = db
            .query_row(
                "select body from custom_events where thread_id=?1 and seq=2",
                [gap.id()],
                |r| r.get(0),
            )
            .map_err(crate::store::sql)?;
        assert_eq!(persisted, future);
        for run in [&gap, &unknown] {
            assert!(history.claim_resume(run.id(), &mut fixture.registry, true).is_err());
        }
        assert!(
            history
                .threads()?
                .iter()
                .any(|thread| thread.id == unknown.id() && thread.profile == "future-profile")
        );
        host.0.lock().expect("owner").installation = Uuid::new_v4();
        assert!(history.delete(unknown.id()).is_err());
        *host.0.lock().expect("owner") = fixture.owner;
        history.delete(unknown.id())?;
        drop(wb);
        let wb = open(&path, &host)?;
        assert!(wb.custom_acp_history().events(unknown.id()).is_err());
        assert_eq!(wb.custom_acp_history().events(gap.id())?.len(), 3);
        Ok(())
    }
    #[tokio::test]
    async fn selected_approval_cannot_follow_profile_or_account_substitution() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let mut first = TestHarness::new(dir.path())?;
        let mut second = TestHarness::new(dir.path())?;
        second.owner.installation = first.owner.installation;
        second.registry = Profiles::new(second.owner)?;
        let host = Arc::new(TestHost(Mutex::new(first.owner)));
        let wb = open(&dir.path().join("history.sqlite3"), &host)?;
        let history = wb.custom_acp_history();
        let id = ProfileId::generate();

        assert!(history.select(SessionIdentity::Acp(id), &mut first.registry).is_err());
        first.approve(id, "First")?;
        let request = history.select(SessionIdentity::Acp(id), &mut first.registry)?;
        let review = first.registry.review(id, first.owner)?;
        first.registry.approve(id, first.owner, review)?;
        assert!(
            history
                .prepare(request, &mut first.registry)
                .err()
                .expect("reapproval rejected")
                .contains("approval changed")
        );

        let request = history.select(SessionIdentity::Acp(id), &mut first.registry)?;
        first.registry.remove(id, first.owner)?;
        first.approve(id, "Replacement")?;
        assert!(
            history
                .prepare(request, &mut first.registry)
                .err()
                .expect("replacement rejected")
                .contains("approval changed")
        );

        let request = history.select(SessionIdentity::Acp(id), &mut first.registry)?;
        second.approve(id, "Second owner")?;
        *host.0.lock().expect("owner") = second.owner;
        assert!(
            history
                .prepare(request, &mut second.registry)
                .err()
                .expect("account switch rejected")
                .contains("active account changed")
        );
        assert_eq!(second.start(&wb, id)?.name(), "Second owner");
        Ok(())
    }

    #[tokio::test]
    async fn missing_sequences_leave_readable_events_and_block_resume() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let path = dir.path().join("history.sqlite3");
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let id = ProfileId::generate();
        fixture.approve(id, "Peer")?;
        let run = history.record_start(&fixture.start(&wb, id)?, "project", "Gaps")?;
        history.bind_native(&run, "native")?;
        for (at, message) in [(1, "first"), (2, "second"), (3, "third")] {
            history.append(&run, at, &text(message), ThreadStatus::Idle)?;
        }
        history.finish(&run)?;
        let db = rusqlite::Connection::open(&path).map_err(crate::store::sql)?;
        db.execute("delete from custom_events where thread_id=?1 and seq=2", [run.id()])
            .map_err(crate::store::sql)?;
        let events = history.events(run.id())?;
        assert_eq!(
            events.iter().map(|event| (event.seq, event.at)).collect::<Vec<_>>(),
            [(Some(1), Some(1)), (Some(2), None), (Some(3), Some(3))]
        );
        assert_eq!(events[0].body, CustomEventBody::Event(Box::new(text("first"))));
        assert_eq!(events[1].body, CustomEventBody::Missing { through: 2 });
        assert_eq!(events[2].body, CustomEventBody::Event(Box::new(text("third"))));
        assert!(
            history
                .claim_resume(run.id(), &mut fixture.registry, true)
                .err()
                .expect("gap rejected")
                .contains("gap")
        );

        db.execute("delete from custom_events where thread_id=?1 and seq=1", [run.id()])
            .map_err(crate::store::sql)?;
        let events = history.events(run.id())?;
        assert_eq!(events.len(), 2);
        assert_eq!((events[0].seq, events[0].at), (Some(1), None));
        assert_eq!(events[0].body, CustomEventBody::Missing { through: 2 });
        assert_eq!(events[1].body, CustomEventBody::Event(Box::new(text("third"))));
        assert!(
            history
                .claim_resume(run.id(), &mut fixture.registry, true)
                .err()
                .expect("leading gap rejected")
                .contains("gap")
        );
        Ok(())
    }

    #[tokio::test]
    async fn unknown_statuses_remain_visible_and_owner_deletable() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let path = dir.path().join("history.sqlite3");
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let id = ProfileId::generate();
        fixture.approve(id, "Peer")?;
        let db = rusqlite::Connection::open(&path).map_err(crate::store::sql)?;
        for (stored, display) in [
            ("'future-status'", "future-status"),
            ("cast(x'80' as text)", "X'80'"),
            ("x'69646c65'", "X'69646C65'"),
        ] {
            let run = history.record_start(&fixture.start(&wb, id)?, "project", "Unknown")?;
            history.bind_native(&run, "native")?;
            history.append(&run, 1, &text("readable"), ThreadStatus::Idle)?;
            history.finish(&run)?;
            db.execute(
                &format!("update custom_threads set status={stored} where id=?1"),
                [run.id()],
            )
            .map_err(crate::store::sql)?;
            assert_eq!(
                history.threads()?[0].status,
                CustomThreadStatus::Unsupported(display.into())
            );
            assert!(
                history
                    .claim_resume(run.id(), &mut fixture.registry, true)
                    .err()
                    .expect("status rejected")
                    .contains("unknown status")
            );
            assert!(history.append(&run, 2, &text("blocked"), ThreadStatus::Idle).is_err());
            *host.0.lock().expect("owner") = LocalScope {
                user: Uuid::new_v4(),
                ..fixture.owner
            };
            assert!(history.threads()?.is_empty());
            assert!(history.delete(run.id()).is_err());
            *host.0.lock().expect("owner") = fixture.owner;
            db.execute("update custom_threads set title=x'80' where id=?1", [run.id()])
                .map_err(crate::store::sql)?;
            history.delete(run.id())?;
            assert!(history.events(run.id()).is_err());
        }
        drop(wb);
        assert!(open(&path, &host)?.custom_acp_history().threads()?.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn resume_claim_excludes_other_callers_and_releases_failed_starts() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let path = dir.path().join("history.sqlite3");
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let id = ProfileId::generate();
        fixture.approve(id, "Peer")?;
        let old = history.record_start(&fixture.start(&wb, id)?, "project", "Resume")?;
        history.bind_native(&old, "native")?;
        history.append(&old, 1, &text("original"), ThreadStatus::Running)?;

        let other = open(&path, &host)?;
        assert!(other.custom_acp_history().threads().is_err());
        assert!(history.delete(old.id()).is_err());
        drop(wb);

        let history = other.custom_acp_history();
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Interrupted)
        );
        let registry = Mutex::new(fixture.registry);
        let race = std::sync::Barrier::new(2);
        let claim = || -> Result<Run> {
            race.wait();
            let mut profiles = registry.lock().expect("registry");
            let (start, run) = history.claim_resume(old.id(), &mut profiles, true)?;
            assert_eq!(start.native_id(), Some("native"));
            Ok(run)
        };
        let run = std::thread::scope(|scope| {
            let first = scope.spawn(claim);
            let second = scope.spawn(claim);
            match (first.join().expect("first"), second.join().expect("second")) {
                (Ok(run), Err(_)) | (Err(_), Ok(run)) => run,
                _ => panic!("exactly one resume claim must win"),
            }
        });
        assert!(
            history
                .append(&old, 2, &text("late event"), ThreadStatus::Idle)
                .is_err()
        );
        history.fail_start(&run)?;
        assert!(history.fail_start(&run).is_err());
        let mut registry = registry.into_inner().expect("registry");
        let (_, resumed) = history.claim_resume(old.id(), &mut registry, true)?;
        assert!(
            history
                .append(&run, 2, &text("failed run"), ThreadStatus::Idle)
                .is_err()
        );
        history.bind_native(&resumed, "native")?;
        assert_eq!(history.append(&resumed, 2, &text("resumed"), ThreadStatus::Running)?, 2);
        assert!(history.fail_start(&resumed).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn session_details_require_the_trusted_history_owner() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&dir.path().join("history.sqlite3"), &host)?;
        let history = wb.custom_acp_history();
        let profile = ProfileId::generate();
        fixture.approve(profile, "Saved")?;
        let run = history.record_start(&fixture.start(&wb, profile)?, "project", "Saved")?;

        host.0.lock().expect("owner").user = Uuid::new_v4();
        assert!(history.set_archived(run.id(), true).is_err());
        assert!(history.set_pinned(run.id(), true).is_err());
        assert!(history.set_name(run.id(), Some("wrong-owner")).is_err());
        host.0.lock().expect("owner").user = fixture.owner.user;
        let saved = &history.threads()?[0];
        assert!(!saved.archived && !saved.pinned && saved.name.is_none());

        history.set_archived(run.id(), true)?;
        history.set_pinned(run.id(), true)?;
        history.set_name(run.id(), Some("saved"))?;
        let saved = &history.threads()?[0];
        assert!(saved.archived && saved.pinned);
        assert_eq!(saved.name.as_deref(), Some("saved"));
        Ok(())
    }

    #[tokio::test]
    async fn appending_startup_events_updates_activity_time() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&dir.path().join("history.sqlite3"), &host)?;
        let history = wb.custom_acp_history();
        let profile = ProfileId::generate();
        fixture.approve(profile, "Saved")?;
        let run = history.record_start(&fixture.start(&wb, profile)?, "project", "Saved")?;
        let initial = &history.threads()?[0];
        assert!(initial.created_at > 0);
        assert_eq!(initial.created_at, initial.updated_at);

        let at = initial.updated_at + 10;
        history.append(&run, at, &text("startup event"), ThreadStatus::Starting)?;
        history.append(&run, at - 1, &text("older event"), ThreadStatus::Starting)?;

        let saved = &history.threads()?[0];
        assert_eq!(saved.created_at, initial.created_at);
        assert_eq!(saved.updated_at, at);
        Ok(())
    }

    #[tokio::test]
    async fn startup_and_exit_cleanup_follow_the_original_run_across_account_switches() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let path = dir.path().join("history.sqlite3");
        let mut a = TestHarness::new(dir.path())?;
        let mut b = TestHarness::new(dir.path())?;
        b.owner.installation = a.owner.installation;
        b.registry = Profiles::new(b.owner)?;
        let host = Arc::new(TestHost(Mutex::new(a.owner)));
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let profile = ProfileId::generate();
        a.approve(profile, "First")?;
        b.approve(profile, "Second")?;

        let first = history.record_start(&a.start(&wb, profile)?, "project", "First")?;
        history.append(&first, 1, &text("early event"), ThreadStatus::Running)?;
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Starting)
        );
        history.bind_native(&first, "native")?;
        assert!(history.bind_native(&first, "replacement").is_err());
        assert_eq!(history.threads()?[0].native_id.as_deref(), Some("native"));
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Idle)
        );
        assert!(history.claim_resume(first.id(), &mut a.registry, true).is_err());
        assert!(history.delete(first.id()).is_err());
        history.finish(&first)?;

        let (_, failed) = history.claim_resume(first.id(), &mut a.registry, true)?;
        history.append(&failed, 2, &text("early resume event"), ThreadStatus::Approval)?;
        assert!(open(&path, &host)?.custom_acp_history().fail_start(&failed).is_err());
        *host.0.lock().expect("owner") = b.owner;
        let other = history.record_start(&b.start(&wb, profile)?, "project", "Second")?;
        assert!(history.events(failed.id()).is_err());
        assert!(
            history
                .append(&failed, 3, &text("wrong account"), ThreadStatus::Running)
                .is_err()
        );
        assert!(history.bind_native(&failed, "native").is_err());
        assert!(history.delete(failed.id()).is_err());
        history.fail_start(&failed)?;
        assert!(history.fail_start(&failed).is_err());
        assert_eq!(history.threads()?[0].id, other.id());
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Starting)
        );

        *host.0.lock().expect("owner") = a.owner;
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Interrupted)
        );
        assert!(history.bind_native(&failed, "native").is_err());
        let (start, retry) = history.claim_resume(first.id(), &mut a.registry, true)?;
        assert_eq!(start.native_id(), Some("native"));
        assert!(history.fail_start(&failed).is_err());
        assert!(history.finish(&failed).is_err());
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Starting)
        );
        assert!(history.bind_native(&retry, "replacement").is_err());
        history.bind_native(&retry, "native")?;
        history.append(&retry, 3, &text("late startup notice"), ThreadStatus::Starting)?;
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Idle)
        );
        assert!(history.fail_start(&retry).is_err());

        *host.0.lock().expect("owner") = b.owner;
        history.finish(&retry)?;
        assert_eq!(
            history.threads()?[0].status,
            CustomThreadStatus::Known(ThreadStatus::Starting)
        );
        *host.0.lock().expect("owner") = a.owner;
        assert_eq!(history.events(first.id())?.len(), 3);
        history.delete(first.id())?;
        assert!(history.threads()?.is_empty());
        *host.0.lock().expect("owner") = b.owner;
        assert_eq!(history.threads()?[0].id, other.id());
        history.fail_start(&other)?;
        history.delete(other.id())?;
        Ok(())
    }

    #[tokio::test]
    async fn malformed_event_metadata_keeps_readable_events_and_blocks_unsafe_resume() -> Result<()> {
        let dir = tempfile::tempdir().map_err(crate::store::sql)?;
        let path = dir.path().join("history.sqlite3");
        let mut fixture = TestHarness::new(dir.path())?;
        let host = Arc::new(TestHost(Mutex::new(fixture.owner)));
        let wb = open(&path, &host)?;
        let history = wb.custom_acp_history();
        let profile = ProfileId::generate();
        fixture.approve(profile, "Peer")?;
        let run = history.record_start(&fixture.start(&wb, profile)?, "project", "Metadata")?;
        history.bind_native(&run, "native")?;
        for (at, message) in [(1, "first"), (2, "second"), (3, "third")] {
            history.append(&run, at, &text(message), ThreadStatus::Idle)?;
        }
        history.finish(&run)?;
        let db = rusqlite::Connection::open(&path).map_err(crate::store::sql)?;
        db.execute(
            "update custom_events set seq=x'32' where thread_id=?1 and seq=2",
            [run.id()],
        )
        .map_err(crate::store::sql)?;
        db.execute(
            "update custom_events set at=cast(x'80' as text) where thread_id=?1 and seq=3",
            [run.id()],
        )
        .map_err(crate::store::sql)?;
        let events = history.events(run.id())?;
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].body, CustomEventBody::Event(Box::new(text("first"))));
        assert_eq!(events[1].body, CustomEventBody::Missing { through: 2 });
        assert_eq!(events[2].body, CustomEventBody::Event(Box::new(text("third"))));
        assert_eq!((events[2].seq, events[2].at), (Some(3), None));
        assert_eq!(events[3].body, CustomEventBody::Gap);
        assert_eq!(events[3].seq, None);
        assert!(
            history
                .claim_resume(run.id(), &mut fixture.registry, true)
                .err()
                .expect("gap rejected")
                .contains("gap")
        );
        Ok(())
    }
}
