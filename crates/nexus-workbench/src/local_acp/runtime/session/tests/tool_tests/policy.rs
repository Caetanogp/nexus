use super::*;

#[tokio::test]
async fn a_unique_registered_alias_can_launch_at_its_canonical_root() {
    let fixture = fixture(true);
    fixture.approve_profile(true, request(true, &["memory"]));
    let (wb, _) = desktop(&fixture);
    let folder = tempfile::tempdir().expect("alias fixture folder");
    let root = folder.path().join("project");
    let alias = folder.path().join("alias");
    std::fs::create_dir(&root).expect("create the project");
    std::os::unix::fs::symlink(&root, &alias).expect("create the unique alias");
    let project = wb.store().add_project(&alias, 1).expect("register the unique alias");
    let mut process = fixture
        .fresh_at(&wb, &project.id, &alias)
        .expect("resolve the trusted alias on launch");
    ready(&mut process).await;
    memory_result(&call(&fixture, &mut process, tool("recall", json!({}))).await);
    process.stop().await.expect("stop the alias fixture");
}

#[tokio::test]
async fn a_new_nested_project_with_memory_off_revokes_the_old_cwd_grant() {
    let fixture = fixture(true);
    fixture.approve_profile(true, request(true, &["memory"]));
    let (wb, outer) = desktop(&fixture);
    let nested = fixture.dir.path().join("nested");
    std::fs::create_dir(&nested).expect("create the nested folder");
    let mut process = fixture
        .fresh_at(&wb, &outer, &nested)
        .expect("start in the only registered project");
    ready(&mut process).await;
    memory_result(&call(&fixture, &mut process, tool("recall", json!({}))).await);

    let parent = tempfile::tempdir().expect("project alias fixture");
    let alias = parent.path().join("nested-alias");
    std::os::unix::fs::symlink(&nested, &alias).expect("point an alias at the live cwd");
    let inner = wb
        .store()
        .add_project(&alias, 1)
        .expect("register a new nested project");
    wb.set_memory_sharing(&inner.id, Sharing::Off)
        .expect("disable the nested project's memory");
    assert_eq!(
        call(&fixture, &mut process, tool("remember", json!({"text": "stale write"}))).await["status"],
        401
    );
    assert!(
        wb.config()
            .memory
            .expect("fixture memory")
            .entries_with_issues(None)
            .expect("read memory")
            .entries
            .is_empty()
    );
    process.stop().await.expect("stop old run");
    let resumed = wb.start_local_acp(
        StartLocal::Resume { id: process.id() },
        &mut fixture.registry(),
        &nested,
    );
    assert!(
        resumed
            .err()
            .expect("ambiguous resume must fail")
            .contains("more than one")
    );
}

#[tokio::test]
async fn cwd_cannot_borrow_memory_from_another_project_on_start_or_resume() {
    let fixture = fixture(true);
    fixture.approve_profile(true, request(true, &["memory"]));
    let (wb, project_a) = desktop(&fixture);
    let folder_b = tempfile::tempdir().expect("second project folder");
    let project_b = wb.store().add_project(folder_b.path(), 1).expect("register project B");
    wb.set_memory_sharing(&project_b.id, Sharing::Off)
        .expect("project B has no memory");

    let mut process = launch(&fixture, &wb, &project_a);
    ready(&mut process).await;
    memory_result(
        &call(
            &fixture,
            &mut process,
            tool("remember", json!({"text": "project A fixture note"})),
        )
        .await,
    );
    process.stop().await.expect("stop project A");

    let error = fixture
        .fresh_at(&wb, &project_a, folder_b.path())
        .err()
        .expect("reject another project's folder");
    assert!(error.contains("different registered"));
    let resumed = wb.start_local_acp(
        StartLocal::Resume { id: process.id() },
        &mut fixture.registry(),
        folder_b.path(),
    );
    assert!(
        resumed
            .err()
            .expect("resume stays in project A")
            .contains("different registered")
    );

    let alias = fixture.dir.path().join("other-project");
    std::os::unix::fs::symlink(folder_b.path(), &alias).expect("make a synthetic symlink escape");
    assert!(
        fixture
            .fresh_at(&wb, &project_a, &alias)
            .err()
            .expect("reject symlink")
            .contains("symlink")
    );
    let nested = fixture.dir.path().join("nested");
    std::fs::create_dir(&nested).expect("create nested project root");
    let nested_alias = folder_b.path().join("nested-alias");
    std::os::unix::fs::symlink(&nested, &nested_alias).expect("create a registered alias");
    let alias_project = wb
        .store()
        .add_project(&nested_alias, 1)
        .expect("register the alias project");
    wb.set_memory_sharing(&alias_project.id, Sharing::Off)
        .expect("disable memory in the aliased project");
    assert!(
        fixture
            .fresh_at(&wb, &project_a, &nested)
            .err()
            .expect("reject ambiguous project")
            .contains("more than one")
    );
    let resumed = wb.start_local_acp(
        StartLocal::Resume { id: process.id() },
        &mut fixture.registry(),
        &nested,
    );
    assert!(
        resumed
            .err()
            .expect("reject an ambiguous alias on resume")
            .contains("more than one")
    );

    let mut off = fixture
        .fresh_at(&wb, &project_b.id, folder_b.path())
        .expect("start project B with no grant");
    ready(&mut off).await;
    assert_eq!(
        call(&fixture, &mut off, tool("recall", json!({}))).await["status"],
        "no-server"
    );
    off.stop().await.expect("stop project B");
}

#[tokio::test]
async fn a_registered_git_worktree_uses_its_owning_projects_memory_policy() {
    let fixture = fixture(true);
    fixture.approve_profile(true, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let folder = tempfile::tempdir().expect("linked worktree fixture");
    let worktree = folder.path().join("linked");
    let git = |args: &[&str]| {
        let mut command = vec![
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=Offline",
            "-c",
            "user.email=offline@example.invalid",
        ];
        command.extend_from_slice(args);
        crate::git::git(fixture.dir.path(), &command).expect("local Git fixture command");
    };
    git(&["init", "--template="]);
    git(&["commit", "--allow-empty", "-m", "fixture"]);
    git(&[
        "worktree",
        "add",
        "--detach",
        worktree.to_str().expect("UTF-8 fixture path"),
    ]);
    let unrelated = folder.path().join("separate");
    let gitdir = folder.path().join("separate-metadata");
    git(&[
        "init",
        "--template=",
        "--separate-git-dir",
        gitdir.to_str().expect("UTF-8 gitdir"),
        unrelated.to_str().expect("UTF-8 checkout"),
    ]);
    wb.store()
        .add_project(&unrelated, 1)
        .expect("register unrelated separate checkout");
    let mut process = fixture
        .fresh_at(&wb, &project, &worktree)
        .expect("start the registered worktree");
    ready(&mut process).await;
    memory_result(&call(&fixture, &mut process, tool("recall", json!({}))).await);
    let alias = folder.path().join("second-project");
    std::os::unix::fs::symlink(&worktree, &alias).expect("alias the linked worktree");
    let other = wb.store().add_project(&alias, 1).expect("register the worktree alias");
    wb.set_memory_sharing(&other.id, Sharing::Off)
        .expect("disable memory in the worktree alias");
    assert_eq!(
        call(&fixture, &mut process, tool("recall", json!({}))).await["status"],
        401
    );
    process.stop().await.expect("stop the worktree peer");
    assert!(
        fixture
            .fresh_at(&wb, &project, &worktree)
            .err()
            .expect("reject worktree aliases")
            .contains("more than one")
    );
    let resumed = wb.start_local_acp(
        StartLocal::Resume { id: process.id() },
        &mut fixture.registry(),
        &worktree,
    );
    assert!(
        resumed
            .err()
            .expect("reject the aliased worktree on resume")
            .contains("more than one")
    );
}

#[tokio::test]
async fn idle_policy_withdrawal_cannot_reactivate_an_original_bearer() {
    for global in [true, false] {
        let fixture = fixture(true);
        fixture.approve_profile(true, request(true, &["memory"]));
        let (wb, project) = desktop(&fixture);
        let memory = wb.config().memory.expect("fake memory store");
        let mut process = launch(&fixture, &wb, &project);
        ready(&mut process).await;
        let old = endpoint(&fixture);
        memory_result(&call(&fixture, &mut process, tool("recall", json!({}))).await);

        if global {
            memory.set_enabled(false).expect("disable global memory");
        } else {
            wb.set_memory_sharing(&project, Sharing::Off)
                .expect("disable project memory");
        }
        let mut disabled = launch(&fixture, &wb, &project);
        ready(&mut disabled).await;
        assert!(wb.custom_acp_history().events(disabled.id()).expect("read disabled run history").iter().any(|event| {
            matches!(&event.body, CustomEventBody::Event(event) if matches!(&**event, WbEvent::Notice { text } if text.contains("memory is off")))
        }));
        if global {
            memory.set_enabled(true).expect("reenable global memory");
        } else {
            wb.set_memory_sharing(&project, Sharing::Shared)
                .expect("reenable project memory");
        }
        assert_eq!(
            call(&fixture, &mut process, tool("recall", json!({}))).await["status"],
            401
        );
        assert_eq!(
            call(&fixture, &mut disabled, tool("recall", json!({}))).await["status"],
            "no-server"
        );
        disabled.stop().await.expect("stop the disabled run");
        process.stop().await.expect("stop the withdrawn run");

        let mut fresh = launch(&fixture, &wb, &project);
        ready(&mut fresh).await;
        assert_ne!(endpoint(&fixture), old);
        memory_result(&call(&fixture, &mut fresh, tool("recall", json!({}))).await);
        fresh.stop().await.expect("stop the new grant");
    }
}

#[tokio::test]
async fn a_nested_gitfile_checkout_starts_with_memory_off_and_cannot_borrow_parent_memory() {
    let fixture = fixture(true);
    fixture.approve_profile(false, request(true, &["memory"]));
    let (wb, project) = desktop(&fixture);
    let parent = fixture.dir.path();
    let nested = parent.join("nested");
    let git = |args: &[&str]| crate::git::git(parent, args).expect("local Git fixture");
    git(&["init", "--template="]);
    std::fs::create_dir(parent.join(".git/modules")).expect("create submodule metadata container");
    let gitdir = parent.join(".git/modules/nested");
    git(&[
        "init",
        "--template=",
        "--separate-git-dir",
        gitdir.to_str().expect("UTF-8 gitdir"),
        nested.to_str().expect("UTF-8 nested folder"),
    ]);
    let refused = fixture
        .fresh_at(&wb, &project, &nested)
        .err()
        .expect("refuse parent grant");
    assert!(refused.contains("a different Git checkout"), "{refused}");
    wb.set_memory_sharing(&project, Sharing::Off)
        .expect("disable project memory");
    let mut process = fixture
        .fresh_at(&wb, &project, &nested)
        .expect("start without a memory grant");
    ready(&mut process).await;
    assert_eq!(
        call(&fixture, &mut process, tool("recall", json!({}))).await["status"],
        "no-server"
    );
    process.stop().await.expect("stop fixture peer");
}
