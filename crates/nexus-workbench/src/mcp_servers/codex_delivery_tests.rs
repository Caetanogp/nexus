use super::*;

fn duplicate_tokens() -> (Vec<McpServer>, Values) {
    let servers = serde_json::from_value(serde_json::json!([
        {"name":"first","command":"fake-a","secrets":["TOKEN"]},
        {"name":"second","command":"fake-b","secrets":["TOKEN"]}
    ]))
    .expect("parse servers with duplicate token names");
    let values = Values::from([
        ("first".into(), BTreeMap::from([("TOKEN".into(), "fake-one".into())])),
        ("second".into(), BTreeMap::from([("TOKEN".into(), "fake-two".into())])),
    ]);
    (servers, values)
}

fn check(args: &[String], env: BTreeMap<String, String>, granted: crate::app_socket::Launchables) {
    assert_eq!(env.get("TOKEN"), None);
    assert_eq!(env[LAUNCH_TOKEN_VAR], "grant");
    assert_eq!(env[LAUNCH_ADDRESS_VAR], "socket");
    assert_eq!(env.len(), 2);
    let args = args.join(" ");
    assert!(!args.contains("fake-one") && !args.contains("fake-two"));
    for (name, value) in [("first", "fake-one"), ("second", "fake-two")] {
        assert!(args.contains(&launch_arg(name)));
        assert_eq!(granted[name].env, BTreeMap::from([("TOKEN".into(), value.into())]));
        let removed = [
            LAUNCH_TOKEN_VAR,
            APP_TOKEN_VAR,
            nexus_client::fence::SESSION_VAR,
            nexus_client::fence::TOKEN_VAR,
        ];
        let child =
            crate::mcp_launch::command(&granted[name], removed.map(|key| (key.into(), "fake-inherited".into())));
        for key in removed {
            assert!(child.get_envs().any(|(k, v)| k == key && v.is_none()));
        }
        assert!(
            child
                .get_envs()
                .any(|(k, v)| k == "TOKEN" && v == Some(std::ffi::OsStr::new(value)))
        );
        assert_eq!(granted[name].inherited, InheritedEnv::NoCredentialsOrFence);
    }
}

#[test]
fn signed_in_codex_isolates_duplicate_tokens() {
    let (servers, values) = duplicate_tokens();
    let mut granted = Default::default();
    let agent = SessionAgent::Codex;
    let launched = through_launcher_or_builtin(agent, "launcher", &servers, &values, Default::default(), |entries| {
        granted = entries;
        Some(("socket".into(), "grant".into()))
    });
    let (args, env) = match launched {
        Some(result) => (result.args, result.env),
        None => launch(agent, &servers, &values),
    };
    check(&args, env.into_iter().collect(), granted);
}

#[test]
fn subscription_codex_isolates_duplicate_tokens() {
    let (mut servers, mut values) = duplicate_tokens();
    let mut reserved = servers[0].clone();
    reserved.name = "Nexus".into();
    values.insert(
        reserved.name.clone(),
        BTreeMap::from([("TOKEN".into(), "reserved-value".into())]),
    );
    servers.push(reserved);
    let mut granted = Default::default();
    let mut launch = crate::Launch {
        attribution: None,
        spawn: crate::process::Spawn {
            program: "codex".into(),
            args: vec![],
            cwd: ".".into(),
            env: Default::default(),
        },
        nexus_session: None,
        subscription_usage: None,
        local_run: Some("run".into()),
        model: None,
        local_provider: None,
        session_mcp: Default::default(),
    };
    configure_local(
        &mut launch,
        SessionAgent::Codex,
        Some(Path::new("launcher")),
        &servers,
        &values,
        |_, _| None,
    );
    assert_eq!(launch.session_mcp.left_out, ["first", "second"]);
    assert!(launch.spawn.args.is_empty());
    assert!(launch.spawn.env.is_empty());
    configure_local(
        &mut launch,
        SessionAgent::Codex,
        Some(Path::new("launcher")),
        &servers,
        &values,
        |_, entries| {
            granted = entries;
            Some(("socket".into(), "grant".into()))
        },
    );
    assert!(!granted.contains_key("Nexus"));
    assert!(!launch.spawn.args.iter().any(|arg| arg.contains("mcp_servers.Nexus=")));
    check(&launch.spawn.args, launch.spawn.env.into_iter().collect(), granted);
}

#[test]
fn only_app_supplied_builtins_bypass_a_missing_grant() {
    let (mut servers, mut values) = duplicate_tokens();
    let (mut nexus, mut own) =
        builtin(&servers, "launcher", "https://example.test", "fake-gateway").expect("add the built-in Nexus server");
    with_app_tools(&mut nexus, &mut own, "socket", "fake-app");
    let (browser, browser_values) =
        browser(&servers, "launcher", "socket", "fake-browser").expect("add the built-in browser server");
    values.extend(own);
    values.extend(browser_values);
    servers.insert(0, nexus);
    servers.push(browser);
    servers.push(
        serde_json::from_value(serde_json::json!({"name":"remote","url":"https://example.test","secrets":["Auth"]}))
            .expect("parse the HTTP server fixture"),
    );
    values.insert("remote".into(), BTreeMap::from([("Auth".into(), "fake-http".into())]));
    let app = AppServers {
        nexus: true,
        browser: true,
        ..Default::default()
    };
    for granted in [false, true] {
        let result = through_launcher_or_builtin(SessionAgent::Codex, "launcher", &servers, &values, app, |entries| {
            assert_eq!(
                entries.keys().map(String::as_str).collect::<Vec<_>>(),
                ["first", "second"]
            );
            granted.then(|| ("socket".into(), "fake-launch".into()))
        })
        .expect("prepare Codex with app-provided servers");
        let env: BTreeMap<_, _> = result.env.into_iter().collect();
        assert_eq!(env[APP_TOKEN_VAR], "fake-app");
        assert_eq!(env[BROWSER_TOKEN_VAR], "fake-browser");
        assert_eq!(env[TOKEN_VAR], "fake-gateway");
        assert_eq!(env.contains_key(LAUNCH_TOKEN_VAR), granted);
        assert!(!env.contains_key("TOKEN"));
        let args = result.args.join(" ");
        assert!(args.contains("tool_timeout_sec="));
        assert!(args.contains(&format!("mcp_servers.{BROWSER}=")));
        assert_eq!(args.contains("--mcp-launch=first"), granted);
        assert_eq!(result.left_out.is_empty(), granted);
        let header = header_var(if granted { 4 } else { 2 }, 0);
        assert!(args.contains(&header));
        assert_eq!(env[&header], "fake-http");
    }
    // Identical commands and names loaded from Settings have no app provenance.
    let result = through_launcher_or_builtin(
        SessionAgent::Codex,
        "launcher",
        &servers,
        &values,
        AppServers::default(),
        |_| None,
    )
    .expect("report omitted Settings servers without a grant");
    assert_eq!(result.left_out, [BUILTIN, "first", "second", BROWSER]);
    assert_eq!(result.env, [(header_var(0, 0), "fake-http".into())]);
}

#[test]
fn absent_launcher_never_starts_settings_directly() {
    let (mut servers, values) = duplicate_tokens();
    servers[1].enabled = false;
    let result = through_launcher_or_builtin(
        SessionAgent::Codex,
        "",
        &servers,
        &values,
        AppServers::default(),
        |_| panic!("no launcher"),
    )
    .expect("report omitted servers without a launcher");
    assert_eq!(result.left_out, ["first"]);
    assert!(result.env.is_empty());
    assert!(result.args.is_empty());
}

#[test]
fn codex_replaces_inherited_grants_even_with_no_local_servers() {
    let (servers, values) = duplicate_tokens();
    for (entries, grant) in [(&servers[..], true), (&servers[..], false), (&[][..], false)] {
        let launched = through_launcher_or_builtin(
            SessionAgent::Codex,
            "launcher",
            entries,
            &values,
            Default::default(),
            |_| grant.then(|| ("current-address".into(), "current-token".into())),
        )
        .expect("prepare the current Codex run");
        let mut env: std::collections::HashMap<String, String> = [
            LAUNCH_ADDRESS_VAR,
            LAUNCH_TOKEN_VAR,
            APP_ADDRESS_VAR,
            APP_TOKEN_VAR,
            BROWSER_TOKEN_VAR,
            BROWSER_ADDRESS_VAR,
        ]
        .into_iter()
        .map(|name| (name.into(), "stale-parent".into()))
        .collect();
        install_run_env(&mut env, launched.env);
        assert!(env.values().all(|value| value != "stale-parent"));
        assert_eq!(
            env.get(LAUNCH_TOKEN_VAR).map(String::as_str),
            grant.then_some("current-token")
        );
    }
}
