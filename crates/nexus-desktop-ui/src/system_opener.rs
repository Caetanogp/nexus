//! The operating system's "open this link" command, with its result: `open` on macOS, `xdg-open` on Linux and the
//! BSDs, ShellExecuteW on Windows. GPUI's `open_url` reports nothing back, so a sign-in could not tell whether a
//! browser came up. [`crate::external_link::open_in_browser`] runs this off the main thread, because an opener can
//! block.

#[cfg(not(windows))]
use std::process::Stdio;
#[cfg(not(windows))]
use std::time::{Duration, Instant};

/// How long an opener may run before it counts as having opened the link. `open` and most `xdg-open`s hand the link
/// over and end at once. An `xdg-open` that starts the browser itself runs until the browser quits.
#[cfg(not(windows))]
const SETTLE: Duration = Duration::from_secs(3);

/// Opens `link` with this system's opener. The error is a short reason for the log. It never holds the link.
pub fn open(link: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        opener::open(link).map_err(|error| error.to_string().replace(link, "<link>"))
    }
    #[cfg(target_os = "macos")]
    {
        run("/usr/bin/open", link, SETTLE)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        run("xdg-open", link, SETTLE)
    }
}

/// Runs `program link` and reads its exit status. One still running after `settle` started the browser and waits for
/// it: that counts as opened, and a thread reaps it when it ends. No pipe stays open to it, so a browser that inherits
/// its output never blocks on a full pipe.
#[cfg(not(windows))]
pub(crate) fn run(program: &str, link: &str, settle: Duration) -> Result<(), String> {
    let mut child = nexus_workbench::process::command(program)
        .arg(link)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => format!("{program} is not installed"),
            _ => format!("{program} did not start: {error}"),
        })?;
    let deadline = Instant::now() + settle;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(match status.code() {
                    Some(code) => format!("{program} ended with exit code {code}"),
                    None => format!("{program} was stopped by a signal"),
                });
            }
            Ok(None) if Instant::now() >= deadline => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("{program} could not be read: {error}")),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const LINK: &str = "https://example.test/device?code=ABCD-EFGH";

    #[test]
    fn an_opener_that_succeeds_opened_the_link() {
        assert_eq!(run("true", LINK, Duration::from_secs(5)), Ok(()));
    }

    #[test]
    fn an_opener_that_fails_says_how_without_the_link() {
        let failed = run("false", LINK, Duration::from_secs(5)).unwrap_err();
        assert_eq!(failed, "false ended with exit code 1");
    }

    #[test]
    fn a_missing_opener_says_it_is_not_installed() {
        assert_eq!(
            run("nexus-no-such-opener", LINK, Duration::from_secs(5)),
            Err("nexus-no-such-opener is not installed".into())
        );
    }

    /// An `xdg-open` that runs the browser itself does not end: past the settle time it counts as opened, at once.
    #[test]
    fn an_opener_still_running_after_the_settle_time_opened_the_link() {
        let started = Instant::now();
        assert_eq!(run("sleep", "30", Duration::from_millis(200)), Ok(()));
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }
}
