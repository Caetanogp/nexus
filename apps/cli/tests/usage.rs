#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("nexus-usage-test-{}", uuid::Uuid::new_v4()));
        for dir in ["bin", "home/.claude", "home/.gemini/antigravity-cli", "config"] {
            fs::create_dir_all(root.join(dir)).expect("test folder");
        }
        for (name, script) in [
            ("claude", include_str!("fixtures/usage/fake-claude")),
            ("agy", include_str!("fixtures/usage/fake-agy")),
        ] {
            let bin = root.join("bin").join(name);
            fs::write(&bin, script).expect("stand-in agent");
            fs::set_permissions(bin, fs::Permissions::from_mode(0o700)).expect("stand-in executable");
        }
        Self { root }
    }

    fn cli(&self, words: &[&str]) -> Command {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_nexus"));
        cli.current_dir(&self.root)
            .env_clear()
            .env("PATH", self.root.join("bin"))
            .env("HOME", self.root.join("home"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_CACHE_HOME", self.root.join("ordinary-cache"))
            .env("NEXUS_CONFIG", self.root.join("config/config.json"))
            // An explicit missing executable blocks fallback to common install directories.
            .env("NEXUS_CODEX_BIN", self.root.join("missing-codex"))
            .env("NEXUS_GROK_BIN", self.root.join("missing-grok"))
            .env("NEXUS_OPENCODE_BIN", self.root.join("missing-opencode"))
            .env("USAGE_TEST_CALLS", self.root.join("calls"))
            .arg("usage")
            .args(words);
        cli
    }

    fn data(&self) -> PathBuf {
        nexus_workbench::accounts::desktop_data_dir(Some(&self.root.join("home")), &|key| {
            (key == "XDG_DATA_HOME").then(|| self.root.join("data"))
        })
        .expect("Nexus data folder")
    }

    fn cache(&self) -> PathBuf {
        self.data().join("usage/round-v1.json")
    }

    fn calls(&self, name: &str) -> usize {
        fs::read_to_string(self.root.join("calls"))
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == name)
            .count()
    }

    fn json(&self, words: &[&str]) -> Value {
        read_json(self.cli(words).arg("--json").output().expect("run nexus usage"))
    }

    fn expire_cache(&self) {
        let path = self.cache();
        let mut round: Value = serde_json::from_slice(&fs::read(&path).expect("cache")).expect("cache JSON");
        round["started_at"] = json!(946_684_800_000_i64);
        round["checked_at"] = round["started_at"].clone();
        fs::write(path, round.to_string()).expect("age the cache");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
}

fn read_json(output: Output) -> Value {
    assert!(output.status.success(), "{:?}", output);
    assert!(output.stderr.is_empty(), "{:?}", output);
    serde_json::from_slice(&output.stdout).expect("usage report JSON")
}

fn rows(report: &Value) -> &[Value] {
    report["agents"].as_array().expect("agents")
}

fn agent<'a>(report: &'a Value, id: &str) -> &'a Value {
    rows(report).iter().find(|row| row["agent"] == id).expect("agent")
}

fn assert_private(text: &str, root: &Path) {
    for private in [
        "usage-person@example.invalid",
        "private-tier-suffix",
        "private-diagnostic",
        "/private/probe/path",
        "project-test-placeholder",
        "sk-test-placeholder",
        root.to_str().expect("fixture path"),
    ] {
        assert!(
            !text.contains(private),
            "private field in quota report or cache: {private}"
        );
    }
}

#[test]
fn signed_out_nexus_reads_local_plans_and_reuses_the_full_round_for_each_filter() {
    let f = Fixture::new();
    let report = f.json(&["agy", "--model", "Claude Sonnet 5.5"]);
    assert_eq!(rows(&report).len(), 1);
    let agy = agent(&report, "antigravity");
    assert_eq!(agy["account"], "own");
    assert_eq!(agy["status"], "low");
    assert_eq!(agy["left_percent"], 5.0);
    assert_eq!(agy["limits"].as_array().expect("limits").len(), 1);
    assert!(
        agy["note"]
            .as_str()
            .expect("note")
            .contains("only the agents' own logins")
    );

    let gemini = f.json(&["antigravity", "--model=Gemini 4 Neon"]);
    assert_eq!(agent(&gemini, "antigravity")["left_percent"], 80.0);
    let unmatched = f.json(&["agy", "--model", "test-no-match"]);
    assert_eq!(agent(&unmatched, "antigravity")["reason"], "model_unmatched");
    let all = f.json(&[]);
    assert_eq!(all["checked_at"], report["checked_at"]);
    assert!(all["checked_at"].as_str().expect("checked_at").ends_with('Z'));
    assert_eq!(agent(&all, "codex")["reason"], "not_installed");
    assert_eq!(agent(&all, "claude")["plan"], "max");
    assert_eq!(agent(&all, "claude")["limits"][0]["fetched_at"], Value::Null);
    assert_eq!(agent(&all, "claude")["limits"][0]["age_s"], Value::Null);
    assert_eq!(f.calls("agy"), 1);
    assert_eq!(f.calls("claude"), 1);
    assert_private(&all.to_string(), &f.root);
    assert_private(&fs::read_to_string(f.cache()).expect("cache"), &f.root);
    let mode = |path| fs::metadata(path).expect("private file").permissions().mode() & 0o777;
    assert_eq!(mode(f.cache()), 0o600);
    assert_eq!(mode(f.data().join("usage/round.lock")), 0o600);
    assert_eq!(mode(f.data().join("usage")), 0o700);

    let output = f
        .cli(&["agy", "--model", "Gemini 4 Neon"])
        .output()
        .expect("human output");
    assert!(output.status.success());
    let output = String::from_utf8(output.stdout).expect("human text");
    for text in [
        "antigravity / own",
        "80% left",
        "Gemini 4 Neon",
        "resets 2099-01-02",
        "Desktop accounts",
    ] {
        assert!(output.contains(text), "{output}");
    }
    assert_private(&output, &f.root);
    assert!(!f.root.join("ordinary-cache").exists());
    assert!(!f.root.join("config/config.json").exists());
}

#[test]
fn byo_reads_extra_profiles_without_adoption_or_config_writes() {
    let f = Fixture::new();
    let config = f.root.join("config/config.json");
    // Loading this saved Gateway normally migrates the config file.
    let saved = r#"{"url":"https://api.nexus.xyz","apiKey":"sk-test-placeholder","byo":true}"#;
    fs::write(&config, saved).expect("saved config");
    let plans = f.root.join("config").join(nexus_cli::usage_signals::PLANS_FILE);
    fs::write(&plans, "keep saved tiers").expect("saved tiers");

    let accounts = f.data().join("accounts/claude");
    let managed = accounts.join("a_123");
    fs::create_dir_all(&managed).expect("Desktop profile");
    let linked = f.root.join("linked-profile");
    fs::create_dir(&linked).expect("linked profile");
    fs::write(accounts.join("a_456.link"), linked.to_str().expect("link path")).expect("profile link");
    fs::write(accounts.join("a_789.link"), "/private/probe/path").expect("broken link");

    let home = f.root.join("home");
    let own = home.join(".claude");
    let unadopted = home.join(".claude-unadopted");
    fs::create_dir(&unadopted).expect("unadopted profile");
    for dir in [&own, &managed, &linked, &unadopted] {
        fs::write(dir.join(".credentials.json"), "sk-test-placeholder").expect("stand-in credentials");
        fs::write(dir.join("settings.json"), "{}").expect("settings");
    }
    symlink(&unadopted, home.join(".claude-alternate")).expect("unadopted profile alias");
    let report = read_json(
        f.cli(&["claude", "--json"])
            .env("ANTHROPIC_API_KEY", "sk-test-placeholder")
            .env("ANTHROPIC_BASE_URL", "http://127.0.0.1:1")
            .env("CLAUDE_CODE_OAUTH_TOKEN", "sk-test-placeholder")
            .env("GEMINI_API_KEY", "sk-test-placeholder")
            .output()
            .expect("BYO usage"),
    );
    let logins: Vec<_> = rows(&report)
        .iter()
        .map(|row| (row["account"].as_str(), row["left_percent"].as_f64()))
        .collect();
    assert_eq!(
        logins,
        [
            (Some("own"), Some(75.0)),
            (Some("a_123"), Some(10.0)),
            (Some("a_456"), Some(10.0))
        ]
    );
    assert_eq!(f.calls("claude"), 3);
    assert_eq!(f.calls("agy"), 1);
    assert_eq!(fs::read_dir(accounts).expect("existing accounts").count(), 3);
    for dir in [&own, &managed, &linked, &unadopted] {
        assert_eq!(fs::read_dir(dir).expect("profile").count(), 2);
        assert_eq!(
            fs::read_to_string(dir.join(".credentials.json")).expect("unchanged credentials"),
            "sk-test-placeholder"
        );
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).expect("unchanged settings"),
            "{}"
        );
    }
    assert_eq!(fs::read_to_string(config).expect("unchanged config"), saved);
    assert_eq!(fs::read_to_string(plans).expect("unchanged tiers"), "keep saved tiers");
    assert_eq!(fs::read_dir(f.root.join("config")).expect("config folder").count(), 2);
    assert!(!f.root.join("ordinary-cache").exists());
    assert!(!f.data().join("service.sock").exists());
    assert_private(&report.to_string(), &f.root);
    assert_private(&fs::read_to_string(f.cache()).expect("cache"), &f.root);

    fs::remove_file(f.data().join("accounts/claude/a_456.link")).expect("remove the linked extra");
    let next = f.json(&["claude"]);
    assert_eq!(rows(&next).len(), 2);
    assert_eq!(f.calls("claude"), 3);
}

#[test]
fn quota_failures_and_google_cloud_report_safe_reasons() {
    let f = Fixture::new();
    let agy_cloud = f.root.join("cloud.json");
    fs::write(
        &agy_cloud,
        include_str!("../../../crates/nexus-client/tests/fixtures/agy-1.5.11-usage-google-cloud.json"),
    )
    .expect("Google Cloud usage fixture");
    fs::write(
        f.root.join("home/.gemini/antigravity-cli/settings.json"),
        r#"{"gcp":{"project":"project-test-placeholder"}}"#,
    )
    .expect("Google Cloud settings");
    let output = f
        .cli(&["--json"])
        .env("USAGE_TEST_CLAUDE", "failure")
        .env("USAGE_TEST_AGY_ANSWER", agy_cloud)
        .output()
        .expect("failed reading");
    let report = read_json(output);
    assert_eq!(agent(&report, "claude")["reason"], "failed");
    assert_eq!(agent(&report, "antigravity")["reason"], "google_cloud");
    assert_eq!(agent(&report, "antigravity")["plan"], "Google Cloud");
    assert_private(&report.to_string(), &f.root);
    assert_private(&fs::read_to_string(f.cache()).expect("cache"), &f.root);
    assert_eq!(agent(&f.json(&["claude"]), "claude")["reason"], "failed");
    assert_eq!(f.calls("claude"), 1);
}

#[test]
fn concurrent_cli_processes_share_the_round_and_expired_or_malformed_cache_recovers() {
    let f = Fixture::new();
    let sleep = ["/bin/sleep", "/usr/bin/sleep"]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .expect("sleep");
    symlink(sleep, f.root.join("bin/sleep")).expect("allow the fixture's sleep only");
    let mut first = f.cli(&["claude", "--json"]);
    first
        .env("USAGE_TEST_DELAY", "0.3")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let first = first.spawn().expect("first CLI");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while f.calls("claude") == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(f.calls("claude"), 1, "the first CLI entered the probe");
    let second = f.json(&["agy"]);
    let first = read_json(first.wait_with_output().expect("first CLI report"));
    assert_eq!(first["checked_at"], second["checked_at"]);
    assert_eq!(f.calls("agy"), 1);
    assert_eq!(f.calls("claude"), 1);

    f.expire_cache();
    let fresh = f.json(&["claude"]);
    assert_ne!(fresh["checked_at"], first["checked_at"]);
    assert_eq!(f.calls("claude"), 2);
    fs::write(f.cache(), b"{malformed private-diagnostic").expect("break the cache");
    let fresh = f.json(&["claude"]);
    assert_eq!(agent(&fresh, "claude")["status"], "ok");
    assert_eq!(f.calls("claude"), 3);
    assert_private(&fs::read_to_string(f.cache()).expect("repaired cache"), &f.root);
}

#[test]
fn invalid_arguments_exit_without_writing_and_empty_inventory_is_cooled_down() {
    let f = Fixture::new();
    for words in [
        &["never@invalid"][..],
        &["acp"],
        &["claude", "agy"],
        &["--refresh"],
        &["--model"],
        &["--model="],
    ] {
        let output = f.cli(words).arg("--json").output().expect("bad arguments");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("never@invalid"));
    }
    assert!(!f.data().exists());

    let first = read_json(
        f.cli(&["--json"])
            .env("NEXUS_CLAUDE_BIN", f.root.join("missing-claude"))
            .env("NEXUS_ANTIGRAVITY_BIN", f.root.join("missing-agy"))
            .output()
            .expect("empty probe round"),
    );
    assert_eq!(agent(&first, "claude")["reason"], "not_installed");
    assert_eq!(agent(&first, "antigravity")["reason"], "not_installed");
    let cached = f.json(&[]);
    assert_eq!(cached["checked_at"], first["checked_at"]);
    assert_eq!(agent(&cached, "claude")["reason"], "not_read");
    assert_eq!(f.calls("claude"), 0);
    assert_eq!(f.calls("agy"), 0);
}

#[test]
fn signed_out_agent_and_api_key_agent_keep_their_distinct_reasons() {
    let f = Fixture::new();
    let settings = f.root.join("home/.gemini/antigravity-cli/settings.json");
    fs::write(&settings, r#"{"modelProvider":"gemini"}"#).expect("BYO agent settings");
    let report = read_json(
        f.cli(&["--json"])
            .env("USAGE_TEST_CLAUDE", "signed-out")
            .output()
            .expect("signed-out and API key readings"),
    );
    assert_eq!(agent(&report, "claude")["reason"], "signed_out");
    assert_eq!(agent(&report, "antigravity")["reason"], "api_key");
    assert_eq!(f.calls("agy"), 0);
    assert_eq!(
        fs::read_to_string(settings).expect("settings"),
        r#"{"modelProvider":"gemini"}"#
    );
    assert_private(&report.to_string(), &f.root);
}

#[test]
fn dangling_lock_link_cannot_create_a_file_outside_the_cache() {
    let f = Fixture::new();
    let cache = f.data().join("usage");
    fs::create_dir_all(&cache).expect("existing cache directory");
    let target = f.root.join("home/.claude/unexpected");
    symlink(&target, cache.join("round.lock")).expect("dangling link");
    let report = f.json(&["claude"]);
    assert_eq!(agent(&report, "claude")["reason"], "not_read");
    assert_eq!(f.calls("claude"), 0);
    assert!(!target.exists());
    assert_private(&report.to_string(), &f.root);
}

#[path = "usage/review.rs"]
mod review;
