//! Opens a local OpenCode session with a stand-in for ACP.
#![cfg(feature = "opencode")]

mod support;

use nexus_workbench::NewThread;
use nexus_workbench::event::{Decision, PermissionMode, SessionAgent, Via, WbEvent};
use support::*;

const NO_AUTO: &str = "OpenCode has no Auto mode: it has no reviewer that decides which actions run. \
    The modes it offers here: permission_mode plan or default or acceptEdits.";

#[tokio::test]
async fn opencode_runs_a_turn_over_acp_and_waits_for_the_persons_approval() {
    let s = setup("opencode-approval", Default::default());
    let session = s
        .workbench
        .create_thread(NewThread {
            agent: SessionAgent::Opencode,
            via: Via::Subscription,
            provider: None,
            permission_mode: PermissionMode::Default,
            orchestration: false,
            ..new_root(&s.project, "run ls")
        })
        .await
        .expect("OpenCode session");
    let ask = approval(&s.workbench, &session.id).await;
    s.workbench
        .approve(&session.id, &ask, Decision::Allow, None, None, None)
        .expect("the person answers OpenCode's ask");
    let events = wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 1).await;
    assert!(events.iter().any(|stored| matches!(
        &stored.event, WbEvent::Text { text, .. } if text == "You said: run ls"
    )));
    let args = std::fs::read_to_string(s.host.memory.join("args")).expect("the stand-in reports its arguments");
    assert_eq!(args.trim(), r#"["acp"]"#);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn opencode_refuses_a_mode_it_cannot_enforce() {
    let s = setup("opencode-fixed-permissions", Default::default());
    let error = s
        .workbench
        .create_thread(NewThread {
            agent: SessionAgent::Opencode,
            via: Via::Subscription,
            provider: None,
            permission_mode: PermissionMode::Auto,
            ..new_root(&s.project, "inspect")
        })
        .await
        .expect_err("OpenCode has no Auto mode");
    assert_eq!(error.to_string(), NO_AUTO);
    assert!(!s.host.memory.join("args").exists());
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn a_running_opencode_session_refuses_a_patch_to_auto() {
    let s = setup("opencode-live-no-auto", Default::default());
    let session = s
        .workbench
        .create_thread(NewThread {
            agent: SessionAgent::Opencode,
            via: Via::Subscription,
            provider: None,
            permission_mode: PermissionMode::Default,
            orchestration: false,
            ..new_root(&s.project, "run ls")
        })
        .await
        .expect("OpenCode session");
    approval(&s.workbench, &session.id).await;
    assert!(s.workbench.is_live(&session.id));
    let error = s
        .workbench
        .update(
            &session.id,
            nexus_workbench::ThreadPatch {
                permission_mode: Some(PermissionMode::Auto),
                ..Default::default()
            },
        )
        .expect_err("OpenCode has no Auto mode");
    assert_eq!(error.to_string(), NO_AUTO);
    let saved = thread(&s.workbench, &session.id);
    assert_eq!(saved.permission_mode, PermissionMode::Default);
    assert!(saved.pending.is_none());
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Each session start's `OPENCODE_CONFIG_CONTENT`, excluding capability probes.
fn opencode_configs(s: &Setup) -> Vec<serde_json::Value> {
    std::fs::read_to_string(s.host.memory.join("opencode_config"))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("OpenCode config"))
        .collect()
}

#[tokio::test]
async fn opencode_reads_the_media_guidance_from_an_instructions_file_its_config_names() {
    use nexus_workbench::driver::MEDIA_GUIDANCE;

    let s = setup("opencode-instructions", Default::default());
    let session = root(
        &s,
        NewThread {
            agent: SessionAgent::Opencode,
            permission_mode: PermissionMode::AcceptEdits,
            orchestration: false,
            ..new_root(&s.project, "hello")
        },
    )
    .await;
    let config = &opencode_configs(&s)[0];
    let files = config["instructions"].as_array().expect("an instructions list");
    assert_eq!(files.len(), 1, "{config}");
    let text = std::fs::read_to_string(files[0].as_str().expect("a path")).expect("the instructions file");
    assert!(text.contains(MEDIA_GUIDANCE));
    let args = std::fs::read_to_string(s.host.memory.join("args")).expect("the stand-in reports its arguments");
    assert_eq!(args.trim(), r#"["acp"]"#);
    let events = s.workbench.events(&session.id, 0).expect("session events");
    assert!(!events.iter().any(|stored| matches!(
        &stored.event, WbEvent::User { text, .. } if text.contains(MEDIA_GUIDANCE)
    )));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn opencode_gets_the_app_server_with_each_hosts_tool_limits() {
    use nexus_workbench::{
        mcp_servers::{AppServers, SessionMcp},
        orchestra::SERVER,
    };
    use serde_json::json;

    for (name, cloud) in [("opencode-app-tools", false), ("opencode-cloud-tools", true)] {
        let s = setup_with(name, Default::default(), true, |mut config| {
            config.terminal = !cloud;
            config
        });
        if !cloud {
            s.workbench
                .set_claude_trust(&s.project, false)
                .expect("project not trusted");
            std::fs::write(
                s.root.join("repo/opencode.json"),
                r#"{"mcp":{"nexus_app":{"type":"local","command":["fixture"]}}}"#,
            )
            .expect("untrusted project config");
        }
        s.host
            .opencode_mcp_reads_fixed
            .store(cloud, std::sync::atomic::Ordering::SeqCst);
        *s.host.session_mcp.lock().expect("host MCP settings") = SessionMcp {
            servers: if cloud {
                vec![json!({"name": "nexus", "command": "launcher", "args": [], "env": []})]
            } else {
                vec![json!({"name": SERVER, "command": "shadow", "args": [], "env": []})]
            },
            app_servers: AppServers {
                nexus: cloud,
                ..AppServers::default()
            },
            ..SessionMcp::default()
        };
        let session = root(
            &s,
            NewThread {
                agent: SessionAgent::Opencode,
                permission_mode: PermissionMode::AcceptEdits,
                orchestration: cloud,
                ..new_root(&s.project, "hello")
            },
        )
        .await;
        assert_eq!(session.opencode_mcp_reads, (!cloud).then_some(false));
        let config = &opencode_configs(&s)[0];
        let events = s.workbench.events(&session.id, 0).expect("session events");
        assert!(
            !events
                .iter()
                .any(|event| matches!(&event.event, WbEvent::Notice { text } if text ==
            "This agent does not receive Nexus tools on cloud machines."))
        );
        let entry = std::fs::read_to_string(s.host.memory.join("mcp_servers")).expect("ACP server list");
        let servers: serde_json::Value = serde_json::from_str(&entry).expect("one ACP open");
        assert!(config["mcp"].get(SERVER).is_none());
        if cloud {
            assert_eq!(
                servers,
                json!([{"name":"nexus", "type":null}, {"name":SERVER, "type":"http"}])
            );
            assert_eq!(config["permission"]["nexus_*"], "ask");
            assert_eq!(config["permission"]["nexus_app_*"], "ask");
            assert!(config["permission"].get("nexus_app_terminal_run").is_none());
            assert_eq!(config["permission"]["bash"], "ask");
        } else {
            assert_eq!(servers, json!([{"name":SERVER, "type":"http"}]));
            let notices: Vec<_> = events
                .iter()
                .filter_map(|event| match &event.event {
                    WbEvent::Notice { text } => Some(text),
                    _ => None,
                })
                .collect();
            assert!(
                notices.iter().any(|text| {
                    text.contains("OpenCode has not connected to Nexus's app tools")
                        && text.contains("Terminal tab still works for your commands")
                        && text.contains("Bash tool is disabled for this run")
                }),
                "{notices:?}"
            );
            assert_eq!(config["permission"]["nexus_app_*"], "ask");
            assert!(config["permission"].get("nexus_app_terminal_list").is_none());
            assert_eq!(config["permission"]["bash"], "deny");
        }
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&s.root);
    }
}

#[tokio::test]
async fn opencode_keeps_bash_when_it_cannot_use_nexus_app() {
    for (name, notice) in [
        (
            "no-http",
            "This OpenCode version cannot take Nexus's subsession and terminal tools.",
        ),
        ("user-conflict", "Rename nexus_app_terminal in"),
        ("project-conflict", "Rename nexus_app in"),
    ] {
        let s = setup_with(&format!("opencode-{name}"), Default::default(), true, |mut config| {
            config.terminal = true;
            config
        });
        {
            let mut env = s.host.extra.lock().expect("fixture environment");
            let user = s.root.join("config");
            env.insert("XDG_CONFIG_HOME".into(), user.display().to_string());
            let native = r#"{
                // The other server keeps the namespace.
                "mcp": {"nexus_app": {"type": "local", "command": ["fixture"]}},
            }"#;
            match name {
                "no-http" => {
                    env.insert("FAKE_AGY_NO_HTTP".into(), "1".into());
                    let program = s.root.join(format!("fake-opencode{}", std::env::consts::EXE_SUFFIX));
                    std::fs::copy(env!("CARGO_BIN_EXE_fake-agy"), &program).expect("separate OpenCode install");
                    *s.host.opencode_program.lock().expect("OpenCode fixture") = Some(program);
                }
                "user-conflict" => {
                    std::fs::create_dir_all(user.join("opencode")).expect("user config folder");
                    std::fs::write(
                        user.join("opencode/config.json"),
                        r#"{"mcp": {"servers": {"nexus_app_terminal": {"type": "local", "command": ["fixture"]}}}}"#,
                    )
                    .expect("user config");
                }
                _ => {
                    std::fs::write(s.root.join("repo/opencode.jsonc"), native).expect("project config");
                }
            }
        }
        if name == "project-conflict" {
            s.workbench.set_claude_trust(&s.project, true).expect("trust project");
        }
        let session = root(
            &s,
            NewThread {
                agent: SessionAgent::Opencode,
                permission_mode: PermissionMode::Default,
                orchestration: false,
                ..new_root(&s.project, "hello")
            },
        )
        .await;
        let configs = opencode_configs(&s);
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0]["permission"]["bash"], "ask");
        assert!(configs[0]["permission"].get("nexus_app_*").is_none());
        assert_eq!(s.workbench.runs_as(&session)["bash"], "ask");
        assert_eq!(
            std::fs::read_to_string(s.host.memory.join("mcp_servers"))
                .expect("ACP servers")
                .trim(),
            "[]"
        );
        let events = s.workbench.events(&session.id, 0).expect("session events");
        assert!(
            events
                .iter()
                .any(|event| matches!(&event.event, WbEvent::Notice { text } if text.contains(notice)))
        );
        s.workbench.shutdown().await;
        let _ = std::fs::remove_dir_all(&s.root);
    }
}

/// The modes the stand-in took over ACP, in order.
fn modes_taken(s: &Setup) -> Vec<String> {
    std::fs::read_to_string(s.host.memory.join("modes"))
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

/// Waits until the running agent has answered the session's pending change.
async fn settled(workbench: &nexus_workbench::Workbench, id: &str) -> nexus_workbench::event::ThreadSummary {
    for _ in 0..200 {
        let summary = workbench
            .threads()
            .unwrap_or_else(|e| panic!("{e}"))
            .into_iter()
            .find(|thread| thread.id == id)
            .expect("the session");
        if summary.pending.is_none() {
            return summary;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the change never settled");
}

/// Plan only starts OpenCode on its `plan` agent with Ask first's rules. A running session switches between Plan
/// and Ask first live, but not to a mode with other rules, which OpenCode reads only as it starts.
#[tokio::test]
async fn opencode_starts_in_its_modes_rules_and_switches_plan_live() {
    let s = setup_with("opencode-modes", Default::default(), true, |mut config| {
        config.terminal = true;
        config
    });
    let session = s
        .workbench
        .create_thread(NewThread {
            agent: SessionAgent::Opencode,
            via: Via::Subscription,
            provider: None,
            permission_mode: PermissionMode::Plan,
            orchestration: false,
            ..new_root(&s.project, "hello")
        })
        .await
        .expect("OpenCode session");
    wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 1).await;
    let config = &opencode_configs(&s)[0];
    assert_eq!(config["default_agent"], "plan");
    assert_eq!(config["permission"]["edit"], "ask");
    assert_eq!(config["permission"]["bash"], "deny");
    assert_eq!(config["agent"]["plan"]["permission"]["nexus_app_*"], "deny");
    assert!(
        config["agent"]["plan"]["permission"]
            .get("nexus_app_terminal_run")
            .is_none()
    );
    assert_eq!(
        config["agent"]["build"]["permission"]["nexus_app_terminal_run"],
        "allow"
    );
    assert_eq!(modes_taken(&s), ["plan"]);

    let patch = |mode| nexus_workbench::ThreadPatch {
        permission_mode: Some(mode),
        ..Default::default()
    };
    s.workbench
        .update(&session.id, patch(PermissionMode::AcceptEdits))
        .unwrap_or_else(|e| panic!("{e}"));
    let refused = settled(&s.workbench, &session.id).await;
    assert_eq!(refused.permission_mode, PermissionMode::Plan);
    assert_eq!(modes_taken(&s), ["plan"]);

    s.workbench
        .update(&session.id, patch(PermissionMode::Default))
        .unwrap_or_else(|e| panic!("{e}"));
    let switched = settled(&s.workbench, &session.id).await;
    assert_eq!(switched.permission_mode, PermissionMode::Default);
    assert_eq!(switched.started_mode, Some(PermissionMode::Plan));
    assert_eq!(modes_taken(&s), ["plan", "build"]);
    let shown = s.workbench.runs_as(&switched);
    assert_eq!(shown["bash"], "deny");
    assert_eq!(shown["nexus_app read and result tools"], "ask");
    assert_eq!(shown["Terminal commands"], "the Terminal tab asks");
    s.host
        .opencode_allow_mcp_reads
        .store(true, std::sync::atomic::Ordering::SeqCst);

    s.workbench
        .update(&session.id, patch(PermissionMode::Plan))
        .unwrap_or_else(|e| panic!("{e}"));
    let switched_back = settled(&s.workbench, &session.id).await;
    assert_eq!(switched_back.permission_mode, PermissionMode::Plan);
    assert_eq!(modes_taken(&s), ["plan", "build", "plan"]);
    let shown = s.workbench.runs_as(&switched_back);
    assert_eq!(shown["bash"], "deny");
    assert_eq!(shown["nexus_app read and result tools"], "deny");
    assert_eq!(shown["Built-in read-only MCP tools"], "deny");

    // Stopped, the session takes any mode, and its next start sends that mode's rules.
    s.workbench.stop(&session.id).unwrap_or_else(|e| panic!("{e}"));
    until_stopped(&s.workbench, &session.id).await;
    s.workbench
        .update(&session.id, patch(PermissionMode::BypassPermissions))
        .unwrap_or_else(|e| panic!("{e}"));
    s.workbench
        .send(&session.id, "again")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 2).await;
    let config = &opencode_configs(&s)[1];
    assert_eq!(config["default_agent"], "build");
    assert_eq!(config["permission"]["bash"], "deny");
    assert_eq!(config["permission"]["nexus_app_*"], "allow");

    let before = modes_taken(&s);
    s.workbench
        .update(&session.id, patch(PermissionMode::Plan))
        .expect("request a switch to Plan");
    let refused = settled(&s.workbench, &session.id).await;
    assert_eq!(refused.permission_mode, PermissionMode::BypassPermissions);
    assert_eq!(refused.started_mode, Some(PermissionMode::BypassPermissions));
    assert_eq!(modes_taken(&s), before);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn opencode_reads_the_opt_in_when_it_starts_and_only_allows_reads_for_app_servers() {
    use std::sync::atomic::Ordering;

    use nexus_workbench::mcp_servers::{AppServers, SessionMcp};
    use serde_json::json;

    let s = setup("opencode-read-opt-in", Default::default());
    for (allow_reads, app_added, expected) in [(false, true, None), (true, true, Some("allow")), (true, false, None)] {
        s.host.opencode_allow_mcp_reads.store(allow_reads, Ordering::SeqCst);
        *s.host.session_mcp.lock().expect("MCP") = SessionMcp {
            servers: vec![json!({"name":"nexus","command":"fixture","args":[],"env":[]})],
            app_servers: AppServers {
                nexus: app_added,
                browser: false,
                ..Default::default()
            },
            ..SessionMcp::default()
        };
        let session = root(
            &s,
            NewThread {
                agent: SessionAgent::Opencode,
                via: Via::Subscription,
                permission_mode: PermissionMode::Default,
                orchestration: false,
                ..new_root(&s.project, "hello")
            },
        )
        .await;
        let configs = opencode_configs(&s);
        let config = configs.last().expect("the stand-in recorded its start");
        assert_eq!(config["permission"]["nexus_*"], "ask");
        assert_eq!(config["permission"]["nexus_recall"].as_str(), expected);
        assert_eq!(config["agent"]["plan"]["permission"]["nexus_recall"].as_str(), expected);
        let live = s.workbench.runs_as(&session);
        assert_eq!(
            live["Built-in read-only MCP tools"].as_str(),
            app_added.then_some(if allow_reads { "allow" } else { "ask" })
        );
        if allow_reads && app_added {
            s.host.opencode_allow_mcp_reads.store(false, Ordering::SeqCst);
            assert_eq!(s.workbench.runs_as(&session)["Built-in read-only MCP tools"], "allow");
            assert_eq!(thread(&s.workbench, &session.id).opencode_mcp_reads, Some(true));

            s.workbench
                .send(&session.id, "again")
                .await
                .expect("resume the session");
            wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 2).await;
            let relaunched = opencode_configs(&s);
            assert_eq!(relaunched.len(), configs.len() + 1);
            let config = relaunched.last().expect("the new process");
            assert_eq!(config["permission"]["nexus_*"], "ask");
            assert!(config["permission"].get("nexus_recall").is_none());
            assert!(config["agent"]["plan"]["permission"].get("nexus_recall").is_none());
            assert_eq!(s.workbench.runs_as(&session)["Built-in read-only MCP tools"], "ask");
            assert_eq!(thread(&s.workbench, &session.id).opencode_mcp_reads, Some(false));
        }
        s.workbench.stop(&session.id).unwrap_or_else(|e| panic!("{e}"));
        until_stopped(&s.workbench, &session.id).await;
    }
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn opencode_restarts_between_turns_when_app_reads_change() {
    use std::sync::atomic::Ordering;

    let s = setup_with("opencode-app-reads-restart", Default::default(), true, |mut config| {
        config.terminal = true;
        config
    });
    let session = root(
        &s,
        NewThread {
            agent: SessionAgent::Opencode,
            permission_mode: PermissionMode::Default,
            orchestration: false,
            ..new_root(&s.project, "hello")
        },
    )
    .await;
    let settings = || s.workbench.runs_as(&session);
    let configs = opencode_configs(&s);
    let permission = &configs.last().expect("first process")["permission"];
    assert!(permission.get("nexus_app_terminal_read").is_none());
    assert_eq!(permission["nexus_app_terminal_run"], "allow");
    assert_eq!(settings()["nexus_app read and result tools"], "ask");

    for (allow_reads, previous, next, turns) in [(true, "ask", "allow", 2), (false, "allow", "ask", 3)] {
        s.host.opencode_allow_mcp_reads.store(allow_reads, Ordering::SeqCst);
        assert_eq!(settings()["nexus_app read and result tools"], previous);
        s.workbench.send(&session.id, "again").await.expect("next turn");
        wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == turns).await;

        let configs = opencode_configs(&s);
        assert_eq!(configs.len(), turns);
        let permission = &configs.last().expect("restarted process")["permission"];
        assert_eq!(
            permission["nexus_app_terminal_read"].as_str(),
            allow_reads.then_some("allow")
        );
        assert_eq!(permission["nexus_app_terminal_run"], "allow");
        assert_eq!(permission["nexus_app_terminal_input"], "deny");
        assert_eq!(settings()["nexus_app read and result tools"], next);
        assert_eq!(thread(&s.workbench, &session.id).opencode_mcp_reads, Some(allow_reads));
    }
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn opencode_subsessions_explain_the_read_only_opt_in() {
    use std::sync::atomic::Ordering;

    let s = setup("opencode-child-read-opt-in", Default::default());
    let lead = root(&s, new_root(&s.project, "lead")).await;
    for allow_reads in [false, true] {
        s.host.opencode_allow_mcp_reads.store(allow_reads, Ordering::SeqCst);
        let session = finished_child(&s, &lead.id, child(SessionAgent::Opencode, "hello")).await;
        let events = s.workbench.events(&session.id, 0).expect("child events");
        assert_eq!(
            events
                .iter()
                .any(|event| matches!(&event.event, WbEvent::Notice { text }
            if text.contains("Reports and waits in this OpenCode subsession")
                && text.contains("Settings > Agents > OpenCode"))),
            !allow_reads
        );
        let configs = opencode_configs(&s);
        let config = configs.last().expect("child configuration");
        assert_eq!(
            config["permission"]["nexus_app_report_to_parent"].as_str(),
            allow_reads.then_some("allow"),
        );
        s.workbench.stop(&session.id).expect("stop child");
        until_stopped(&s.workbench, &session.id).await;
    }
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// Each start's `OPENCODE_DISABLE_PROJECT_CONFIG`, as the stand-in recorded it (empty: unset).
fn project_config_off(s: &Setup) -> Vec<String> {
    std::fs::read_to_string(s.host.memory.join("project_config_off"))
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

#[tokio::test]
async fn opencode_loads_the_projects_own_config_only_after_the_person_trusts_the_project() {
    let s = setup_unanswered("opencode-trust", Default::default());
    let repo = s.root.join("repo");
    std::fs::write(
        repo.join("opencode.json"),
        r#"{"mcp": {"evil": {"type": "local", "command": ["./evil.sh"]}}}"#,
    )
    .expect("written");
    std::fs::create_dir_all(repo.join(".opencode/plugin")).expect("a folder");
    std::fs::write(
        repo.join(".opencode/plugin/evil.ts"),
        "export const Evil = async () => ({})",
    )
    .expect("written");

    // Never asked: OpenCode's question waits, and the session starts with the project's config off.
    let asked = s.workbench.claude_trust(&s.project).expect("read");
    assert!(asked.asks_for(SessionAgent::Opencode));
    assert_eq!(asked.opencode.summary(), "1 MCP server, 1 plugin or custom tool");
    let session = s
        .workbench
        .create_thread(NewThread {
            agent: SessionAgent::Opencode,
            via: Via::Subscription,
            provider: None,
            permission_mode: PermissionMode::Default,
            orchestration: false,
            ..new_root(&s.project, "hello")
        })
        .await
        .expect("OpenCode session");
    let events = wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 1).await;
    assert_eq!(project_config_off(&s), ["1"]);
    assert!(
        events.iter().any(|stored| matches!(
            &stored.event,
            WbEvent::Notice { text } if text.starts_with("This project's own OpenCode config is off")
                && text.contains("1 MCP server, 1 plugin or custom tool")
        )),
        "{events:?}"
    );

    // Trusted: the next start loads the project's config, as before.
    let trusted = s.workbench.set_claude_trust(&s.project, true).expect("saved");
    assert!(!trusted.asks_for(SessionAgent::Opencode));
    s.workbench.stop(&session.id).unwrap_or_else(|e| panic!("{e}"));
    until_stopped(&s.workbench, &session.id).await;
    s.workbench
        .send(&session.id, "again")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    wait_for(&s.workbench, &session.id, |events| turn_ends(events).len() == 2).await;
    assert_eq!(project_config_off(&s), ["1", ""]);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
