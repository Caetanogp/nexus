use super::*;
use nexus_workbench::mcp_servers::{SERVE_ARG, TOKEN_VAR, URL_VAR};

const PROGRAM: &str = "/home/nexus/.nexus/bin/nexus-host";
const COPY: &str = "/home/nexus/.nexus/host/memory";

fn host() -> CloudHost {
    CloudHost {
        program: PathBuf::from(PROGRAM),
        memory_copy: PathBuf::from(COPY),
    }
}

fn tools(agent: SessionAgent, taken: &[&str], fence: &[(&str, &str)]) -> CloudTools {
    let taken: Vec<String> = taken.iter().map(|name| name.to_string()).collect();
    let fence: Vec<(String, String)> = fence.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    launch(
        agent,
        &host(),
        Path::new("/home/nexus/.nexus/host"),
        "t_1",
        "https://api.nexus.test",
        "nx_machine",
        &taken,
        &fence,
        |_| Some(("127.0.0.1:1234".into(), "launch_credential".into())),
    )
}

fn value<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
}

#[test]
fn claude_code_gets_the_host_as_the_nexus_server_signed_in_as_the_machine() {
    let tools = tools(SessionAgent::Claude, &[], &[]);
    assert_eq!(tools.names, ["nexus"]);
    let config = tools.args.join(" ");
    assert!(config.contains("--mcp-config"), "{config}");
    assert!(config.contains(PROGRAM) && config.contains(SERVE_ARG), "{config}");
    // The token reaches the server through the environment, never the arguments.
    assert!(!config.contains("nx_machine"), "{config}");
    assert_eq!(value(&tools.env, TOKEN_VAR), Some("nx_machine"));
    assert_eq!(value(&tools.env, URL_VAR), Some("https://api.nexus.test"));
}

#[test]
fn codex_gets_it_with_the_fence_named_so_connector_writes_stay_the_leases() {
    let fence = [
        (nexus_client::fence::SESSION_VAR, "ses_1"),
        (nexus_client::fence::TOKEN_VAR, "7"),
    ];
    let tools = tools(SessionAgent::Codex, &[], &fence);
    assert_eq!(tools.names, ["nexus"]);
    let config = tools.args.join(" ");
    assert!(config.starts_with("-c mcp_servers.nexus="), "{config}");
    for name in [
        URL_VAR,
        TOKEN_VAR,
        nexus_client::fence::SESSION_VAR,
        nexus_client::fence::TOKEN_VAR,
    ] {
        assert!(config.contains(name), "{name} in {config}");
    }
    assert!(!config.contains("nx_machine"), "{config}");
    assert_eq!(value(&tools.env, nexus_client::fence::SESSION_VAR), Some("ses_1"));
}

/// The server reads the notes' copy, read-only, as the session's own: Codex gets the names it must forward.
#[test]
fn the_server_gets_the_notes_copy_read_only() {
    use nexus_agent_memory::tools::{AGENT_ENV, COPY_ENV, ROOT_ENV, SESSION_ENV};
    for agent in [SessionAgent::Claude, SessionAgent::Codex] {
        let tools = tools(agent, &[], &[]);
        assert_eq!(value(&tools.env, ROOT_ENV), Some(COPY), "{agent:?}");
        assert_eq!(value(&tools.env, COPY_ENV), Some("1"), "{agent:?}");
        assert_eq!(value(&tools.env, SESSION_ENV), Some("t_1"), "{agent:?}");
        assert_eq!(value(&tools.env, AGENT_ENV), Some(agent.as_str()), "{agent:?}");
    }
    let codex = tools(SessionAgent::Codex, &[], &[]).args.join(" ");
    for name in [ROOT_ENV, COPY_ENV, SESSION_ENV, AGENT_ENV] {
        assert!(codex.contains(name), "{name} in {codex}");
    }
}

#[test]
fn a_nexus_server_in_mcp_json_wins() {
    assert_eq!(tools(SessionAgent::Claude, &["nexus"], &[]), CloudTools::default());
    assert_eq!(tools(SessionAgent::Codex, &["Nexus"], &[]), CloudTools::default());
    assert_eq!(tools(SessionAgent::Claude, &["github"], &[]).names, ["nexus"]);
    assert_eq!(tools(SessionAgent::Opencode, &["nexus"], &[]).names, ["nexus"]);
}

#[test]
fn an_unavailable_opencode_launcher_leaves_out_only_the_builtin() {
    let tools = launch(
        SessionAgent::Opencode,
        &host(),
        Path::new("/home/nexus/.nexus/host"),
        "t_1",
        "https://api.nexus.test",
        "nx_machine",
        &[],
        &[],
        |_| None,
    );
    assert!(tools.session.servers.is_empty());
    assert_eq!(tools.session.left_out, ["nexus"]);
    assert!(!tools.session.app_servers.nexus);
    assert!(!tools.session.cloud_without_tools);
}

#[test]
fn antigravity_keeps_the_cloud_tools_notice() {
    let tools = tools(SessionAgent::Antigravity, &[], &[]);
    assert!(tools.session.cloud_without_tools);
    assert!(tools.session.servers.is_empty());
}

#[test]
fn opencode_gets_a_launch_only_grant_for_the_fenced_builtin() {
    use nexus_workbench::{app_socket, mcp_launch};

    let relay = crate::app_relay::AppRelay::bind(
        crate::server::Hub::new(),
        std::sync::Arc::new(|| ("scope".into(), "sign-in".into())),
    )
    .expect("loopback launcher");
    let fence = [
        (nexus_client::fence::SESSION_VAR.into(), "ses_1".into()),
        (nexus_client::fence::TOKEN_VAR.into(), "7".into()),
    ];
    let tools = launch(
        SessionAgent::Opencode,
        &host(),
        Path::new("/home/nexus/.nexus/host"),
        "t_1",
        "https://api.nexus.test",
        "nx_machine",
        &[],
        &fence,
        |servers| {
            let token = relay.grant_launch("thread", "scope", "run", "sign-in", servers);
            Some((relay.address().to_string(), token))
        },
    );

    assert!(tools.args.is_empty() && tools.env.is_empty());
    assert_eq!(tools.names, ["nexus"]);
    assert!(!tools.session.cloud_without_tools);
    assert!(tools.session.app_servers.nexus && !tools.session.app_servers.browser);
    let entry = &tools.session.servers[0];
    assert!(!entry.to_string().contains("nx_machine"));
    let credential = entry["env"][1]["value"].as_str().expect("launcher credential");
    let ask = |request| app_socket::relay(&relay.address(), &request, mcp_servers::REPLY_WAIT).expect("launcher reply");
    let relayed = |tools| serde_json::json!({"token": credential, "tools": tools, "message": {"id": 1}});
    for tools in [
        serde_json::Value::Null,
        serde_json::json!(mcp_servers::PULL_REQUEST_TOOLS),
        serde_json::json!(mcp_servers::SECRET_TOOLS),
    ] {
        assert!(ask(relayed(tools)).contains(app_socket::INVALID));
    }
    let request = mcp_launch::request(credential, "nexus");
    let server = mcp_launch::answer(&ask(request.clone())).expect("built-in launcher settings");
    assert_eq!(server.command, PROGRAM);
    assert_eq!(server.args, [SERVE_ARG]);
    assert_eq!(server.env[TOKEN_VAR], "nx_machine");
    for (name, value) in fence {
        assert_eq!(server.env[&name], value);
    }
    assert!(!server.env.contains_key(mcp_servers::APP_ADDRESS_VAR));
    assert!(!server.env.contains_key(mcp_servers::APP_TOKEN_VAR));
    assert!(mcp_launch::answer(&ask(request.clone())).is_err());
    relay.end_run("run");
    assert!(ask(request).contains(app_socket::INVALID));
}

#[test]
fn gateway_mcp_tools_by_placement_and_agent() {
    use crate::app_relay::{AppRelay, AppTools};
    use std::sync::Arc;

    let relay = AppRelay::bind(crate::server::Hub::new(), Arc::new(|| (String::new(), String::new())))
        .expect("loopback launcher");
    let local = AppTools::new(PROGRAM.into(), relay);
    for agent in [SessionAgent::Claude, SessionAgent::Codex, SessionAgent::Opencode] {
        let local = local.launch(
            agent,
            "thread",
            "scope",
            "run",
            "https://api.nexus.test",
            "nx_fixture",
            None,
            nexus_agent_memory::Sharing::Off,
            &[],
        );
        assert_eq!(local.names, ["nexus", "nexus_browser"], "{agent:?}");
        let cloud = tools(agent, &[], &[]);
        assert_eq!(cloud.names, ["nexus"], "{agent:?}");
        assert_eq!(!cloud.session.servers.is_empty(), agent == SessionAgent::Opencode);
    }
}
