#[path = "shared_memory/acp.rs"]
mod acp;
use crate::support;

use nexus_agent_memory::{Scope, Sharing, Source, Store};
use nexus_workbench::{Limits, driver, event::SessionAgent};
use support::{new_root, root, setup_with};

#[tokio::test]
async fn claude_reads_shared_memory_only_when_enabled() {
    launch_with_and_without_memory(SessionAgent::Claude).await;
}

#[tokio::test]
async fn codex_reads_shared_memory_only_when_enabled() {
    launch_with_and_without_memory(SessionAgent::Codex).await;
}

#[tokio::test]
async fn claude_follows_the_projects_memory_choice() {
    launch_in_each_mode(SessionAgent::Claude).await;
}

#[tokio::test]
async fn codex_follows_the_projects_memory_choice() {
    launch_in_each_mode(SessionAgent::Codex).await;
}

/// A project shares by default: its launch reads notes other projects' agents saved for all projects, and asks the
/// memory tools to share. Set to this repository only, it reads none of them and asks the tools to keep notes here.
async fn launch_in_each_mode(agent: SessionAgent) {
    // Its own fixture folder: the other launch test of the same agent runs alongside.
    let name = format!("{}-sharing", agent.as_str());
    let s = setup_with(&name, Limits::default(), true, |config| {
        let fixture = config
            .worktrees
            .as_deref()
            .and_then(|worktrees| worktrees.parent())
            .expect("fixture folder");
        nexus_workbench::Config {
            memory: Some(Store::new(fixture.join("shared-memory"))),
            instructions: Some(fixture.join("instructions")),
            ..config
        }
    });
    let memory = Store::new(s.root.join("shared-memory"));
    let capture = s.root.join("prompt");
    s.host
        .extra
        .lock()
        .expect("host environment")
        .insert("FAKE_PROMPT_CAPTURE".into(), capture.to_string_lossy().into_owned());
    memory.set_enabled(true).expect("enable");
    let another_project = Source::Session {
        agent: "codex".into(),
        session: "elsewhere".into(),
    };
    memory
        .remember(Scope::Shared, another_project, "note shared from another project")
        .expect("remember");
    let launch = || {
        let mut request = new_root(&s.project, "hello");
        request.agent = agent;
        root(&s, request)
    };
    let last_mode = || {
        s.host
            .launches
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .last()
            .map(|launched| launched.memory_sharing)
    };

    assert_eq!(s.workbench.memory_sharing(&s.project), Ok(Sharing::Shared));
    launch().await;
    assert!(
        std::fs::read_to_string(&capture)
            .expect("captured prompt")
            .contains("note shared from another project")
    );
    assert_eq!(last_mode(), Some(Sharing::Shared));

    s.workbench
        .set_memory_sharing(&s.project, Sharing::Repository)
        .expect("keep notes to this repository");
    launch().await;
    let prompt = std::fs::read_to_string(&capture).expect("captured prompt");
    assert!(prompt.contains("<nexus-shared-memory>"), "{prompt}");
    assert!(!prompt.contains("note shared from another project"), "{prompt}");
    assert_eq!(last_mode(), Some(Sharing::Repository));
    s.workbench
        .set_memory_sharing(&s.project, Sharing::Off)
        .expect("turn memory off for this project");
    launch().await;
    let prompt = std::fs::read_to_string(&capture).expect("captured prompt");
    assert!(!prompt.contains("Nexus Shared memory"), "{prompt}");
    assert!(!prompt.contains("<nexus-shared-memory>"), "{prompt}");
    assert_eq!(last_mode(), Some(Sharing::Off));

    // The setting changes what sessions read and where they save; the note stays where it is.
    assert_eq!(memory.all_entries().expect("notes").entries.len(), 1);
}

async fn launch_with_and_without_memory(agent: SessionAgent) {
    let s = setup_with(agent.as_str(), Limits::default(), true, |config| {
        let fixture = config
            .worktrees
            .as_deref()
            .and_then(|worktrees| worktrees.parent())
            .expect("fixture folder");
        nexus_workbench::Config {
            memory: Some(Store::new(fixture.join("shared-memory"))),
            instructions: Some(fixture.join("instructions")),
            ..config
        }
    });
    let memory = Store::new(s.root.join("shared-memory"));
    let capture = s.root.join("prompt");
    s.host
        .extra
        .lock()
        .expect("host environment")
        .insert("FAKE_PROMPT_CAPTURE".into(), capture.to_string_lossy().into_owned());
    let launch = || {
        let mut request = new_root(&s.project, "hello");
        request.agent = agent;
        root(&s, request)
    };
    memory.set_enabled(true).expect("enable");
    memory
        .remember(Scope::Personal, Source::Person, "shared memory launch fixture")
        .expect("remember");
    memory.set_enabled(false).expect("disable");
    launch().await;
    assert_eq!(
        std::fs::read_to_string(&capture).expect("captured prompt"),
        driver::instructions()
    );

    memory.set_enabled(true).expect("enable");
    launch().await;
    let prompt = std::fs::read_to_string(&capture).expect("captured prompt");
    assert!(prompt.starts_with(&driver::instructions()));
    let (instruction, notes) = prompt.split_once("<nexus-shared-memory>").expect("notes block");
    assert!(instruction.contains("When the person asks to remember something, save a memory, or add a memory entry"));
    assert!(instruction.contains("Use the `nexus` MCP server by default"));
    assert!(notes.contains("shared memory launch fixture"));
    assert!(!notes.contains("MCP server by default"));
    if agent == SessionAgent::Claude {
        assert!(instruction.contains("select:mcp__nexus__remember"));
        assert!(instruction.contains("select:mcp__nexus__recall"));
        assert!(instruction.contains("select:mcp__nexus__forget"));
    } else {
        assert!(!instruction.contains("ToolSearch"));
    }
    #[cfg(unix)]
    if agent == SessionAgent::Claude {
        use std::os::unix::fs::PermissionsExt;
        for file in std::fs::read_dir(memory.root().join("prompts")).expect("prompt files") {
            let mode = file
                .expect("prompt file")
                .metadata()
                .expect("prompt permissions")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
    memory.set_enabled(false).expect("disable");
    assert!(!memory.root().join("prompts").exists());
}

#[tokio::test]
async fn review_worktrees_and_store_errors_keep_memory_to_the_repository() {
    let s = setup_with("review-repository", Limits::default(), true, |config| {
        let fixture = config
            .worktrees
            .as_deref()
            .expect("worktree fixture path")
            .parent()
            .expect("fixture root");
        nexus_workbench::Config {
            memory: Some(Store::new(fixture.join("shared-memory"))),
            reviews: Some(fixture.join("reviews")),
            instructions: Some(fixture.join("instructions")),
            ..config
        }
    });

    let memory = Store::new(s.root.join("shared-memory"));
    memory.set_enabled(true).expect("enable fixture memory");
    memory
        .remember(Scope::Shared, Source::Person, "A note that must stay out of the review")
        .expect("save fixture note");
    s.workbench
        .set_memory_sharing(&s.project, Sharing::Shared)
        .expect("set the project to Shared");

    let capture = s.root.join("review-prompt");
    s.host
        .extra
        .lock()
        .expect("lock fixture host environment")
        .insert("FAKE_PROMPT_CAPTURE".into(), capture.display().to_string());
    let mut request = new_root(&s.project, "Review this change");
    request.worktree = Some(review_worktree(&s));
    let session = root(&s, request).await;
    assert_eq!(
        session
            .worktree
            .expect("review worktree")
            .review
            .expect("review metadata")
            .number,
        17
    );
    assert_eq!(
        s.host
            .launches
            .lock()
            .expect("lock fixture host launches")
            .last()
            .expect("review launch")
            .memory_sharing,
        Sharing::Repository
    );
    let prompt = std::fs::read_to_string(capture).expect("read captured review prompt");
    assert!(!prompt.contains("A note that must stay out of the review"));

    let db = rusqlite::Connection::open(s.root.join("workbench.sqlite3")).expect("open fixture database");
    db.execute("drop table project_memory_sharing", [])
        .expect("break project memory reads");
    assert!(s.workbench.memory_sharing(&s.project).is_err());
    root(&s, new_root(&s.project, "Start a regular session")).await;
    assert_eq!(
        s.host
            .launches
            .lock()
            .expect("lock fixture host launches")
            .last()
            .expect("regular launch")
            .memory_sharing,
        Sharing::Repository
    );
}

fn review_worktree(s: &support::Setup) -> nexus_workbench::NewWorktree {
    let repo = s.root.join("repo");
    let origin = s.root.join("origin.git");
    support::git(
        &s.root,
        &[
            "clone",
            "--bare",
            "--quiet",
            repo.to_str().expect("UTF-8 repository path"),
            origin.to_str().expect("UTF-8 origin path"),
        ],
    );
    support::git(&origin, &["update-ref", "refs/pull/17/head", "HEAD"]);
    support::git(
        &repo,
        &["remote", "add", "origin", origin.to_str().expect("UTF-8 origin path")],
    );

    nexus_workbench::NewWorktree {
        review: Some(nexus_workbench::NewReview {
            number: 17,
            url: "https://github.com/example/repository/pull/17".into(),
            base: "main".into(),
            tool_path: std::env::var("PATH").unwrap_or_default(),
            commit: None,
        }),
        ..Default::default()
    }
}
