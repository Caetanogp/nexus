use std::path::Path;

use nexus_agent_memory::{Repository, Sharing, Source, Store};
use nexus_workbench::event::SessionAgent;
use nexus_workbench::local_provider::Run;
use nexus_workbench::mcp_servers::{self, McpServer, SessionMcp, Values};
use nexus_workbench::{Launch, process::Spawn};
use serde_json::json;

use super::{INDEX, NOTE, Setup, assert_absent, cleanup, request, root, seed, setup, startup};

#[tokio::test]
async fn signed_out_subscription_with_a_settings_nexus_server_gets_no_memory() {
    let s = setup("signed-out-subscription");
    seed(&Store::new(s.root.join("shared-memory")));
    let agent = SessionAgent::Antigravity;
    let custom: McpServer =
        serde_json::from_value(json!({"name":"nexus", "command":"custom-fixture"})).expect("Settings server");
    assert!(
        mcp_servers::builtin(
            std::slice::from_ref(&custom),
            "/fixture",
            "https://example.test",
            "token"
        )
        .is_none()
    );
    let mut alias = custom.clone();
    alias.name = "notes".into();
    assert_no_local_memory(&s, agent, None, &[custom, alias], &["notes"]).await;
    cleanup(s).await;
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn opencode_saved_provider_configuration_gets_no_memory() {
    let s = setup("opencode-saved-provider");
    seed(&Store::new(s.root.join("shared-memory")));
    let run = Run {
        id: nexus_providers::InstanceId::new("key:fixture".into()),
        kind: nexus_providers::ProviderKind::ApiKey,
        native_mcp: Default::default(),
    };
    assert_no_local_memory(&s, SessionAgent::Opencode, Some(run), &[], &[]).await;
    cleanup(s).await;
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn opencode_with_a_cloud_copy_gets_no_memory_if_the_launcher_grant_fails() {
    let s = setup("opencode-cloud-failed-grant");
    super::install_copy(&s);
    let agent = SessionAgent::Opencode;
    let (server, values) =
        mcp_servers::builtin(&[], "/fixture", "https://example.test", "token").expect("built-in server");
    let servers = mcp_servers::session(agent, &[server], &values).expect("ACP launchables");
    *s.host.session_mcp.lock().expect("fake launch configuration") = SessionMcp::unstarted(&servers);
    root(&s, request(&s, agent)).await;
    assert_absent(&startup(&s, agent));
    cleanup(s).await;
}

async fn assert_no_local_memory(
    s: &Setup,
    agent: SessionAgent,
    local_provider: Option<Run>,
    servers: &[McpServer],
    expected_names: &[&str],
) {
    let mut launch = Launch {
        attribution: None,
        spawn: Spawn {
            program: s.root.join("fake-agent"),
            args: vec![],
            env: Default::default(),
            cwd: s.root.join("repo"),
        },
        nexus_session: None,
        subscription_usage: None,
        local_run: Some("local_fixture".into()),
        local_provider,
        model: None,
        session_mcp: SessionMcp::default(),
    };
    mcp_servers::configure_local(
        &mut launch,
        agent,
        Some(Path::new("/fixture")),
        servers,
        &Values::new(),
        |_, _| Some(("127.0.0.1:4123".into(), "fixture-token".into())),
    );
    assert!(!launch.session_mcp.app_servers.nexus);
    assert_eq!(launch.session_mcp.names(), expected_names);
    *s.host.session_mcp.lock().expect("fake launch configuration") = launch.session_mcp;
    root(s, request(s, agent)).await;
    assert_absent(&startup(s, agent));
}

#[tokio::test]
async fn repository_choice_and_review_worktrees_limit_which_notes_acp_reads() {
    for agent in [
        SessionAgent::Antigravity,
        #[cfg(feature = "grok")]
        SessionAgent::Grok,
        #[cfg(feature = "opencode")]
        SessionAgent::Opencode,
    ] {
        let s = setup(&format!("{}-repository-memory", agent.as_str()));
        let store = Store::new(s.root.join("shared-memory"));
        seed(&store);

        let worktree = super::super::review_worktree(&s);
        let repository = Repository::discover(&s.root.join("repo")).expect("fixture repository");
        let repo_note = "Review the green fixture";
        store
            .remember(repository.scope(), Source::Person, repo_note)
            .expect("save repository note");

        s.workbench
            .set_memory_sharing(&s.project, Sharing::Repository)
            .expect("repository-only memory");
        let regular = root(&s, request(&s, agent)).await;
        assert_repository_prompt(&s, agent, &regular.id, repo_note);

        s.workbench
            .set_memory_sharing(&s.project, Sharing::Shared)
            .expect("shared memory");
        let mut review = request(&s, agent);
        review.worktree = Some(worktree);
        let reviewed = root(&s, review).await;
        assert_repository_prompt(&s, agent, &reviewed.id, repo_note);
        cleanup(s).await;
    }
}

fn assert_repository_prompt(s: &Setup, agent: SessionAgent, thread: &str, repo_note: &str) {
    let prompt = startup(s, agent);
    let (_, index) = prompt.split_once(INDEX).expect("startup index");
    assert!(index.contains("[repo]") && index.contains(repo_note), "{index}");
    assert!(
        !index
            .lines()
            .any(|line| line.starts_with("- ") && line.contains("[shared]")),
        "{index}"
    );
    assert!(!index.contains(NOTE), "{index}");
    let launches = crate::support::launches_of(s, thread);
    assert_eq!(launches.last().expect("launch").memory_sharing, Sharing::Repository);
}
