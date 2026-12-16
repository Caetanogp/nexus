use std::collections::HashMap;

use serde_json::json;

use super::*;
use crate::hooks::{HookEvent, folder};

const NOW: i64 = 1_000_000_000;

fn summary(title: &str) -> ThreadSummary {
    serde_json::from_value(json!({
        "id": "t1", "projectId": "p1", "title": title, "agent": "claude", "model": null,
        "permissionMode": "default", "via": "subscription", "status": "idle", "costUsd": 0.0,
        "nexusSessions": [], "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 7,
        "archived": false,
    }))
    .expect("summary")
}

fn project(name: &str, path: &str) -> Project {
    serde_json::from_value(json!({ "id": "p1", "name": name, "path": path, "branch": "main", "addedAt": 1 }))
        .expect("project")
}

fn vars(ready: &Ready) -> HashMap<&str, &str> {
    ready
        .env
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

fn events(fires: Vec<Fire>) -> Vec<(HookEvent, String)> {
    fires.into_iter().map(|fire| (fire.event, fire.key)).collect()
}

#[test]
fn a_change_pushed_live_fires_as_a_local_session_s_does() {
    let before = summary("Fix");
    let mut after = before.clone();
    after.aside.settled_at = Some(NOW - 5);
    after.aside.snoozed_until = Some(NOW + 60_000);
    after.archived = true;
    assert_eq!(
        events(changed(&before, &after, true, NOW)),
        [
            (HookEvent::Settled, (NOW - 5).to_string()),
            (HookEvent::Snoozed, (NOW + 60_000).to_string()),
            (HookEvent::Archived, "7".to_string()),
        ]
    );
    assert!(changed(&after, &after, true, NOW).is_empty(), "nothing new");
    assert!(changed(&after, &before, true, NOW).is_empty(), "back in the list");
}

#[test]
fn a_change_read_at_a_connect_fires_only_a_fresh_settle() {
    let before = summary("Fix");
    let mut after = before.clone();
    after.aside.settled_at = Some(NOW - 5);
    after.aside.snoozed_until = Some(NOW + 60_000);
    after.archived = true;
    let fires = events(changed(&before, &after, false, NOW));
    assert_eq!(fires, [(HookEvent::Settled, (NOW - 5).to_string())]);
    after.aside.settled_at = Some(NOW - FRESH_MS - 1);
    assert!(changed(&before, &after, false, NOW).is_empty());
    assert!(fresh(NOW - FRESH_MS, NOW) && !fresh(NOW - FRESH_MS - 1, NOW));
}

#[test]
fn a_path_on_the_machine_is_never_a_folder_here() {
    let mut session = summary("Fix");
    session.worktree = Some(
        serde_json::from_value(json!({ "path": "/tmp", "branch": "nexus/fix", "base": "origin/main" }))
            .expect("worktree"),
    );
    let there = project("api", "/");
    let mine = project("my-api", "/home/me/api");
    let mut on = Session {
        machine: "m1",
        machine_name: "build-box",
        summary: &session,
        project: Some(&there),
        here: Some(&mine),
        no_folder: Path::new("/data/hooks-no-project"),
    };
    let fire = || Fire::plain(HookEvent::Archived, "t1", "k".into());
    let here = ready(fire(), &on).expect("ready");
    assert_eq!(here.cwd, Path::new("/home/me/api"));
    assert_eq!(here.fire.thread_id, "m1/t1");
    assert_eq!((here.session_id.as_str(), here.machine.as_deref()), ("t1", Some("m1")));
    let env = vars(&here);
    assert_eq!(env["NEXUS_SESSION_ID"], "t1");
    assert_eq!(env["NEXUS_PROJECT"], "my-api");
    assert_eq!(env["NEXUS_PROJECT_PATH"], "/home/me/api");
    assert_eq!(env["NEXUS_WORKTREE"], "");
    assert_eq!(env["NEXUS_BRANCH"], "nexus/fix");
    assert_eq!(env["NEXUS_MACHINE"], "build-box");

    // The worktree's path is a real folder here (`/tmp`), and so is the project's (`/`): neither is used.
    on.here = None;
    let nowhere = ready(fire(), &on).expect("ready");
    assert_eq!(nowhere.cwd, Path::new("/data/hooks-no-project"));
    let env = vars(&nowhere);
    assert_eq!(
        (env["NEXUS_PROJECT"], env["NEXUS_PROJECT_PATH"], env["NEXUS_WORKTREE"]),
        ("api", "", "")
    );
    // A local session's rule would have run there.
    #[cfg(unix)]
    assert_eq!(folder(&session, Some(&there)), Path::new("/tmp"));
    #[cfg(not(unix))]
    let _ = folder;
}

#[test]
fn what_a_machine_says_is_checked_before_a_variable_holds_it() {
    let mut session = summary("a\nb\0c & calc %PATH%");
    session.worktree = Some(
        serde_json::from_value(json!({
            "path": "/w", "branch": "--upload-pack=x", "base": "main", "pullRequest": "file:///etc/passwd"
        }))
        .expect("worktree"),
    );
    let on = Session {
        machine: "m1",
        machine_name: "box",
        summary: &session,
        project: None,
        here: None,
        no_folder: Path::new("/n"),
    };
    let fire = Fire::check_failed("t1", "build\r\nx", Some("https://ci.example/1?a=1&b=2"));
    let unix = ready_for(fire.clone(), &on, false).expect("ready");
    let env = vars(&unix);
    assert_eq!(env["NEXUS_SESSION_TITLE"], "a b c & calc %PATH%");
    assert_eq!((env["NEXUS_BRANCH"], env["NEXUS_PULL_REQUEST"]), ("", ""));
    assert_eq!(env["NEXUS_CHECK_NAME"], "build  x");
    assert_eq!(env["NEXUS_CHECK_URL"], "https://ci.example/1?a=1&b=2");
    // `cmd` reads a variable's text as part of the command line: nothing it acts on is left.
    let windows = ready_for(fire.clone(), &on, true).expect("ready");
    let env = vars(&windows);
    assert_eq!(env["NEXUS_SESSION_TITLE"], "a b c   calc  PATH ");
    assert_eq!(env["NEXUS_CHECK_URL"], "");

    for id in ["", "../../x", "-rf", "a/b", "a b", "$(x)", ".."] {
        let mut odd = session.clone();
        odd.id = id.into();
        let on = Session { summary: &odd, ..on };
        assert_eq!(ready(fire.clone(), &on), None, "{id:?}");
    }
}
