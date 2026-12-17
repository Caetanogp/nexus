use serde_json::json;

use super::*;

#[test]
fn a_local_server_keeps_its_env_names_only() {
    let value =
        json!({"mcpServers": {"git hub": {"command": "npx", "args": ["-y", "server"], "env": {"GITHUB_TOKEN": "v"}}}});
    let servers = from_json(&value);
    assert_eq!(servers.len(), 1);
    let (raw, draft, notes) = &servers[0];
    assert_eq!(raw, "git hub");
    assert_eq!(draft.name, "git-hub");
    assert_eq!(draft.command.as_deref(), Some("npx"));
    assert_eq!(draft.args, vec!["-y", "server"]);
    assert_eq!(draft.secrets, vec!["GITHUB_TOKEN"]);
    assert_eq!(notes, &vec!["Needs a value for GITHUB_TOKEN after import.".to_string()]);
}

#[test]
fn a_remote_server_keeps_its_header_names_only() {
    let value = json!({"mcpServers": {"linear": {"type": "http", "url": "https://x.example/mcp", "headers": {"Authorization": "Bearer v"}}}});
    let (_, draft, _) = &from_json(&value)[0];
    assert_eq!(draft.url.as_deref(), Some("https://x.example/mcp"));
    assert_eq!(draft.command, None);
    assert_eq!(draft.secrets, vec!["Authorization"]);
}

#[test]
fn a_server_with_neither_command_nor_url_is_left_out() {
    assert!(from_json(&json!({"mcpServers": {"x": {"args": ["a"]}}})).is_empty());
    assert!(from_json(&json!({"other": {}})).is_empty());
}

#[test]
fn arguments_that_look_like_keys_are_left_out() {
    let value = json!({"mcpServers": {"pg": {"command": "pg", "args": [
        "--password", "hunter2", "--db", "app", "--api-key=abc", "ghp_0123456789", "--token", "${PG_TOKEN}"
    ]}}});
    let (_, draft, notes) = &from_json(&value)[0];
    assert_eq!(draft.args, vec!["--db", "app", "--token", "${PG_TOKEN}"]);
    assert!(notes[0].starts_with("Left out 3 arguments"), "{notes:?}");
}

#[test]
fn plain_arguments_stay() {
    for arg in [
        "-y",
        "@modelcontextprotocol/server-github",
        "/home/me/projects",
        "serve",
        "--port=8080",
        "keyboard",
    ] {
        assert!(!looks_secret(arg), "{arg}");
    }
    for arg in ["sk-abc", "Bearer x", "token=abc", "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7"] {
        assert!(looks_secret(arg), "{arg}");
    }
}

#[test]
fn a_query_with_a_key_is_cut_from_the_address() {
    let value = json!({"mcpServers": {"s": {"url": "https://s.example/mcp?api_key=v&x=1"}}});
    let (_, draft, notes) = &from_json(&value)[0];
    assert_eq!(draft.url.as_deref(), Some("https://s.example/mcp"));
    assert!(notes[0].starts_with("Left out the address's query"));
    let kept = json!({"mcpServers": {"s": {"url": "https://s.example/mcp?region=eu"}}});
    assert_eq!(
        from_json(&kept)[0].1.url.as_deref(),
        Some("https://s.example/mcp?region=eu")
    );
}

#[test]
fn codex_servers_keep_env_and_header_names_and_the_bearer_variable_becomes_authorization() {
    let text = r#"
[mcp_servers.docs]
command = "docs-mcp"
args = ["serve"]
env = { DOCS_KEY = "v" }

[mcp_servers.tracker]
url = "https://t.example/mcp"
bearer_token_env_var = "TRACKER_TOKEN"
http_headers = { "X-Team" = "v" }
"#;
    let servers = from_toml(text);
    assert_eq!(servers.len(), 2);
    assert_eq!(servers[0].1.secrets, vec!["DOCS_KEY"]);
    assert_eq!(servers[1].1.secrets, vec!["X-Team", "Authorization"]);
    assert!(servers[1].2[0].contains("TRACKER_TOKEN"));
    assert!(from_toml("not = [toml").is_empty());
}

#[test]
fn legacy_scan_never_converts_sse_to_http() {
    let value = json!({"mcpServers":{"docs":{"type":"sse","url":"https://docs.example/mcp"}}});
    assert!(from_json(&value).is_empty());
}
