use super::*;

#[tokio::test]
async fn verified_rename_revokes_live_memory_and_resumes_with_the_original_approval() {
    rename_and_resume(false).await;
}

#[tokio::test]
async fn interrupted_rename_keeps_old_memory_grants_revoked_through_restart() {
    rename_and_resume(true).await;
}

async fn rename_and_resume(interrupt_move: bool) {
    const INTERMEDIATE: &str = "offline|renamed-once";
    const RENAMED: &str = "offline|renamed";
    const ORG: &str = "stable-organization";
    let fixture = fixture(true);
    let (wb, project) = desktop(&fixture);
    wb.restore_local_acp_scope(&fixture.approvals, SCOPE, fixture.owner, ORG)
        .expect("bind the stable organization before approval");
    fixture.approve_profile(true, request(true, &["memory"]));

    let mut peer = launch(&fixture, &wb, &project);
    ready(&mut peer).await;
    let note = memory_result(&call(&fixture, &mut peer, tool("remember", json!({"text": "before rename"}))).await);
    let old_endpoint = endpoint(&fixture);
    let id = peer.id().to_owned();

    let history = wb.custom_acp_history();
    let mut original_registry = fixture.registry();
    let revision = original_registry
        .resolve(fixture.id, fixture.owner)
        .expect("approved profile")
        .revision();
    let selection = history
        .select(SessionIdentity::Acp(fixture.id), &mut original_registry)
        .expect("select the original approval");
    let start = history
        .prepare(selection, &mut original_registry)
        .expect("prepare the original approval");
    // Retain an authenticated probe on the same stop signal so it remains reachable after the peer drains.
    let tool_grant::Setup::Granted { pending, .. } =
        tool_grant::Pending::prepare(&wb, &start, &project, fixture.dir.path(), peer.control.stop.subscribe())
            .expect("prepare an original-scope probe")
    else {
        panic!("the original run has approved memory");
    };
    let (_probe, entries) = pending.activate().expect("activate the original-scope probe");
    let url = entries[0]["url"].as_str().expect("probe endpoint");
    let bearer = entries[0]["headers"][0]["value"].as_str().expect("probe authorization");
    nexus_client::install_tls();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .expect("loopback fixture client");
    let list = |endpoint: &str| {
        client
            .post(endpoint)
            .header("Authorization", bearer)
            .body(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string())
            .header("Content-Type", "application/json")
            .send()
    };
    assert_eq!(list(url).await.expect("original bearer works").status(), 200);

    assert!(
        wb.move_local_acp_scope(&fixture.approvals, SCOPE, RENAMED, fixture.owner, ORG)
            .is_err()
    );
    {
        let mut owner = fixture.host.0.lock().expect("withdraw the original owner");
        wb.request_stop_local_acp();
        *owner = None;
        fixture.host.3.fetch_add(1, std::sync::atomic::Ordering::Release);
    }
    assert_eq!(
        list(url).await.expect("withdrawal refuses the old bearer").status(),
        401
    );
    wb.drain_local_acp().await;
    peer.wait().await.expect("drain the original process");
    let wb = if interrupt_move {
        let approval = start.profile.run_approval().expect("capture the original approval key");
        let owner = fixture.owner;
        let scope = crate::store::custom::HistoryScope::new(SCOPE, owner.installation, owner.user)
            .expect("original history scope");
        crate::scope_rename::rename(&fixture.store_path(), SCOPE, INTERMEDIATE)
            .expect("move built-in rows to the intermediate handle");
        let interrupted =
            Profiles::move_desktop_scope(&fixture.approvals, SCOPE, INTERMEDIATE, owner, ORG, false, || {
                let Ok(approval) = approval.open() else {
                    panic!("open the old approval");
                };
                assert!(matches!(
                    approval.while_current(|| panic!("the rename must close grant admission")),
                    Err(crate::acp_profile::ApprovalCheck::Revoked)
                ));
                assert_eq!(wb.store().move_custom_scope(&scope, INTERMEDIATE)?, 1);
                Err::<(), _>("fixture interrupted after moving history".into())
            });
        assert_eq!(
            interrupted.expect_err("leave the A to B marker in place"),
            "fixture interrupted after moving history"
        );
        assert!(Profiles::open(&fixture.approvals, INTERMEDIATE, owner, |_, _| BTreeMap::new()).is_err());
        drop(wb);

        let restart = memory_workbench(&fixture);
        assert_eq!(
            list(url)
                .await
                .expect("restart keeps the original bearer revoked")
                .status(),
            401
        );
        assert!(
            restart
                .restore_local_acp_scope(&fixture.approvals, INTERMEDIATE, owner, "other-organization")
                .is_err()
        );
        assert!(Profiles::open(&fixture.approvals, INTERMEDIATE, owner, |_, _| BTreeMap::new()).is_err());
        crate::scope_rename::rename(&fixture.store_path(), INTERMEDIATE, RENAMED)
            .expect("move built-in rows to the final handle");
        restart
    } else {
        crate::scope_rename::rename(&fixture.store_path(), SCOPE, RENAMED).expect("move built-in rows");
        assert!(!matches!(
            wb.move_local_acp_scope(&fixture.approvals, SCOPE, RENAMED, fixture.owner, "other-organization"),
            Ok(true)
        ));
        wb
    };
    *fixture.host.5.lock().expect("set the new handle") = RENAMED;
    wb.set_scope(RENAMED);
    wb.restore_local_acp_scope(&fixture.approvals, RENAMED, fixture.owner, ORG)
        .expect("restore the verified destination");
    assert!(
        Profiles::pending_desktop_moves(&fixture.approvals, RENAMED, fixture.owner, ORG)
            .expect("read pending moves")
            .is_empty()
    );
    if interrupt_move {
        let mut obsolete = Profiles::open(&fixture.approvals, INTERMEDIATE, fixture.owner, |_, _| {
            fixture.values.clone()
        })
        .expect("open the intermediate scope after recovery");
        assert!(obsolete.resolve(fixture.id, fixture.owner).is_none());
    }
    assert!(fixture.registry().resolve(fixture.id, fixture.owner).is_none());
    assert!(
        wb.store()
            .custom_project_paths()
            .expect("read renamed project registrations")
            .iter()
            .any(|(id, path)| id == &project && path == fixture.dir.path())
    );

    let mut renamed = Profiles::open(&fixture.approvals, RENAMED, fixture.owner, |_, _| {
        fixture.values.clone()
    })
    .expect("open the renamed registry");
    assert_eq!(
        renamed
            .resolve(fixture.id, fixture.owner)
            .expect("keep the approval")
            .revision(),
        revision
    );
    let resume =
        |registry: &mut Profiles, cwd: &Path| wb.start_local_acp(StartLocal::Resume { id: &id }, registry, cwd);
    let other = LocalScope {
        user: Uuid::new_v4(),
        ..fixture.owner
    };
    *fixture.host.0.lock().expect("activate a different account") = Some(other);
    assert!(resume(&mut renamed, fixture.dir.path()).is_err());

    *fixture.host.0.lock().expect("activate the verified owner") = Some(fixture.owner);
    let other_project = tempfile::tempdir().expect("create a second checkout");
    wb.store()
        .add_project(other_project.path(), 2)
        .expect("register another project");
    assert!(resume(&mut renamed, other_project.path()).is_err());

    let mut resumed = resume(&mut renamed, fixture.dir.path()).expect("resume the original project");
    ready(&mut resumed).await;
    let new_endpoint = endpoint(&fixture);
    assert_ne!(new_endpoint, old_endpoint);
    assert_eq!(
        list(&new_endpoint)
            .await
            .expect("refuse replay on the new endpoint")
            .status(),
        401
    );
    assert_eq!(list(url).await.expect("old endpoint stays revoked").status(), 401);
    let recalled = memory_result(&call(&fixture, &mut resumed, tool("recall", json!({"id": note["id"]}))).await);
    assert!(recalled.to_string().contains("before rename"));
    resumed.stop().await.expect("stop the resumed process");
}
