use super::*;

#[tokio::test]
async fn only_check_for_native_conflicts_when_a_server_was_skipped() {
    let mut f = Fixture::new();
    f.check().await.expect("no native config");
    for args in [
        vec!["--config", "mcp_servers.db.command='fake'"],
        vec!["-c", "mcp_servers.db.env_vars=[]"],
        vec!["--config=mcp_servers.db.url='https://example.test'"],
        vec!["-cmcp_servers={db={command='fake'}}"],
    ] {
        f.spawn.args = args.into_iter().map(String::from).collect();
        assert!(f.check().await.is_err());
        check_in(&f.spawn, &[], &f.root).await.expect("no skipped server");
    }
    f.spawn.args.clear();
    f.write("project/.codex", "[mcp_servers.db]\nurl='https://example.test'");
    assert!(f.check().await.is_err());
    f.write("project/.codex", "[broken");
    assert_eq!(
        f.check().await.expect_err("reject malformed project configuration"),
        UNCHECKED
    );
}

struct Fixture {
    root: std::path::PathBuf,
    spawn: Spawn,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("codex-layers-{}", uuid::Uuid::new_v4()));
        for path in ["etc/codex", "profile", "project/.codex"] {
            std::fs::create_dir_all(root.join(path)).expect("create the isolated configuration layer");
        }
        let root = root.canonicalize().expect("resolve the fixture root");
        let spawn = Spawn {
            program: "fake".into(),
            args: Vec::new(),
            cwd: root.join("project"),
            env: [("CODEX_HOME".into(), root.join("profile").to_string_lossy().into_owned())].into(),
        };
        Self { root, spawn }
    }

    fn write(&self, dir: &str, config: &str) {
        std::fs::write(self.root.join(dir).join("config.toml"), config).expect("write the Codex configuration fixture");
    }

    async fn check(&self) -> Result<(), String> {
        check_in(&self.spawn, &["db".into()], &self.root).await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).expect("remove the isolated Codex configuration");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn active_system_server_conflicts_only_when_skipped() {
    let f = Fixture::new();
    f.write("etc/codex", "[mcp_servers.db]\ncommand='fake'");
    check_in(&f.spawn, &[], &f.root)
        .await
        .expect("skip the system check when no servers were omitted");
    assert!(f.check().await.is_err());
    f.write("etc/codex", "[broken");
    check_in(&f.spawn, &[], &f.root)
        .await
        .expect("ignore malformed system configuration when no servers were omitted");
    assert_eq!(
        f.check().await.expect_err("reject malformed system configuration"),
        UNCHECKED
    );
}

#[tokio::test]
async fn disabled_servers_do_not_hide_active_or_uncertain_layers() {
    let mut f = Fixture::new();
    let off = "[mcp_servers.db]\ncommand='fake'\nenabled=false";
    f.write("profile", off);
    f.check().await.expect("disabled profile");
    f.write("etc/codex", off);
    f.write("project/.codex", off);
    f.check().await.expect("all disabled");
    #[cfg(unix)]
    {
        f.write("etc/codex", "[mcp_servers.db]\ncommand='fake'");
        assert!(f.check().await.is_err());
        f.write("etc/codex", off);
    }
    f.write("project/.codex", "[mcp_servers.db]\nenabled=true");
    assert!(f.check().await.is_err());
    f.write("project/.codex", "[mcp_servers.db]\nenabled='false'");
    assert!(f.check().await.is_err());
    f.write(
        "project/.codex",
        "[mcp_servers.db]\nurl='https://example.test'\nenabled=false",
    );
    f.check().await.expect("disabled URL");
    f.spawn.args = vec!["-c".into(), "mcp_servers.db.enabled=true".into()];
    assert!(f.check().await.is_err());
}

#[tokio::test]
async fn bare_cli_values_only_block_matching_names() {
    let mut f = Fixture::new();
    f.spawn.args = vec!["-c".into(), "mcp_servers_extra.mode=custom".into()];
    f.check().await.expect("unrelated configuration root");
    for name in ["other", "db2", "'other.name'"] {
        f.spawn.args = vec!["-c".into(), format!("mcp_servers.{name}.command=other-mcp")];
        f.check().await.expect("unrelated bare value");
    }
    f.spawn.args = vec!["--config=mcp_servers.db.command=db-mcp".into()];
    assert!(f.check().await.is_err());
}

#[tokio::test]
async fn missing_relay_blocks_a_matching_native_server_only() {
    let fixture = Fixture::new();
    let servers: Vec<crate::mcp_servers::McpServer> = serde_json::from_value(serde_json::json!([
        {"name":"db","command":"fake-db","secrets":["TOKEN"]},
        {"name":"remote","url":"https://example.test"},
        {"name":"off","command":"fake-off","enabled":false}
    ]))
    .expect("parse the mixed Settings server fixture");
    let session = crate::mcp_servers::SessionMcp::without_codex_relay(&servers);
    fixture.write("profile", "[mcp_servers.other]\ncommand='other'\n[mcp_servers.off]\ncommand='off'\n[mcp_servers.remote]\ncommand='remote'");
    check_in(&fixture.spawn, &session.left_out, &fixture.root)
        .await
        .expect("no omitted name matches");
    fixture.write("profile", "[mcp_servers.db]\ncommand='different-db'");
    let refusal = check_in(&fixture.spawn, &session.left_out, &fixture.root)
        .await
        .expect_err("matching native db");
    assert!(refusal.contains("name db"));
}
