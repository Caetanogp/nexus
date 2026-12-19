//! Session launches share the app's active sign-in. These tests never touch the OS credential store.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn host(gateway: &str, client: crate::backend::SessionClient) -> GpuiHost {
    let (events, _) = unbounded();
    GpuiHost {
        local_providers_opt_in: LocalProvidersOptIn::Disabled,
        sign_in: Arc::new(RwLock::new(SignIn {
            gateway: gateway.into(),
            client,
        })),
        scope: Arc::new(RwLock::new(format!("{gateway}|org").into())),
        source_generation: std::sync::atomic::AtomicU64::new(0),
        draft_admission: Default::default(),
        result_revisions: Default::default(),
        data: PathBuf::new(),
        prices: Arc::default(),
        agent_models: Arc::default(),
        events: Mutex::new(events),
        titles: Mutex::default(),
        agents: Default::default(),
        app: OnceLock::new(),
        mcp_setup: Default::default(),
        sync: Arc::default(),
        acp_proposals: None,
    }
}

fn request(scope: &str) -> LaunchRequest {
    LaunchRequest {
        thread_id: "thread".into(),
        agent: SessionAgent::Codex,
        cwd: PathBuf::new(),
        model: None,
        via: Via::Subscription,
        required_payer: None,
        provider: None,
        account_dir: None,
        args: Vec::new(),
        scope: scope.into(),
        prompt_counts: None,
        memory_sharing: Default::default(),
    }
}

#[test]
fn a_launch_reads_one_active_client_and_honors_sign_out() {
    nexus_client::install_tls();
    let client = Client::new(crate::gateway::client_options(GATEWAY, Some("nxc_active".into())));
    let active = Arc::new(Mutex::new(Some(client)));
    let reads = Arc::new(AtomicUsize::new(0));
    let source = {
        let (active, reads) = (active.clone(), reads.clone());
        Arc::new(move || {
            reads.fetch_add(1, Ordering::SeqCst);
            active.lock().unwrap().clone()
        })
    };
    let host = host(GATEWAY, source);
    assert_eq!(host.token().as_deref(), Some("nxc_active"));
    let before = reads.load(Ordering::SeqCst);
    // A scope refusal stops before any network call or agent process. It still passes the sign-in guard.
    let error = futures::executor::block_on(host.launch(request("another|org"))).unwrap_err();
    assert!(error.contains("another organization"), "{error}");
    assert_eq!(
        reads.load(Ordering::SeqCst),
        before + 1,
        "one snapshot supplies both client and token"
    );

    *active.lock().unwrap() = None;
    let error = futures::executor::block_on(host.launch(request(&host.scope()))).unwrap_err();
    assert_eq!(error, "Sign in to Nexus to start Codex.");
    assert!(host.session_choice_identity().is_none());
}

#[test]
fn a_client_for_another_gateway_never_authorizes_a_session() {
    nexus_client::install_tls();
    let other = Client::new(crate::gateway::client_options(
        "http://127.0.0.1:10",
        Some("nxc_other".into()),
    ));
    let host = host(GATEWAY, Arc::new(move || Some(other.clone())));
    assert!(host.client().is_none());
    assert!(host.token().is_none());
    assert!(
        host.sign_in().is_none(),
        "the background service receives no mismatched credential"
    );
    let error = futures::executor::block_on(host.launch(request(&host.scope()))).unwrap_err();
    assert_eq!(error, "Sign in to Nexus to start Codex.");
}

#[cfg(unix)]
#[test]
fn opencode_read_permissions_reach_desktop_and_the_services_sign_in_paths() {
    use nexus_desktop_core::settings::{self, Settings};

    const CHILD: &str = "NEXUS_OPENCODE_READ_SETTINGS_TEST";
    if std::env::var_os(CHILD).is_none() {
        let output = nexus_workbench::process::command(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "code_run::tests::sign_in::opencode_read_permissions_reach_desktop_and_the_services_sign_in_paths",
            ])
            .env(CHILD, "1")
            .output()
            .expect("run the settings test in a separate process");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let file = crate::desktop_settings::file().expect("test settings");

    nexus_client::install_tls();
    let client = Client::new(crate::gateway::client_options(GATEWAY, Some("fixture-token".into())));
    let signed_in = host(GATEWAY, Arc::new(move || Some(client.clone())));
    let mut signed_out = host(GATEWAY, Arc::new(|| None));
    signed_out.scope = Arc::new(RwLock::new("|".into()));
    signed_out.local_providers_opt_in = LocalProvidersOptIn::Enabled(nexus_workbench::provider::LocalProviders {
        keys: Arc::new(nexus_desktop_core::provider_keys::OsProviderKeys),
    });

    for (saved, expected) in [(None, false), (Some(true), true), (Some(false), false)] {
        let settings = Settings {
            opencode_allow_mcp_reads: saved,
            ..Settings::default()
        };
        settings::save(&file, &settings).expect("save Nexus settings");

        assert_eq!(signed_in.opencode_allow_mcp_reads(), expected);
        assert_eq!(signed_out.opencode_allow_mcp_reads(), expected);
        let handed = |hello: Value, field: &str| {
            serde_json::from_value::<nexus_workbench::mcp_servers::Handed>(hello[field].clone())
                .expect("MCP handoff")
                .opencode_allow_mcp_reads
        };
        assert_eq!(handed(signed_in.sign_in().expect("sign-in"), "mcp"), expected);
        assert_eq!(
            handed(signed_out.service_session().expect("signed-out hello"), "localMcp"),
            expected
        );
    }
}

#[test]
fn saving_opencode_read_permissions_updates_a_linked_server() {
    use crate::machines::tests::{Fake, machines, settings, until};

    let data = tempfile::tempdir().expect("test data");
    let (runner, _) = CodeRunner::start_in(data.path().to_path_buf(), GATEWAY, "|", quick(Duration::from_secs(600)))
        .expect("open the workbench")
        .expect("own the test store");
    runtime().block_on(async {
        let fake = Fake::new(nexus_workbench::api::PROTOCOL);
        let linked = machines(&fake);
        let mut saved = settings(&[("m1", "me@box")]);
        linked.sync(&saved);

        for allowed in [true, false] {
            saved.opencode_allow_mcp_reads = Some(allowed);
            runner.apply_settings_to(&saved, linked.clone());
            until("the OpenCode permission choice", || {
                fake.host.lock().is_ok_and(|host| {
                    host.handed
                        .iter()
                        .rev()
                        .find(|(call, _)| call == nexus_workbench::mcp_servers::SERVICE_CALL)
                        .is_some_and(|(_, body)| {
                            serde_json::from_value::<nexus_workbench::mcp_servers::Handed>(body.clone())
                                .is_ok_and(|mcp| mcp.opencode_allow_mcp_reads == allowed)
                        })
                })
            })
            .await;
        }
        linked.shutdown();
    });
}

#[test]
fn an_early_sign_in_keeps_saved_providers_signed_out() {
    const LOCAL_SCOPE: &str = "|";

    nexus_client::install_tls();
    let client = Client::new(crate::gateway::client_options(GATEWAY, Some("nxc_active".into())));
    let mut host = host(GATEWAY, Arc::new(move || Some(client.clone())));
    host.scope = Arc::new(RwLock::new(LOCAL_SCOPE.into()));
    assert_eq!(
        host.check_saved_provider_owner().unwrap_err(),
        "Sign out of Nexus to use this provider on this computer."
    );
    assert!(
        host.sign_in().is_none(),
        "the service cannot adopt a signed-in local scope"
    );
}

#[test]
fn retrying_an_unreachable_service_keeps_its_displayed_status() {
    use nexus_remote::machine::Status;
    let mut shown = Status::Connecting { attempt: 1 };
    let unreachable = |retry_in_secs| Status::Unreachable {
        error: "offline".into(),
        retry_in_secs,
    };
    assert!(update_presented_service_status(&mut shown, &unreachable(1)));
    assert!(!update_presented_service_status(
        &mut shown,
        &Status::Connecting { attempt: 2 }
    ));
    assert!(!update_presented_service_status(&mut shown, &unreachable(5)));
    assert!(matches!(shown, Status::Unreachable { .. }));
    assert!(update_presented_service_status(
        &mut shown,
        &Status::Connecting { attempt: 1 }
    ));
}

#[test]
fn cloud_sessions_follow_the_active_sign_in() {
    nexus_client::install_tls();
    let client = Client::new(crate::gateway::client_options(GATEWAY, Some("nxc_active".into())));
    let active = Arc::new(Mutex::new(Some(client)));
    let source = {
        let active = active.clone();
        Arc::new(move || active.lock().unwrap().clone())
    };
    let host = host(GATEWAY, source);
    assert!(
        host.cloud_sessions().is_some(),
        "a signed-in host starts cloud subsessions"
    );

    let other = Client::new(crate::gateway::client_options(
        "http://127.0.0.1:10",
        Some("nxc_other".into()),
    ));
    *active.lock().unwrap() = Some(other);
    assert!(
        host.cloud_sessions().is_none(),
        "a client for another Gateway never starts a cloud session"
    );
    *active.lock().unwrap() = None;
    assert!(host.cloud_sessions().is_none(), "signed out");
}
