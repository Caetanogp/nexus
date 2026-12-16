//! A session in a project whose folder is no repository but holds the project's repositories (project_place.rs): its
//! agent's instructions name the project and each repository, so it works in them instead of saying it has no code.
//! The stand-in `claude` records what it was started with (`FAKE_LAUNCH_RECORD`).

use crate::support;

use std::time::{Duration, Instant};

use serde_json::Value;
use support::*;

/// The text of the instructions file Claude Code was last started with.
async fn launched_instructions(s: &Setup) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let args: Vec<String> = std::fs::read_to_string(s.root.join("launch.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|value| {
                value["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|arg| arg.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(at) = args.iter().position(|arg| arg == "--append-system-prompt-file") {
            return std::fs::read_to_string(&args[at + 1]).unwrap_or_else(|e| panic!("{e}"));
        }
        assert!(Instant::now() < deadline, "no launch recorded: {args:?}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn an_agent_in_a_folder_of_repositories_is_told_what_it_holds() {
    let s = setup_with("project-place", bounded(), false, |config| config);
    let api = s.root.join("repo/api");
    std::fs::create_dir_all(&api).expect("a folder");
    git(&api, &["init", "--quiet", "--initial-branch", "main"]);
    git(&api, &["remote", "add", "origin", "git@github.com:acme/api.git"]);
    s.host.extra.lock().unwrap_or_else(|p| p.into_inner()).insert(
        "FAKE_LAUNCH_RECORD".into(),
        s.root.join("launch.json").to_string_lossy().into_owned(),
    );

    let thread = root(&s, new_root(&s.project, "where is the code?")).await;
    let text = launched_instructions(&s).await;
    assert!(text.contains("is not a git repository itself"), "{text}");
    assert!(text.contains("- `api/`: acme/api"), "{text}");
    assert!(text.contains("Do not clone them again"), "{text}");
    let _ = wait_for(&s.workbench, &thread.id, |e| turn_ends(e).len() == 1).await;
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
