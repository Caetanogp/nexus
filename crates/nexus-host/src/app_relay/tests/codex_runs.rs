//! Each Nexus process start gets a fresh grant, including a fork or a resume.

use super::*;
use nexus_workbench::{Launch, mcp_servers::LAUNCH_TOKEN_VAR, process::Spawn};

fn configured(tools: &AppTools, value: &str) {
    tools.set_servers(handed(
        json!([
            {"name":"db","command":"fake-db","secrets":["DB_TOKEN"]},
            {"name":"unused","command":"fake-unused"}
        ]),
        json!({"db":{"DB_TOKEN":value}}),
    ));
}

fn exercise(start: impl Fn(&AppTools, &str, &str) -> String, end: impl Fn(&AppRelay, &str)) {
    let relay = AppRelay::bind(Hub::new(), signed_in_as("fake-login")).expect("bind");
    let tools = AppTools::new("/fixture/launcher".into(), relay.clone());
    let redeem = |token: &str, expected: &str| {
        let reply = ask_launch(&relay, token, "db");
        assert_eq!(reply["result"]["env"], json!({"DB_TOKEN":expected}));
        let replay = ask_launch(&relay, token, "db");
        assert_eq!(replay["error"]["code"], -32602);
        assert!(replay["result"].is_null());
        assert!(!replay.to_string().contains(expected));
        assert!(!replay.to_string().contains(token));
    };
    let revoked = |token: &str| {
        for name in ["db", "unused"] {
            assert_eq!(ask_launch(&relay, token, name)["error"]["message"], INVALID);
        }
    };

    configured(&tools, "fake-original");
    let original = start(&tools, "thread", "run-1");
    redeem(&original, "fake-original");

    configured(&tools, "fake-fork");
    let fork = start(&tools, "fork", "run-2");
    assert_ne!(original, fork);
    end(&relay, "run-1");
    revoked(&original);
    redeem(&fork, "fake-fork");

    configured(&tools, "fake-resume");
    let resumed = start(&tools, "thread", "run-3");
    assert_ne!(resumed, original);
    assert_ne!(resumed, fork);
    revoked(&original);
    end(&relay, "run-2");
    revoked(&fork);
    redeem(&resumed, "fake-resume");
    end(&relay, "run-3");
    revoked(&resumed);
    relay.close();
}

#[test]
fn signed_in_codex_runs_receive_independent_grants() {
    exercise(
        |tools, thread, run| {
            let launched = tools.launch(
                SessionAgent::Codex,
                thread,
                "gw|acme",
                run,
                "https://example.test",
                "fake-login",
                None,
                Default::default(),
                &[],
            );
            assert!(launched.args.iter().any(|arg| arg.contains("--mcp-launch=db")));
            assert!(env_value(&launched.env, "DB_TOKEN").is_none());
            env_value(&launched.env, LAUNCH_TOKEN_VAR).expect("launch grant")
        },
        AppRelay::end_run,
    );
}

#[test]
fn local_codex_runs_receive_independent_grants() {
    exercise(
        |tools, _, run| {
            let mut launch = Launch {
                spawn: Spawn {
                    program: "fake-codex".into(),
                    args: Vec::new(),
                    env: HashMap::new(),
                    cwd: ".".into(),
                },
                local_run: Some(run.into()),
                local_provider: None,
                nexus_session: None,
                subscription_usage: None,
                attribution: None,
                model: None,
                session_mcp: Default::default(),
            };
            tools.configure_local(&mut launch, SessionAgent::Codex);
            assert!(launch.spawn.args.iter().any(|arg| arg.contains("--mcp-launch=db")));
            assert!(!launch.spawn.env.contains_key("DB_TOKEN"));
            launch.spawn.env.remove(LAUNCH_TOKEN_VAR).expect("launch grant")
        },
        AppRelay::end_local_run,
    );
}

#[test]
fn missing_relay_preserves_only_omitted_codex_stdio_names() {
    let tools = AppTools::with_relay("/fixture/launcher".into(), None);
    tools.set_servers(handed(
        json!([
            {"name":"db","command":"fake-db","secrets":["TOKEN"]},
            {"name":"off","command":"fake-off","enabled":false},
            {"name":"remote","url":"https://example.test","secrets":["Auth"]},
            {"name":"plugin","command":"fake-plugin","plugin":"/fixture/plugin"}
        ]),
        json!({"db":{"TOKEN":"fake-secret"},"remote":{"Auth":"fake-header"}}),
    ));
    for agent in [SessionAgent::Claude, SessionAgent::Codex] {
        let launched = tools.launch(
            agent,
            "thread",
            "gw|acme",
            "run",
            "https://example.test",
            "fake-login",
            None,
            Default::default(),
            &[],
        );
        assert!(launched.args.is_empty());
        assert!(launched.env.is_empty());
        assert!(launched.names.is_empty());
        let mut expected = mcp_servers::SessionMcp::default();
        if agent == SessionAgent::Codex {
            expected.left_out = vec!["db".into(), "plugin".into()];
        }
        assert_eq!(launched.session, expected);
    }
}
