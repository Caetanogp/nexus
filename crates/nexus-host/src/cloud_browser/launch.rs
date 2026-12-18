//! Starting the machine's headless Chromium for one session. The image already has two: Chrome, which the Playwright
//! server in `mcp.json` uses, and Playwright's Chromium under `~/.nexus/browsers/`. No browser is downloaded.
//!
//! The browser runs as the host's own user, never as root, with its sandbox on. Its profile is a new, empty folder that
//! goes with it: no cookies of the person's are in it. Its DevTools port is on loopback, at a port the browser picks,
//! which it writes to `DevToolsActivePort` in the profile.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;

/// The variable that names the browser's program, over the search.
pub(crate) const PROGRAM_VAR: &str = "NEXUS_BROWSER";
/// Programs on `PATH`, in order.
const ON_PATH: [&str; 4] = ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"];
/// The viewport an agent's screenshot shows.
pub(crate) const WIDTH: u32 = 1280;
pub(crate) const HEIGHT: u32 = 800;
/// How long the browser has to write its port.
const START_WAIT: Duration = Duration::from_secs(15);

/// A started browser: its DevTools address, and its process when the host started one.
pub(crate) struct Launched {
    pub url: String,
    pub process: Option<tokio::process::Child>,
}

/// Starts a browser with its profile in a folder (tests start none).
pub(crate) trait Launch: Send + Sync {
    fn launch(&self, profile: PathBuf) -> BoxFuture<'static, Result<Launched, String>>;
}

/// The real one: the machine's Chromium.
pub(crate) struct Chromium;

impl Launch for Chromium {
    fn launch(&self, profile: PathBuf) -> BoxFuture<'static, Result<Launched, String>> {
        Box::pin(async move {
            // Cloud machines run Linux; Windows has no root to refuse.
            #[cfg(unix)]
            if nix::unistd::geteuid().is_root() {
                return Err("The machine's browser does not run as root.".into());
            }
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
            let program = program(
                std::env::var_os(PROGRAM_VAR).map(PathBuf::from),
                std::env::var_os("PATH").unwrap_or_default(),
                &home,
            )
            .ok_or(NO_BROWSER)?;
            let mut command = nexus_workbench::process::async_command(&program);
            command
                .args(arguments(&profile))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);
            let mut process = command
                .spawn()
                .map_err(|error| format!("The machine's browser did not start: {error}"))?;
            let started = Instant::now();
            loop {
                if let Some(url) = std::fs::read_to_string(profile.join("DevToolsActivePort"))
                    .ok()
                    .and_then(|text| active_port(&text))
                {
                    return Ok(Launched {
                        url,
                        process: Some(process),
                    });
                }
                if let Ok(Some(status)) = process.try_wait() {
                    return Err(format!("The machine's browser stopped at start ({status})."));
                }
                if started.elapsed() > START_WAIT {
                    let _ = process.kill().await;
                    return Err("The machine's browser did not start in time.".into());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
    }
}

pub(crate) const NO_BROWSER: &str = "This cloud machine has no Chrome or Chromium for the browser tools.";

/// The browser's flags: headless, the profile, a loopback DevTools port the browser picks, and a fixed viewport.
pub(crate) fn arguments(profile: &Path) -> Vec<String> {
    vec![
        "--headless=new".into(),
        format!("--user-data-dir={}", profile.display()),
        "--remote-debugging-address=127.0.0.1".into(),
        "--remote-debugging-port=0".into(),
        format!("--window-size={WIDTH},{HEIGHT}"),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-background-networking".into(),
        "--disable-sync".into(),
        "--disable-dev-shm-usage".into(),
        "about:blank".into(),
    ]
}

/// The program to start: `named` (the variable's) when it is a file, else the first of [`ON_PATH`] on `path`, else
/// Playwright's Chromium under `home`'s `.nexus/browsers/` (the newest).
pub(crate) fn program(named: Option<PathBuf>, path: std::ffi::OsString, home: &Path) -> Option<PathBuf> {
    if let Some(named) = named.filter(|named| named.is_file()) {
        return Some(named);
    }
    for name in ON_PATH {
        if let Some(found) = std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
        {
            return Some(found);
        }
    }
    let mut builds: Vec<PathBuf> = std::fs::read_dir(home.join(".nexus/browsers"))
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|dir| {
            dir.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("chromium-"))
        })
        .collect();
    builds.sort();
    builds.into_iter().rev().find_map(|build| {
        ["chrome-linux64/chrome", "chrome-linux/chrome"]
            .into_iter()
            .map(|inner| build.join(inner))
            .find(|candidate| candidate.is_file())
    })
}

/// The DevTools address in `DevToolsActivePort`'s text: the port on its first line, the browser's path on its second.
pub(crate) fn active_port(text: &str) -> Option<String> {
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok().filter(|port| *port > 0)?;
    let path = lines.next()?.trim();
    path.starts_with("/devtools/browser/")
        .then(|| format!("ws://127.0.0.1:{port}{path}"))
}
