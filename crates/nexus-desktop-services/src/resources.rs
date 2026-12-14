//! What the app, its agents and their tools use of this computer (`nexus-resources`).
//!
//! The app writes a sample every 5 s to `resources.jsonl` in this build's data folder, on Linux, unless
//! `NEXUS_RESOURCE_LOG=0`. `nexus-desktop-gpui resources` shows the use now, and `resources --log` reads the log
//! back, for example after the computer froze.

/// Starts the resource log for this process. Call it once, in the app's own process.
pub fn start() {
    if !cfg!(target_os = "linux") || crate::config::resource_log_is_off() {
        return;
    }
    let Some(dir) = crate::paths::own_data_dir() else {
        return;
    };
    if let Err(error) = nexus_resources::recorder::start(dir, std::process::id()) {
        log::warn!("resource log: {error}");
    }
}

/// `nexus-desktop-gpui resources [flags]`: the report. Returns its exit code, or None when this process is not the
/// report. Called first in `main`.
pub fn cli() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("resources") {
        return None;
    }
    let args: Vec<String> = args.collect();
    let dir = crate::paths::own_data_dir();
    Some(nexus_resources::cli::run(&args, dir.as_deref(), &local_time))
}

/// A Unix time in milliseconds as the local date and time.
fn local_time(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| ms.to_string())
}
