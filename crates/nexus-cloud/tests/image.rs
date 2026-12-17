//! The golden image build (scripts/cloud-image.sh) against the fake boat: the script creates a builder, runs
//! the install over `/commands` (on this computer, in a throwaway home, with stand-ins for `npm`, `sudo`, `loginctl`
//! and the uv installer), checks that no secret is in, saves the snapshots, keeps the newest three and deletes the
//! builder. Needs `curl` and `jq`.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{Scratch, script, stubs};
use nexus_cloud::fake::{Config, FakeBoat};
use nexus_cloud::link::PLAYWRIGHT_MCP;
use serde_json::{Value, json};
use sha2::Digest as _;

fn script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/cloud-image.sh")
}

/// A fake boat whose commands run in `home`, with `bin` first on their PATH.
async fn boat(dir: &Path) -> (FakeBoat, PathBuf) {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{e}"));
    let bin = stubs(dir);
    // The real build needs these; here they only leave the marks the script checks.
    let h = home.display();
    script(
        &bin.join("npm"),
        &format!(
            r#"case "$1 $2" in
"install -g")
  if [ "$3" = --prefix ]; then
    pkg="$5"; ver="${{pkg##*@}}"; mkdir -p "$4/bin"
    case "$pkg" in
      @openai/codex*) printf '#!/bin/sh\necho "codex-cli %s"\n' "$ver" > "$4/bin/codex"; chmod 755 "$4/bin/codex" ;;
      @opencode/cli*) printf '#!/bin/sh\necho "%s"\n' "$ver" > "$4/bin/opencode"; chmod 755 "$4/bin/opencode" ;;
      *) printf '#!/bin/sh\necho "%s (Claude Code)"\n' "$ver" > "$4/bin/claude"; chmod 755 "$4/bin/claude" ;;
    esac
  else
    echo "$3" >> '{h}/.npm-global'
    mkdir -p '{h}/.npm-root/@playwright/mcp'
    echo '{{"dependencies":{{"playwright":"1.65.0-test"}}}}' > '{h}/.npm-root/@playwright/mcp/package.json'
  fi ;;
"ls -g") grep -qx "$3" '{h}/.npm-global' 2>/dev/null ;;
"root -g") echo '{h}/.npm-root' ;;
esac"#
        ),
    );
    script(
        &bin.join("npx"),
        &format!(
            "echo \"$*\" >> '{h}/.npx'\ncase \"$*\" in *' install chromium') mkdir -p \"$PLAYWRIGHT_BROWSERS_PATH/chromium-1234\" ;; esac"
        ),
    );
    // boat's base image has ffmpeg; apt installs the build packages (stage build) and sccache.
    script(&bin.join("apt-get"), &format!("echo \"$*\" >> '{h}/.apt-get'"));
    script(&bin.join("ffmpeg"), "echo ffmpeg");
    // apt's stand-in installs nothing: sccache is here as the image's check expects it.
    script(&bin.join("sccache"), "echo sccache");
    script(&bin.join("sudo"), "[ \"$1\" = -n ] && shift; exec \"$@\"");
    script(
        &bin.join("loginctl"),
        &format!(
            "case \"$1\" in show-user) [ -f '{h}/.linger' ] && echo yes || echo no ;; enable-linger) touch '{h}/.linger' ;; esac",
            h = home.display()
        ),
    );
    script(
        &bin.join("curl"),
        "case \"$*\" in *astral.sh*) echo 'mkdir -p \"$UV_UNMANAGED_INSTALL\"; printf \"#!/bin/sh\\necho uv 0.13.7\\n\" > \"$UV_UNMANAGED_INSTALL/uv\"; chmod 755 \"$UV_UNMANAGED_INSTALL/uv\"' ;; *) exec /usr/bin/curl \"$@\" ;; esac",
    );
    let fake = FakeBoat::start(Config {
        ready_after: Duration::from_millis(100),
        stop_after: Duration::from_millis(100),
        exec_cwd: Some(home.clone()),
        exec_env: vec![
            ("HOME".into(), home.display().to_string()),
            ("PATH".into(), format!("{}:/usr/bin:/bin", bin.display())),
            // The system files go here, not into this computer's /etc.
            ("SYSTEM_ROOT".into(), dir.join("root").display().to_string()),
        ],
        ..Config::default()
    })
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    (fake, home)
}

/// The nexus-host the build installs: a script that says its version, gzipped as the release file is.
fn host_file(dir: &Path) -> PathBuf {
    let plain = dir.join("nexus-host");
    script(&plain, "[ \"$1\" = version ] && echo 'nexus-host 0.1.0-test'");
    let gz = dir.join("nexus-host.gz");
    let done = nexus_workbench::process::command("sh")
        .arg("-c")
        .arg("gzip -9 --no-name --stdout \"$1\" > \"$2\"")
        .arg("sh")
        .arg(&plain)
        .arg(&gz)
        .status();
    assert!(done.is_ok_and(|s| s.success()));
    gz
}

/// The Nexus CLI the build installs: a script that says the pinned version, and its checksum.
fn cli_file(dir: &Path) -> (PathBuf, String) {
    let cli = dir.join("nexus-cli");
    script(&cli, "[ \"$1\" = --version ] && echo 'nexus 0.45.0+test'");
    let bytes = std::fs::read(&cli).unwrap_or_else(|e| panic!("{e}"));
    let sha = sha2::Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (cli, sha)
}

async fn build(fake: &FakeBoat, host: &Path, version: &str) -> std::process::Output {
    build_with(fake, host, version, &[]).await
}

async fn build_with(fake: &FakeBoat, host: &Path, version: &str, more: &[(&str, &str)]) -> std::process::Output {
    let (cli, sha) = cli_file(host.parent().unwrap_or(host));
    nexus_workbench::process::async_command("sh")
        .arg(script_path())
        .env("BOAT_API_KEY", "boat_fake")
        .env("BOAT_API_BASE", fake.url())
        .env("NEXUS_HOST_PATH", host)
        .env("VERSION", version)
        .env("IMAGE_HOST_VERSION", version)
        .env("CLOUD_IMAGE_POLL_S", "0.2")
        .env("CLOUD_IMAGE_TIMEOUT_S", "60")
        .env("NEXUS_CLI_URL", format!("file://{}", cli.display()))
        .env("NEXUS_CLI_SHA256", sha)
        .envs(more.iter().copied())
        .output()
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

fn text(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// One call to the fake with `curl` (the script's own client): the status and the body.
async fn call(fake: &FakeBoat, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut command = nexus_workbench::process::async_command("curl");
    command
        .args([
            "-sS",
            "-X",
            method,
            "-H",
            "Authorization: Bearer boat_fake",
            "-w",
            "\n%{http_code}",
        ])
        .arg(format!("{}{path}", fake.url()));
    if let Some(body) = body {
        command.args(["-H", "Content-Type: application/json", "-d", &body.to_string()]);
    }
    let output = command.output().await.unwrap_or_else(|e| panic!("{e}"));
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    let (body, status) = out.rsplit_once('\n').unwrap_or(("", "0"));
    (
        status.trim().parse().unwrap_or(0),
        serde_json::from_str(body).unwrap_or_default(),
    )
}

async fn names(fake: &FakeBoat) -> Vec<String> {
    let (_, answer) = call(fake, "GET", "/saved-snapshots", None).await;
    let mut all: Vec<String> = answer["snapshots"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    all.sort();
    all
}

fn builders(fake: &FakeBoat) -> Vec<String> {
    fake.calls()
        .iter()
        .filter(|c| c.method == "DELETE" && c.path.starts_with("/sandboxes/"))
        .map(|c| c.path.trim_start_matches("/sandboxes/").to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn builds_the_image_saves_it_twice_keeps_three_versions_and_deletes_every_builder() {
    let dir = Scratch::new("image");
    let (fake, home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    for version in [
        "0.1.0-internal.1",
        "0.1.0-internal.2",
        "0.1.0-internal.3",
        "0.1.0-internal.4",
    ] {
        let output = build(&fake, &host, version).await;
        assert!(output.status.success(), "{version}: {}", text(&output));
    }

    // What the machine got.
    // The folder is the version the host reports (the fake says 0.1.0-test), not the snapshot's slug.
    let bin = home.join(".nexus/host").join("0.1.0-test").join("nexus-host");
    assert!(bin.is_file(), "nexus-host installed under the version's folder");
    let unit = std::fs::read_to_string(home.join(".config/systemd/user/nexus-host.service")).unwrap_or_default();
    assert!(unit.contains("serve") && unit.contains("WantedBy=default.target"));
    // The installer starts the host through this unit, at the version `current` names.
    assert!(unit.contains("/.nexus/host/current/nexus-host"), "{unit}");
    assert_eq!(
        std::fs::read_link(home.join(".nexus/host/current")).ok(),
        Some(PathBuf::from("0.1.0-test"))
    );
    assert_eq!(
        std::fs::read_to_string(home.join(".nexus/host/service")).unwrap_or_default(),
        "nexus-host.service\n"
    );
    assert!(
        home.join(".config/systemd/user/default.target.wants/nexus-host.service")
            .is_symlink()
    );
    assert!(home.join(".linger").exists(), "linger enabled");
    assert!(!home.join(".nexus/host/token").exists(), "the host was never started");
    let claude = nexus_workbench::process::command(home.join(".local/bin/claude"))
        .arg("--version")
        .output();
    assert!(claude.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).starts_with("2.1.")));
    let state: Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap_or_default())
        .unwrap_or_default();
    assert_eq!(state["hasCompletedOnboarding"], json!(true));
    assert_eq!(state["autoUpdates"], json!(false));
    let settings: Value =
        serde_json::from_str(&std::fs::read_to_string(home.join(".claude/settings.json")).unwrap_or_default())
            .unwrap_or_default();
    assert_eq!(settings["env"]["DISABLE_AUTOUPDATER"], json!("1"));
    assert!(
        std::fs::read_to_string(home.join(".npm-global"))
            .unwrap_or_default()
            .lines()
            .any(|l| l == PLAYWRIGHT_MCP),
        "the Playwright MCP package link.rs names"
    );
    assert!(home.join(".local/bin/uv").is_file());
    let codex = nexus_workbench::process::command(home.join(".local/bin/codex"))
        .arg("--version")
        .output();
    assert!(codex.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).starts_with("codex-cli 0.")));
    assert!(!home.join(".codex/auth.json").exists(), "no Codex sign-in");
    let opencode = nexus_workbench::process::command(home.join(".local/bin/opencode"))
        .arg("--version")
        .output();
    assert!(opencode.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).starts_with("2.4.")));
    assert!(
        !home.join(".local/share/opencode/auth.json").exists(),
        "no OpenCode sign-in"
    );
    assert!(
        home.join(".nexus/browsers/chromium-1234").is_dir(),
        "Chromium in the persisted folder"
    );
    let npx = std::fs::read_to_string(home.join(".npx")).unwrap_or_default();
    assert!(npx.contains("playwright@1.65.0-test install-deps chromium"), "{npx}");
    assert!(
        std::fs::read_to_string(home.join(".claude/settings.json"))
            .unwrap_or_default()
            .contains("PLAYWRIGHT_BROWSERS_PATH")
    );
    assert!(home.join(".nexus/cloud-image.json").is_file());
    let apt = std::fs::read_to_string(home.join(".apt-get")).unwrap_or_default();
    assert!(
        apt.contains("libgtk-3-dev") && apt.contains("clang"),
        "the build packages: {apt}"
    );
    // Cargo's user config turns off the incremental cache that filled cloud disks.
    let cargo = std::fs::read_to_string(home.join(".cargo/config.toml")).unwrap_or_default();
    assert!(cargo.contains("[build]\nincremental = false\n"), "{cargo}");
    // ...and shares compiled crates through sccache, its cache kept with the snapshot and capped.
    assert!(cargo.contains("rustc-wrapper = \"sccache\""), "{cargo}");
    assert!(apt.contains("sccache"), "{apt}");
    let sccache = std::fs::read_to_string(home.join(".config/sccache/config")).unwrap_or_default();
    assert!(
        sccache.contains(&format!("dir = \"{}/.nexus/sccache\"", home.display())),
        "{sccache}"
    );
    assert!(sccache.contains("size = 5368709120"), "{sccache}");
    // The Nexus CLI, in the installer's layout and on the agents' PATH, not signed in.
    let nexus = nexus_workbench::process::command(home.join(".local/bin/nexus"))
        .arg("--version")
        .output();
    assert!(nexus.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).starts_with("nexus 0.45.0")));
    assert!(home.join(".nexus/lib/nexus").is_file());
    let wrapper = std::fs::read_to_string(home.join(".nexus/bin/nexus")).unwrap_or_default();
    assert!(
        wrapper.contains(&format!("exec \"{}\"", home.join(".nexus/lib/nexus").display())),
        "{wrapper}"
    );
    assert!(!home.join(".nexus/factory/config.json").exists(), "no Nexus sign-in");
    assert!(home.join(".boat/pre-stop").is_file());
    // The journal kept across boots, and the unit that says at boot how the last one ended.
    let root = dir.path().join("root");
    let journald = std::fs::read_to_string(root.join("etc/systemd/journald.conf.d/nexus.conf")).unwrap_or_default();
    assert!(
        journald.contains("Storage=persistent") && journald.contains("SystemMaxUse="),
        "{journald}"
    );
    assert!(root.join("usr/local/libexec/nexus-boot-cause").is_file());
    assert!(
        root.join("etc/systemd/system/multi-user.target.wants/nexus-boot-cause.service")
            .is_symlink()
    );
    assert!(
        std::fs::read_to_string(home.join(".boatignore"))
            .unwrap_or_default()
            .contains(".cache/")
    );

    // What boat was asked.
    let calls = fake.calls();
    let create = calls.iter().find(|c| c.method == "POST" && c.path == "/sandboxes");
    assert_eq!(create.map(|c| c.body["noEnv"].clone()), Some(json!(true)));
    assert_eq!(create.map(|c| c.body["type"].clone()), Some(json!("small")));
    let saved = names(&fake).await;
    assert_eq!(saved.len(), 4, "the alias and the newest three: {saved:?}");
    assert_eq!(saved[0], "nexus-cloud");
    for (name, n) in saved[1..].iter().zip(2..) {
        let hash = name.rsplit('-').next().unwrap_or("");
        assert!(
            name.starts_with(&format!("nexus-cloud-0-1-0-internal-{n}-")) && hash.len() == 8,
            "{name}"
        );
    }
    let ids = builders(&fake);
    assert_eq!(ids.len(), 4, "one builder per run, each deleted");
    assert!(ids.iter().all(|id| fake.state(id).is_none()));

    // A new machine can start from the alias; an unknown image is boat's 404.
    let create = |from: &'static str| {
        call(
            &fake,
            "POST",
            "/sandboxes",
            Some(json!({ "name": "person", "from": from, "noEnv": true })),
        )
    };
    assert_eq!(create("nexus-cloud").await.0, 202);
    assert_eq!(create("nexus-cloud-nope").await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_on_the_builder_stops_the_build_saves_nothing_and_still_deletes_it() {
    // Each is a way a credential could get into the image: a file that only a sign-in or a started host writes, or a
    // token inside a file of the agents' folders.
    let cases = [
        (".config/gh/hosts.yml", "github.com: {}\n"),
        (".codex/auth.json", "{}\n"),
        (".claude/.credentials.json", "{}\n"),
        (".local/share/opencode/auth.json", "{}\n"),
        (".nexus/host/agent.env", "CLAUDE_CODE_OAUTH_TOKEN=x\n"),
        (".nexus/host/token", "t\n"),
        (".claude/notes.txt", "key sk-ant-test\n"),
        (".codex/config.toml", "token = \"sk-ant-test\"\n"),
        (".nexus/notes.txt", "key sk-ant-test\n"),
        (".nexus/factory/config.json", "{}\n"),
    ];
    for (file, content) in cases {
        let dir = Scratch::new("image-secret");
        let (fake, home) = boat(dir.path()).await;
        let host = host_file(dir.path());
        let planted = home.join(file);
        std::fs::create_dir_all(planted.parent().unwrap_or(&home)).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&planted, content).unwrap_or_else(|e| panic!("{e}"));

        let output = build(&fake, &host, "0.1.0-internal.9").await;
        assert!(!output.status.success(), "{file}: the build went on");
        assert!(
            text(&output).contains("secret or state found"),
            "{file}: {}",
            text(&output)
        );
        assert!(names(&fake).await.is_empty(), "{file}: no snapshot saved");
        let ids = builders(&fake);
        assert_eq!(ids.len(), 1, "{file}");
        assert!(fake.state(&ids[0]).is_none(), "{file}: the builder is gone");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binary_that_names_the_token_prefix_is_not_a_secret() {
    // nexus-host and the Nexus CLI hold the text `sk-ant-oat` in their own strings (a hint and a schema pattern). The
    // check reads text files only, so the image still saves (the 2026-11-30 nightly failed here).
    let dir = Scratch::new("image-binary");
    let (fake, home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let binary = home.join(".nexus/lib/strings.bin");
    std::fs::create_dir_all(binary.parent().unwrap_or(&home)).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&binary, b"\x7fELF\0\0prints (it starts with sk-ant-oat).\0").unwrap_or_else(|e| panic!("{e}"));

    let output = build(&fake, &host, "0.1.0-internal.1").await;
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(names(&fake).await.len(), 2, "the alias and one version");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_internal_build_of_the_same_release_does_not_rebuild_the_image() {
    let dir = Scratch::new("image-release");
    let (fake, _home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let release = [("IMAGE_HOST_VERSION", "0.1.0")];
    let first = build_with(&fake, &host, "0.1.0-internal.1", &release).await;
    assert!(first.status.success(), "{}", text(&first));
    let second = build_with(&fake, &host, "0.1.0-internal.2", &release).await;
    assert!(
        second.status.success() && text(&second).contains("unchanged"),
        "{}",
        text(&second)
    );
    let creates = fake
        .calls()
        .iter()
        .filter(|c| c.method == "POST" && c.path == "/sandboxes")
        .count();
    assert_eq!(creates, 1, "no second builder");
}

/// A `curl` first on the script's own PATH that logs its arguments, then runs the real one.
fn logging_curl(dir: &Path) -> (String, PathBuf) {
    let bin = dir.join("script-bin");
    let log = dir.join("curl-args.log");
    script(
        &bin.join("curl"),
        &format!(
            "printf '%s\\n' \"$*\" >> '{}'\nexec /usr/bin/curl \"$@\"",
            log.display()
        ),
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    (path, log)
}

fn sandbox_creates(fake: &FakeBoat) -> usize {
    fake.calls()
        .iter()
        .filter(|c| c.method == "POST" && c.path == "/sandboxes")
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_api_key_and_the_upload_url_never_reach_curls_command_line() {
    let dir = Scratch::new("image-argv");
    let (fake, _home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let (path, log) = logging_curl(dir.path());
    let output = build_with(&fake, &host, "0.1.0-internal.1", &[("PATH", &path)]).await;
    assert!(output.status.success(), "{}", text(&output));
    let argv = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(argv.lines().count() > 5, "curl ran through the logger: {argv}");
    assert!(!argv.contains("boat_fake"), "the key is on a command line: {argv}");
    assert!(
        !argv.contains("/upload/"),
        "the pre-signed URL is on a command line: {argv}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quote_in_a_value_stays_inside_it_on_the_builder() {
    let dir = Scratch::new("image-quote");
    let (fake, home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let url = format!("file://{}", host.display());
    let sha = "0000'; touch \"$HOME/injected\"; '";
    let output = build_with(
        &fake,
        &host,
        "0.1.0-internal.1",
        &[("NEXUS_HOST_URL", &url), ("NEXUS_HOST_SHA256", sha)],
    )
    .await;
    assert!(!output.status.success(), "a wrong checksum must stop the build");
    assert!(text(&output).contains("checksum is"), "{}", text(&output));
    assert!(
        !home.join("injected").exists(),
        "the value ran as a command on the builder"
    );
    assert!(names(&fake).await.is_empty(), "nothing saved");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_without_a_checksum_is_refused_before_any_builder() {
    let dir = Scratch::new("image-nosum");
    let (fake, _home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let url = format!("file://{}", host.display());
    let output = build_with(&fake, &host, "0.1.0-internal.1", &[("NEXUS_HOST_URL", &url)]).await;
    assert!(!output.status.success());
    assert!(
        text(&output).contains("NEXUS_HOST_SHA256 is required"),
        "{}",
        text(&output)
    );
    assert_eq!(sandbox_creates(&fake), 0, "no builder, so no cost");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_boat_base_without_https_is_refused_before_the_key_is_sent() {
    let dir = Scratch::new("image-http");
    let (fake, _home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let output = build_with(
        &fake,
        &host,
        "0.1.0-internal.1",
        &[("BOAT_API_BASE", "http://boat.example.test/api/v1")],
    )
    .await;
    assert!(!output.status.success());
    assert!(text(&output).contains("must be https"), "{}", text(&output));
    assert!(fake.calls().is_empty());
}

/// The packages an `apt-get install` command in `text` names: the words after `install` on its line and the lines it
/// continues with a trailing `\`, without options.
fn apt_packages(text: &str) -> Vec<String> {
    let mut lines = text.lines().skip_while(|line| !line.contains("apt-get install"));
    let mut command = String::new();
    for line in lines.by_ref() {
        let line = line.trim_end();
        command.push_str(line.trim_end_matches('\\'));
        command.push(' ');
        if !line.ends_with('\\') {
            break;
        }
    }
    command
        .split_whitespace()
        .skip_while(|word| *word != "install")
        .skip(1)
        .filter(|word| !word.starts_with('-'))
        .map(str::to_string)
        .collect()
}

#[test]
fn the_image_installs_every_package_ci_builds_the_workspace_with() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    let ci = apt_packages(&read(".github/workflows/crates.yml"));
    let image = apt_packages(&read("crates/nexus-cloud/scripts/cloud-image-install.sh"));
    assert!(ci.contains(&"libgtk-3-dev".to_string()), "read CI's list: {ci:?}");
    let missing: Vec<_> = ci.iter().filter(|package| !image.contains(package)).collect();
    assert!(
        missing.is_empty(),
        "CI builds with these, the image lacks them: {missing:?}"
    );
}

#[test]
fn the_install_refuses_a_download_without_its_checksum_and_a_host_dir_that_is_a_path() {
    let dir = Scratch::new("image-install");
    let install = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/cloud-image-install.sh");
    let run = |more: &[(&str, &str)]| {
        let output = nexus_workbench::process::command("sh")
            .arg(&install)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.path())
            .env("STAGE", "host")
            .env("HOST_DIR", "slug")
            .env("CLAUDE_CODE_VERSION", "1")
            .env("CODEX_VERSION", "1")
            .env("OPENCODE_VERSION", "1")
            .env("PLAYWRIGHT_MCP", "@playwright/mcp@1")
            .env("UV_VERSION", "1")
            .envs(more.iter().copied())
            .output()
            .unwrap_or_else(|e| panic!("{e}"));
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (ok, err) = run(&[("HOST_URL", "file:///nonexistent")]);
    assert!(!ok && err.contains("HOST_SHA256 is required"), "{err}");
    for bad in ["../escape", "a/b", ".hidden"] {
        let (ok, err) = run(&[("HOST_DIR", bad), ("HOST_FILE", "/nonexistent")]);
        assert!(!ok && err.contains("must be one folder name"), "{bad}: {err}");
    }
    assert!(!dir.path().join(".nexus").exists(), "nothing written");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_to_the_hosts_boot_sources_rebuilds_the_image_on_the_same_release() {
    // The boot setup runs on the image's host before any app connects, so the release line alone is not
    // enough. Same boot sources: nothing built. Other boot sources: a new image.
    let dir = Scratch::new("image-boot");
    let (fake, _home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let with_boot = |boot: &'static str| [("IMAGE_HOST_VERSION", "0.1.0"), ("IMAGE_HOST_BOOT", boot)];

    let first = build_with(&fake, &host, "0.1.0-internal.1", &with_boot("aaaa")).await;
    assert!(first.status.success(), "{}", text(&first));
    assert_eq!(sandbox_creates(&fake), 1);

    let same = build_with(&fake, &host, "0.1.0-internal.2", &with_boot("aaaa")).await;
    assert!(
        same.status.success() && text(&same).contains("unchanged"),
        "{}",
        text(&same)
    );
    assert_eq!(sandbox_creates(&fake), 1, "same boot sources: no builder");

    let changed = build_with(&fake, &host, "0.1.0-internal.3", &with_boot("bbbb")).await;
    assert!(
        changed.status.success() && !text(&changed).contains("unchanged"),
        "{}",
        text(&changed)
    );
    assert_eq!(sandbox_creates(&fake), 2, "other boot sources: a new image");

    let again = build_with(&fake, &host, "0.1.0-internal.4", &with_boot("bbbb")).await;
    assert!(
        again.status.success() && text(&again).contains("unchanged"),
        "{}",
        text(&again)
    );
    assert_eq!(sandbox_creates(&fake), 2);
}

/// The inputs hash as cloud-image.sh computes it without boot sources, for these pins.
fn hash_before_boot_sources(host_release: &str, pins: &[(&str, &str)]) -> String {
    let pin = |key: &str| pins.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or("");
    let install = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/cloud-image-install.sh");
    let output = nexus_workbench::process::command("sh")
        .arg("-c")
        .arg(
            r#"printf 'host=%s\nclaude=%s\ncodex=%s\nopencode=%s\nplaywright=%s\nuv=%s\nnexus=%s\ninstall=%s\n' "$1" "$2" "$3" "$4" "$5" "$6" "$7" \
  "$(sha256sum < "$8" | cut -d ' ' -f 1)" | sha256sum | cut -c1-8"#,
        )
        .arg("sh")
        .arg(host_release)
        .arg(pin("CLAUDE_CODE_VERSION"))
        .arg(pin("CODEX_VERSION"))
        .arg(pin("OPENCODE_VERSION"))
        .arg(PLAYWRIGHT_MCP)
        .arg(pin("UV_VERSION"))
        // The script's own default; these tests do not pin the Nexus CLI.
        .arg("0.45.0")
        .arg(&install)
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn snapshot_hashes(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| n.as_str() != "nexus-cloud")
        .filter_map(|n| n.rsplit('-').next().map(str::to_string))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_boot_sources_the_hash_is_the_one_before_them() {
    // A run by hand, or an older caller, sets no IMAGE_HOST_BOOT: the hash must be the very one it was, so an image
    // built without boot sources still reads as unchanged. An empty value is the same as none.
    let pins = [
        ("IMAGE_HOST_VERSION", "0.1.0"),
        ("CLAUDE_CODE_VERSION", "2.1.300"),
        ("CODEX_VERSION", "0.160.0"),
        ("OPENCODE_VERSION", "2.0.0"),
        ("UV_VERSION", "0.13.0"),
    ];
    let expected = hash_before_boot_sources("0.1.0", &pins);
    assert_eq!(expected.len(), 8, "{expected}");

    let dir = Scratch::new("image-noboot");
    let (fake, _home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let first = build_with(&fake, &host, "0.1.0-internal.1", &pins).await;
    assert!(first.status.success(), "{}", text(&first));
    assert_eq!(snapshot_hashes(&names(&fake).await), vec![expected.clone()]);

    let mut empty = pins.to_vec();
    empty.push(("IMAGE_HOST_BOOT", ""));
    let again = build_with(&fake, &host, "0.1.0-internal.2", &empty).await;
    assert!(
        again.status.success() && text(&again).contains("unchanged"),
        "{}",
        text(&again)
    );
    assert_eq!(sandbox_creates(&fake), 1);

    // The first run that passes the boot sources makes a new image once (the first scheduled build that passes them).
    let mut boot = pins.to_vec();
    boot.push(("IMAGE_HOST_BOOT", "aaaa"));
    let with = build_with(&fake, &host, "0.1.0-internal.3", &boot).await;
    assert!(
        with.status.success() && !text(&with).contains("unchanged"),
        "{}",
        text(&with)
    );
    assert_eq!(sandbox_creates(&fake), 2);
}

fn boot_hash_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/cloud-image-boot-hash.sh")
}

/// git in `repo`, with no user or system config.
fn git(repo: &Path, args: &[&str]) {
    let done = nexus_workbench::process::command("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

fn commit_files(repo: &Path, files: &[(&str, &str)]) {
    for (path, body) in files {
        let target = repo.join(path);
        std::fs::create_dir_all(target.parent().unwrap_or(repo)).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&target, body).unwrap_or_else(|e| panic!("{e}"));
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
}

/// The boot hash of `root` with the list `list`: Ok(hash) or Err(stderr).
fn boot_hash(root: &Path, list: &Path) -> Result<String, String> {
    let output = nexus_workbench::process::command("sh")
        .arg(boot_hash_script())
        .arg(root)
        .arg(list)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() {
        Ok(out)
    } else {
        assert!(out.is_empty(), "a failure prints no hash: {out}");
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

#[test]
fn the_boot_hash_follows_the_committed_boot_sources_and_nothing_else() {
    let dir = Scratch::new("image-boot-hash");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("{e}"));
    git(&repo, &["init", "-q", "-b", "main"]);
    let list = dir.path().join("boot-sources");
    std::fs::write(
        &list,
        "# the boot path\n\ncrates/host/src/cloud.rs\ncrates/workbench/src/setup_user.rs\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    commit_files(
        &repo,
        &[
            ("crates/host/src/cloud.rs", "fn boot() {}\n"),
            ("crates/workbench/src/setup_user.rs", "fn user() {}\n"),
            ("crates/workbench/src/api.rs", "fn api() {}\n"),
        ],
    );
    let first = boot_hash(&repo, &list).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(first.len(), 64, "{first}");
    assert!(first.chars().all(|c| c.is_ascii_hexdigit()), "{first}");

    // A file outside the list: the same hash, so the scheduled build makes nothing.
    commit_files(&repo, &[("crates/workbench/src/api.rs", "fn api() { 1; }\n")]);
    assert_eq!(boot_hash(&repo, &list).as_deref(), Ok(first.as_str()));

    // A listed file: another hash.
    commit_files(
        &repo,
        &[(
            "crates/workbench/src/setup_user.rs",
            "fn user() { run_as_its_own(); }\n",
        )],
    );
    let second = boot_hash(&repo, &list).unwrap_or_else(|e| panic!("{e}"));
    assert_ne!(second, first);

    // Only what is committed counts: the host is built from the commit, not from a working copy.
    std::fs::write(repo.join("crates/host/src/cloud.rs"), "fn boot() { edited(); }\n")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(boot_hash(&repo, &list).as_deref(), Ok(second.as_str()));
    git(&repo, &["checkout", "-q", "--", "."]);

    // A listed file that moved, a listed folder or an empty list fails, never a hash that silently drops it.
    git(&repo, &["mv", "crates/host/src/cloud.rs", "crates/host/src/machine.rs"]);
    git(&repo, &["commit", "-q", "-m", "move"]);
    let moved = boot_hash(&repo, &list).err().unwrap_or_default();
    assert!(
        moved.contains("crates/host/src/cloud.rs is not a file at HEAD"),
        "{moved}"
    );
    std::fs::write(&list, "crates/host/src\n").unwrap_or_else(|e| panic!("{e}"));
    assert!(boot_hash(&repo, &list).is_err(), "a folder is not a source file");
    std::fs::write(&list, "# nothing\n").unwrap_or_else(|e| panic!("{e}"));
    let empty = boot_hash(&repo, &list).err().unwrap_or_default();
    assert!(empty.contains("names no path"), "{empty}");
}

#[test]
fn every_listed_boot_source_is_a_file_here() {
    // The real list, against this tree: a move shows up here in the pull request, not in the scheduled image
    // build.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let list = std::fs::read_to_string(manifest.join("scripts/cloud-image-boot-sources")).unwrap_or_default();
    let paths: Vec<&str> = list
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    assert!(paths.len() >= 4, "{paths:?}");
    for path in &paths {
        assert!(
            root.join(path).is_file(),
            "{path} is listed but not a file under the repository root"
        );
    }
    for boot in [
        "crates/nexus-host/src/cloud.rs",
        "crates/nexus-workbench/src/cloud_setup.rs",
        "crates/nexus-workbench/src/clone.rs",
        "crates/nexus-workbench/src/setup_user.rs",
    ] {
        assert!(paths.contains(&boot), "{boot} runs at boot and must be listed");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_built_when_no_input_changed_unless_forced() {
    let dir = Scratch::new("image-skip");
    let (fake, _home) = boat(dir.path()).await;
    let host = host_file(dir.path());
    let creates = |fake: &FakeBoat| {
        fake.calls()
            .iter()
            .filter(|c| c.method == "POST" && c.path == "/sandboxes")
            .count()
    };
    let first = build(&fake, &host, "0.1.0-internal.1").await;
    assert!(first.status.success(), "{}", text(&first));
    assert_eq!(creates(&fake), 1);

    // Same inputs: boat is only read.
    let before = fake.calls().len();
    let again = build(&fake, &host, "0.1.0-internal.1").await;
    assert!(
        again.status.success() && text(&again).contains("unchanged"),
        "{}",
        text(&again)
    );
    assert_eq!(creates(&fake), 1, "no builder, so no cost");
    assert!(fake.calls()[before..].iter().all(|c| c.method == "GET"), "only reads");

    // A new host release is a changed input; so is a new Claude Code; FORCE builds anyway.
    let next = build(&fake, &host, "0.2.0").await;
    assert!(next.status.success(), "{}", text(&next));
    assert_eq!(creates(&fake), 2);
    let claude = build_with(&fake, &host, "0.2.0", &[("CLAUDE_CODE_VERSION", "2.1.400")]).await;
    assert!(
        claude.status.success() && !text(&claude).contains("unchanged"),
        "{}",
        text(&claude)
    );
    assert_eq!(creates(&fake), 3);
    let forced = build_with(
        &fake,
        &host,
        "0.2.0",
        &[("CLAUDE_CODE_VERSION", "2.1.400"), ("FORCE", "1")],
    )
    .await;
    assert!(forced.status.success(), "{}", text(&forced));
    assert_eq!(creates(&fake), 4);
}

/// The finish stage, run alone into `dir`'s `root`: the boot script it writes.
fn boot_cause_script(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    script(&bin.join("sudo"), "[ \"$1\" = -n ] && shift; exec \"$@\"");
    let install = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/cloud-image-install.sh");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{e}"));
    let output = nexus_workbench::process::command("sh")
        .arg(&install)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HOME", &home)
        .env("SYSTEM_ROOT", dir.join("root"))
        .env("STAGE", "finish")
        .env("HOST_DIR", "slug")
        .env("CLAUDE_CODE_VERSION", "1")
        .env("CODEX_VERSION", "1")
        .env("OPENCODE_VERSION", "1")
        .env("PLAYWRIGHT_MCP", "@playwright/mcp@1")
        .env("UV_VERSION", "1")
        .env("NEXUS_CLI_VERSION", "1")
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    let made = dir.join("root/usr/local/libexec/nexus-boot-cause");
    assert!(made.is_file(), "{}", text(&output));
    made
}

/// What the boot script says when the previous boot's journal is `journal`.
fn boot_cause(dir: &Path, cause: &Path, journal: &str) -> String {
    let bin = dir.join("bin");
    std::fs::write(dir.join("journal"), journal).unwrap_or_else(|e| panic!("{e}"));
    let j = dir.join("journal");
    script(
        &bin.join("journalctl"),
        &format!(
            "case \"$*\" in *--list-boots*) printf ' -1 aaa first last\\n  0 bbb first last\\n' ;; *'-b aaa'*) cat '{}' ;; esac",
            j.display()
        ),
    );
    script(
        &bin.join("df"),
        "printf 'Filesystem 1024-blocks Used Available Capacity Mounted\\n/dev/vda1 100 100 0 100%% /\\n'",
    );
    let output = nexus_workbench::process::command("sh")
        .arg(cause)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(output.status.success(), "{}", text(&output));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn the_boot_script_says_how_the_previous_boot_ended() {
    let dir = Scratch::new("image-boot-cause");
    let cause = boot_cause_script(dir.path());
    let said = |journal: &str| boot_cause(dir.path(), &cause, journal);
    assert!(said("Reached target reboot.target - System Reboot.\n").contains("ended with a clean reboot"));
    let stop = said("Reached target poweroff.target - System Power Off.\n");
    assert!(stop.contains("a clean power-off (a machine stop)"), "{stop}");
    assert!(!stop.contains("oom:") && !stop.contains("disk was full"), "{stop}");
    let crash = said(
        "kernel: cc1plus invoked oom-killer: gfp_mask=0x140cca\n\
         kernel: Out of memory: Killed process 4242 (cc1plus)\n\
         a [memory-cage] line that names OOM but kills nothing\n\
         write: No space left on device\n\
         write: No space left on device\n",
    );
    assert!(crash.contains("no clean shutdown"), "{crash}");
    assert!(
        crash.contains("oom: kernel: Out of memory: Killed process 4242"),
        "{crash}"
    );
    assert_eq!(crash.matches("oom: ").count(), 2, "{crash}");
    assert!(crash.contains("the disk was full: 2 lines"), "{crash}");
    assert!(crash.contains("disk now: 100% used, 0 KiB free"), "{crash}");
}
