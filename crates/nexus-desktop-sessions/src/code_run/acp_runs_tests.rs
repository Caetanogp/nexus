use std::{future::Future, time::Duration};

use nexus_desktop_mcp::outside::Host as _;
use nexus_remote::engine::Engine;
use nexus_workbench::{
    acp_profile::{LocalProfile, LocalScope, Profile},
    api::Api,
    event::{Decision, TurnStatus, WbEvent},
    local_acp::install_launch_setup,
    store::custom::CustomEventBody,
};

use super::*;
use crate::{
    code_run::{GpuiMachine, acp_proposals::runtime_owner::tests::Fixture},
    outside::GpuiOutside,
};

pub(in crate::code_run) struct SessionFixture {
    pub(in crate::code_run) bound: Fixture,
    pub(in crate::code_run) runner: AcpRunner,
    pub(in crate::code_run) project: String,
}

impl SessionFixture {
    async fn new() -> Self {
        Self::with_host(|host| host).await
    }

    pub(in crate::code_run) async fn with_host(
        wrap: impl FnOnce(Arc<crate::code_run::GpuiHost>) -> Arc<dyn nexus_workbench::Host>,
    ) -> Self {
        install_launch_setup(|| Ok(()), || None);
        let bound = Fixture::with_host(wrap).await;
        let project = bound.wb.add_project(bound.dir.path()).expect("add project");
        let runner = AcpRunner {
            adapter: bound.adapter().clone(),
            wb: bound.wb.clone(),
            runtime: Handle::current(),
        };
        Self {
            bound,
            runner,
            project: project.id,
        }
    }

    fn outside(&self, enabled: bool, keep_running: bool) -> GpuiOutside {
        let machine = Arc::new(GpuiMachine {
            host: self.bound.host.clone(),
            home: self.bound.dir.path().into(),
        });
        let api = Engine::here(Arc::new(Api::new(self.runner.wb.clone(), machine)));
        GpuiOutside {
            sessions: super::super::LocalSessions::new(
                api.clone(),
                enabled.then(|| self.runner.clone()),
                Arc::new(move || keep_running),
            ),
            api,
            runtime: self.runner.runtime.clone(),
            org: Arc::new(String::new),
            client: Arc::new(|| None),
            local_plans: Default::default(),
            changed: Arc::new(|| {}),
        }
    }

    pub(in crate::code_run) async fn approve(&self, peer: &'static str, needs_env: bool) -> ProfileId {
        self.change_profiles(move |owner, profiles| {
            let id = ProfileId::generate();
            profiles.insert(id, owner, profile(peer, needs_env))?;
            let review = profiles.review(id, owner)?;
            profiles.approve(id, owner, review)?;
            Ok(id)
        })
        .await
    }

    async fn change_profiles<T: Send + 'static>(
        &self,
        change: impl FnOnce(LocalScope, &mut Profiles) -> Result<T, String> + Send + 'static,
    ) -> T {
        self.runner
            .adapter
            .use_profiles(
                &self.runner.runtime,
                |_, _| BTreeMap::new(),
                move |_, _, owner, profiles| change(owner, profiles),
            )
            .await
            .expect("write fixture profiles")
    }

    pub(in crate::code_run) async fn start(&self, profile: ProfileId, prompt: &str) -> String {
        self.runner
            .start(profile, self.project.clone(), prompt.into())
            .await
            .expect("start custom session")
    }

    async fn event<T>(&self, id: &str, predicate: impl Fn(&WbEvent) -> Option<T>) -> T {
        wait_until(|| async {
            self.runner
                .events(id.into())
                .await
                .expect("read custom history")
                .into_iter()
                .find_map(|row| match row.body {
                    CustomEventBody::Event(event) => predicate(&event),
                    CustomEventBody::Gap | CustomEventBody::Missing { .. } => None,
                })
        })
        .await
    }

    async fn completed(&self, id: &str, turns: usize) {
        wait_until(|| async {
            let events = self.runner.events(id.into()).await.expect("read turn history");
            let count = events
                .iter()
                .filter(|row| {
                    matches!(
                    &row.body, CustomEventBody::Event(event) if matches!(
                        event.as_ref(), WbEvent::TurnEnd { status: TurnStatus::Completed, .. }
                    ))
                })
                .count();
            (count >= turns).then_some(())
        })
        .await;
    }

    pub(in crate::code_run) async fn ask(&self, id: &str) -> String {
        wait_until(|| async {
            let id = id.to_owned();
            self.runner
                .adapter
                .run_operation(&self.runner.runtime, move |adapter, epoch, _| {
                    adapter.with_runs(epoch, |runs| {
                        let process = runs.get_mut(&id).expect("fixture process remains live");
                        while let Ok(event) = process.events().try_recv() {
                            if let LocalEvent::Recorded {
                                event: WbEvent::Approval { request_id, .. },
                                ..
                            } = event
                            {
                                return Ok(Some(request_id));
                            }
                        }
                        Ok(None)
                    })
                })
                .await
                .expect("read published approval")
        })
        .await
    }

    async fn finish(&self, id: &str) {
        wait_until(|| async {
            let id = id.to_owned();
            self.runner
                .adapter
                .run_operation(&self.runner.runtime, move |adapter, epoch, _| {
                    adapter.with_runs(epoch, |runs| Ok((!runs.contains_key(&id)).then_some(())))
                })
                .await
                .expect("check process cleanup")
        })
        .await;
    }

    pub(in crate::code_run) async fn switch(&self, person: &str) {
        tokio::time::timeout(Duration::from_secs(10), self.bound.switch(person))
            .await
            .expect("drain custom runs on account change")
            .expect("account transition task")
            .expect("activate new account");
    }
}

pub(in crate::code_run) async fn wait_until<T, F: Future<Output = Option<T>>>(mut read: impl FnMut() -> F) -> T {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(result) = read().await {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("fixture reached the expected state")
}

fn profile(peer: &str, needs_env: bool) -> LocalProfile {
    let executable = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nexus-workbench/tests/fixtures/acp")
        .join(peer)
        .canonicalize()
        .expect("locate the offline peer");
    let args = if peer == "load" { vec!["--stdio"] } else { vec![] };
    let values = if needs_env {
        BTreeMap::from([("ACP_SAMPLE".to_owned(), "allowed".to_owned())])
    } else {
        BTreeMap::new()
    };
    let declaration = Profile::parse(
        &serde_json::json!({
            "version": 1, "name": peer, "protocol": "acp", "command": executable,
            "args": args, "env": values.keys().collect::<Vec<_>>(),
        })
        .to_string(),
    )
    .expect("parse fixture profile");
    LocalProfile::new(declaration, values).expect("create fixture profile")
}

#[tokio::test]
async fn a_live_peer_accepts_a_second_prompt_and_records_one_approval_answer() {
    let fixture = SessionFixture::new().await;
    let profile = fixture.approve("fresh", false).await;
    let id = fixture.start(profile, "session-id").await;
    fixture.completed(&id, 1).await;

    fixture
        .runner
        .prompt(id.clone(), "ask".into())
        .await
        .expect("send a second prompt to the fresh-only peer");
    let request = fixture.ask(&id).await;
    fixture
        .runner
        .decide(id.clone(), request.clone(), true)
        .await
        .expect("allow this request");
    assert!(fixture.runner.decide(id.clone(), request.clone(), false).await.is_err());
    fixture.completed(&id, 2).await;
    fixture
        .event(&id, |event| {
            matches!(
                event, WbEvent::ApprovalResolved { request_id, decision: Decision::Allow, .. }
                if request_id == &request
            )
            .then_some(())
        })
        .await;
    fixture
        .event(&id, |event| {
            matches!(event, WbEvent::Tool { id, .. } if id == "read-2").then_some(())
        })
        .await;
    fixture.runner.wb.drain_local_acp().await;
}

#[tokio::test]
async fn an_ended_peer_resumes_only_if_it_supports_load() {
    let fixture = SessionFixture::new().await;
    let load = fixture.approve("load", false).await;
    let fresh = fixture.approve("fresh", false).await;
    let resumed = fixture.start(load, "exit").await;
    fixture.finish(&resumed).await;
    let refused = fixture.start(fresh, "exit").await;
    fixture.finish(&refused).await;

    fixture
        .runner
        .prompt(resumed.clone(), "session-id".into())
        .await
        .expect("load the existing conversation");
    fixture.completed(&resumed, 1).await;
    let error = fixture
        .runner
        .prompt(refused, "session-id".into())
        .await
        .expect_err("fresh-only peer cannot load");
    assert!(error.contains("does not advertise session loading"), "{error}");
    assert_eq!(
        fixture.runner.threads().await.expect("persisted custom threads").len(),
        2
    );
    fixture.runner.wb.drain_local_acp().await;
}

#[tokio::test]
async fn switching_accounts_stops_the_peer_and_withdraws_its_pending_approval() {
    let fixture = SessionFixture::new().await;
    let profile = fixture.approve("load", false).await;
    let id = fixture.start(profile, "ask").await;
    let request = fixture.ask(&id).await;

    fixture.switch("account B").await;
    assert!(fixture.runner.prompt(id.clone(), "session-id".into()).await.is_err());
    assert!(fixture.runner.decide(id.clone(), request.clone(), true).await.is_err());
    assert!(fixture.runner.threads().await.expect("read B's history").is_empty());

    fixture.switch("account A").await;
    fixture
        .event(&id, |event| {
            matches!(
                event, WbEvent::ApprovalResolved { request_id, decision: Decision::Expired, .. }
                if request_id == &request
            )
            .then_some(())
        })
        .await;
    assert!(fixture.runner.decide(id, request, true).await.is_err());
}

#[tokio::test]
async fn resume_rechecks_revoked_and_reapproved_profile_revisions() {
    let fixture = SessionFixture::new().await;
    let revoked = fixture.approve("load", false).await;
    let edited = fixture.approve("load", false).await;
    let first = fixture.start(revoked, "exit").await;
    fixture.finish(&first).await;
    let second = fixture.start(edited, "exit").await;
    fixture.finish(&second).await;

    fixture
        .change_profiles(move |owner, profiles| {
            profiles.revoke(revoked, owner)?;
            profiles.edit(edited, owner, profile("load", false))?;
            let review = profiles.review(edited, owner)?;
            profiles.approve(edited, owner, review)?;
            Ok(())
        })
        .await;
    assert!(fixture.runner.prompt(first, "session-id".into()).await.is_err());
    assert!(
        fixture
            .runner
            .prompt(second, "session-id".into())
            .await
            .expect_err("the new approval cannot resume the old run")
            .contains("approval changed")
    );
}

#[tokio::test]
async fn lists_approved_profiles_with_environment_as_unlaunchable() {
    let fixture = SessionFixture::new().await;
    let blocked = fixture.approve("fresh", true).await;
    let ready = fixture.approve("fresh", false).await;
    let listed = fixture.runner.profiles().await.expect("list approved profiles");
    assert!(listed.iter().any(|entry| entry.id == ready && entry.launchable()));
    let listed = listed
        .iter()
        .find(|entry| entry.id == blocked)
        .expect("list the approved profile");
    assert!(!listed.launchable());
    let reason = "Desktop cannot supply this profile's environment variables.";
    assert_eq!(listed.reason, Some(reason));
    assert_eq!(
        fixture
            .runner
            .start(blocked, fixture.project, "session-id".into())
            .await
            .expect_err("refuse missing values"),
        reason,
    );
}

#[tokio::test]
async fn listing_a_changed_profile_preserves_its_stored_approval() {
    use std::os::unix::fs::symlink;

    let fixture = SessionFixture::new().await;
    let peers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nexus-workbench/tests/fixtures/acp");
    let command = fixture.bound.dir.path().join("local-agent");
    symlink(peers.join("fresh"), &command).unwrap();
    let definition = serde_json::json!({"version": 1, "name": "Local", "protocol": "acp", "command": command});
    let id = fixture
        .change_profiles(move |owner, profiles| {
            let id = ProfileId::generate();
            profiles.insert(
                id,
                owner,
                LocalProfile::new(Profile::parse(&definition.to_string())?, BTreeMap::new())?,
            )?;
            let review = profiles.review(id, owner)?;
            profiles.approve(id, owner, review)?;
            Ok(id)
        })
        .await;
    let replacement = fixture.bound.dir.path().join("replacement");
    symlink(peers.join("load"), &replacement).unwrap();
    std::fs::rename(replacement, command).unwrap();

    let entries = fixture.runner.profiles().await.unwrap();
    assert!(!entries.iter().find(|entry| entry.id == id).unwrap().launchable());
    fixture
        .change_profiles(move |owner, profiles| {
            assert!(profiles.approved_profiles(owner).any(|(profile, _)| profile == id));
            Ok(())
        })
        .await;
}

#[tokio::test]
async fn the_custom_peer_receives_the_id_that_outside_access_refuses() {
    let fixture = SessionFixture::new().await;
    let profile = fixture.approve("fresh", false).await;
    let id = fixture.start(profile, "session-id").await;
    let sent = fixture
        .event(&id, |event| match event {
            WbEvent::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .await;
    assert_eq!(sent, id);

    let outside = fixture.outside(true, false);
    let outside = nexus_task::spawn_blocking(move || {
        assert!(outside.is_session(&sent));
        assert!(!outside.is_session(&Uuid::now_v7().to_string()));
        assert!(!outside.is_session(&format!("urn:uuid:{sent}")));
        assert!(!outside.is_session("a standalone caller"));
        outside
    })
    .await
    .expect("check the outside caller");

    fixture.switch("account B").await;
    nexus_task::spawn_blocking(move || assert!(outside.is_session(&id)))
        .await
        .expect("the app still recognizes its session across account changes");
}

#[path = "outside_acp_tests.rs"]
mod outside_acp;
