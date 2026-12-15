#[path = "acp/visibility.rs"]
mod visibility;

use nexus_agent_memory::{Scope, Sharing, Source, Store};
use nexus_workbench::event::{PermissionMode, SessionAgent, Via};
use nexus_workbench::mcp_servers::{AppServers, SessionMcp};
use serde_json::{Value, json};

use super::support::{Setup, answered, new_root, root, setup_with, until_stopped};

const NOTE: &str = "Follow the blue fixture";
const GUIDE: &str = "# Nexus Shared memory";
const INDEX: &str = "<nexus-shared-memory>";

#[tokio::test]
async fn antigravity_appends_memory_on_new_and_load() {
    check_startup(SessionAgent::Antigravity, "").await;
}

#[cfg(feature = "grok")]
#[tokio::test]
async fn grok_sends_qualified_memory_on_new_only() {
    check_startup(SessionAgent::Grok, "nexus__").await;
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn opencode_loads_memory_from_a_store_owned_instruction_file() {
    check_startup(SessionAgent::Opencode, "").await;
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn opencode_reads_the_cloud_copy_with_read_only_guidance() {
    let s = setup("opencode-cloud-memory");
    install_copy(&s);

    root(&s, request(&s, SessionAgent::Opencode)).await;
    let prompt = startup(&s, SessionAgent::Opencode);
    assert_present(&prompt, "");
    assert!(prompt.contains("This cloud session has a read-only copy"), "{prompt}");
    assert!(prompt.contains("Cloud sessions can't save notes yet"), "{prompt}");
    assert!(!prompt.contains("before confirming that it was saved"), "{prompt}");
    cleanup(s).await;
}

#[tokio::test]
async fn antigravity_with_a_cloud_copy_needs_the_builtin_server() {
    let s = setup("antigravity-cloud-memory");
    install_copy(&s);
    for mcp in [
        SessionMcp {
            cloud_without_tools: true,
            ..Default::default()
        },
        SessionMcp {
            left_out: vec!["nexus".into()],
            ..Default::default()
        },
        SessionMcp {
            app_servers: AppServers {
                nexus: true,
                ..Default::default()
            },
            ..Default::default()
        },
        SessionMcp {
            servers: builtin().servers,
            ..Default::default()
        },
    ] {
        *s.host.session_mcp.lock().expect("fake server setup") = mcp;
        root(&s, request(&s, SessionAgent::Antigravity)).await;
        assert_absent(&startup(&s, SessionAgent::Antigravity));
    }
    cleanup(s).await;
}

#[cfg(feature = "grok")]
#[tokio::test]
async fn grok_resume_with_memory_off_ignores_the_old_index() {
    let s = setup("grok-resume-memory-off");
    seed(&Store::new(s.root.join("shared-memory")));
    let agent = SessionAgent::Grok;
    let old_memory = root(&s, request(&s, agent)).await;
    assert_present(&startup(&s, agent), "nexus__");

    s.workbench
        .set_memory_sharing(&s.project, Sharing::Off)
        .expect("turn off project memory");
    let no_memory = root(&s, request(&s, agent)).await;
    assert_absent(&startup(&s, agent));

    for (id, expected) in [(&old_memory.id, true), (&no_memory.id, false)] {
        s.workbench.stop(id).expect("stop Grok");
        until_stopped(&s.workbench, id).await;
        s.workbench.send(id, "again").await.expect("resume Grok");
        answered(&s.workbench, id, "again").await;

        assert!(last_record(&s, "session-meta").get("rules").is_none());
        let prompt = last_record(&s, "prompts");
        let blocks = prompt.as_array().expect("prompt blocks");
        assert_eq!(blocks.last().expect("user message")["text"], "again");
        assert_eq!(
            prompt.to_string().contains("Ignore the earlier notes index."),
            expected,
            "{prompt}"
        );
    }
    s.workbench.send(&old_memory.id, "later").await.expect("continue Grok");
    answered(&s.workbench, &old_memory.id, "later").await;
    assert!(
        !last_record(&s, "prompts")
            .to_string()
            .contains("Ignore the earlier notes index.")
    );
    cleanup(s).await;
}

fn install_copy(s: &Setup) {
    let local = Store::new(s.root.join("laptop-memory"));
    seed(&local);
    let copy = local
        .cloud_notes(None, Sharing::Shared)
        .expect("read laptop memory")
        .expect("build a cloud copy");
    Store::new(s.root.join("shared-memory"))
        .install_copy(&copy)
        .expect("install cloud copy");
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn opencode_reuses_a_single_memory_instruction_file_on_resume() {
    let s = setup("opencode-resume-file");
    seed(&Store::new(s.root.join("shared-memory")));
    let agent = SessionAgent::Opencode;
    let started = root(&s, request(&s, agent)).await;
    let config = last_record(&s, "opencode_config");
    let files = config["instructions"].as_array().expect("instruction files");
    let memory_file = files
        .iter()
        .find(|file| {
            let file = file.as_str().expect("file name");
            std::path::Path::new(file).starts_with(s.root.join("shared-memory/prompts"))
        })
        .expect("memory instruction file");
    s.host.extra.lock().expect("fake environment").insert(
        "OPENCODE_CONFIG_CONTENT".into(),
        json!({"instructions": [memory_file]}).to_string(),
    );
    resume(&s, &started.id, "again").await;
    let loads = std::fs::read_to_string(s.host.memory.join("loads")).expect("captured ACP session/load");
    assert_eq!(loads.lines().count(), 1);
    let resumed = last_record(&s, "opencode_config");
    let resumed_files = resumed["instructions"].as_array().expect("resumed instruction files");
    assert_eq!(resumed_files.iter().filter(|file| *file == memory_file).count(), 1);
    assert_present(&startup(&s, agent), "");
    cleanup(s).await;
}

async fn resume(s: &Setup, id: &str, message: &str) {
    s.workbench.stop(id).expect("stop fake agent");
    until_stopped(&s.workbench, id).await;
    s.workbench.send(id, message).await.expect("resume fake agent");
    answered(&s.workbench, id, message).await;
}

async fn check_startup(agent: SessionAgent, prefix: &str) {
    let s = setup(agent.as_str());
    let memory = Store::new(s.root.join("shared-memory"));
    seed(&memory);

    let started = root(&s, request(&s, agent)).await;
    assert_present(&startup(&s, agent), prefix);

    let opens_with_metadata = match agent {
        SessionAgent::Antigravity => true,
        #[cfg(feature = "grok")]
        SessionAgent::Grok => true,
        #[cfg(feature = "opencode")]
        SessionAgent::Opencode => false,
        SessionAgent::Claude | SessionAgent::Codex | SessionAgent::Nexus | SessionAgent::Acp => {
            panic!("expected an ACP agent")
        }
    };
    if opens_with_metadata {
        resume(&s, &started.id, "again").await;
        let loads = std::fs::read_to_string(s.host.memory.join("loads")).expect("captured ACP session/load");
        assert_eq!(loads.lines().count(), 1);
        if agent == SessionAgent::Antigravity {
            assert_present(&startup(&s, agent), prefix);
        } else {
            assert!(last_record(&s, "session-meta").get("rules").is_none());
        }
    }

    s.workbench
        .set_memory_sharing(&s.project, Sharing::Off)
        .expect("turn off project memory");
    root(&s, request(&s, agent)).await;
    assert_absent(&startup(&s, agent));
    if agent == SessionAgent::Antigravity {
        resume(&s, &started.id, "after memory off").await;
        let loads = std::fs::read_to_string(s.host.memory.join("loads")).expect("captured ACP session/load");
        assert_eq!(loads.lines().count(), 2);
        assert_absent(&startup(&s, agent));
    }

    s.workbench
        .set_memory_sharing(&s.project, Sharing::Shared)
        .expect("use shared notes");
    memory.set_enabled(false).expect("turn off memory");
    assert!(!memory.root().join("prompts").exists());
    root(&s, request(&s, agent)).await;
    assert_absent(&startup(&s, agent));
    cleanup(s).await;
}

fn setup(name: &str) -> Setup {
    let s = setup_with(&format!("acp-memory-{name}"), Default::default(), true, |config| {
        let fixture = config
            .worktrees
            .as_deref()
            .and_then(|worktrees| worktrees.parent())
            .expect("fixture folder");
        nexus_workbench::Config {
            memory: Some(Store::new(fixture.join("shared-memory"))),
            instructions: Some(fixture.join("instructions")),
            reviews: Some(fixture.join("reviews")),
            ..config
        }
    });
    *s.host.session_mcp.lock().expect("fake server setup") = builtin();
    s.host
        .extra
        .lock()
        .expect("host environment")
        .insert("FAKE_AGY_VERSION".into(), "1.5.15".into());
    s
}

fn builtin() -> SessionMcp {
    SessionMcp {
        servers: vec![json!({"name":"nexus","command":"fixture","args":[],"env":[]})],
        app_servers: AppServers {
            nexus: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn seed(memory: &Store) {
    memory.set_enabled(true).expect("enable memory");
    // A long body keeps the index footer visible for testing.
    let body = format!("{NOTE}\n{}", "x".repeat(nexus_agent_memory::INJECTION_LIMIT));
    memory
        .remember(Scope::Shared, Source::Person, &body)
        .expect("save fixture note");
}

fn request(s: &Setup, agent: SessionAgent) -> nexus_workbench::NewThread {
    nexus_workbench::NewThread {
        agent,
        via: Via::Subscription,
        permission_mode: PermissionMode::Default,
        orchestration: false,
        ..new_root(&s.project, "hello")
    }
}

fn startup(s: &Setup, agent: SessionAgent) -> String {
    match agent {
        SessionAgent::Antigravity => last_record(s, "session-meta")["antigravity"]["systemPrompt"]["append"]
            .as_str()
            .expect("Antigravity's appended instructions")
            .into(),
        #[cfg(feature = "grok")]
        SessionAgent::Grok => last_record(s, "session-meta")["rules"]
            .as_str()
            .expect("Grok's rules")
            .into(),
        #[cfg(feature = "opencode")]
        SessionAgent::Opencode => {
            let config = last_record(s, "opencode_config");
            let files = config["instructions"].as_array().expect("OpenCode instruction files");
            let mut prompt = String::new();
            for file in files {
                let path = std::path::Path::new(file.as_str().expect("instruction file path"));
                let text = std::fs::read_to_string(path).expect("read OpenCode instruction file");
                if text.contains(INDEX) {
                    assert!(path.starts_with(s.root.join("shared-memory/prompts")), "{path:?}");
                }
                prompt.push_str(&text);
            }
            prompt
        }
        SessionAgent::Claude | SessionAgent::Codex | SessionAgent::Nexus | SessionAgent::Acp => {
            panic!("expected an ACP agent")
        }
    }
}

fn last_record(s: &Setup, file: &str) -> Value {
    let log = std::fs::read_to_string(s.host.memory.join(file)).expect("read fake agent log");
    serde_json::from_str(log.lines().last().expect("last fake agent record")).expect("parse fake agent record")
}

fn assert_present(prompt: &str, prefix: &str) {
    let (_, memory) = prompt.split_once(GUIDE).expect("shared memory guidance");
    let (guide, index) = memory.split_once(INDEX).expect("startup index");
    assert!(guide.contains("`nexus` MCP server"), "{guide}");
    for tool in ["remember", "recall", "edit", "forget"] {
        assert!(guide.contains(&format!("`{prefix}{tool}`")), "{guide}");
    }
    assert!(!guide.contains("ToolSearch"), "{guide}");
    assert!(index.contains(NOTE), "{index}");
    assert!(index.contains(&format!("Use `{prefix}recall` with a query")), "{index}");
}

fn assert_absent(prompt: &str) {
    assert!(!prompt.contains(GUIDE) && !prompt.contains(INDEX), "{prompt}");
}

async fn cleanup(s: Setup) {
    s.workbench.shutdown().await;
    std::fs::remove_dir_all(s.root).expect("remove fixture");
}
