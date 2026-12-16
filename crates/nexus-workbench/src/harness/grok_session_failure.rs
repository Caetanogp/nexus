use std::path::Path;

use serde_json::Value;

pub(super) fn notice(raw: &Value, session_id: &str, temp_dir: &Path) -> Option<String> {
    is_bind_error(raw, session_id).then(|| format_notice(temp_dir, free_space(temp_dir)))
}

fn is_bind_error(raw: &Value, session_id: &str) -> bool {
    super::mcp::tool_error_message(raw)
        .filter(|message| !message.contains(['\r', '\n']))
        .and_then(|message| message.strip_prefix("workspace session not found: "))
        .and_then(|tail| tail.strip_suffix(" — call bind_local_session() first"))
        == Some(session_id)
}

struct FreeSpace {
    inodes: Option<u128>,
    bytes: u128,
}

#[cfg(unix)]
fn free_space(path: &Path) -> Option<FreeSpace> {
    let stats = nix::sys::statvfs::statvfs(path).ok()?;
    Some(FreeSpace {
        inodes: available_inodes(u128::from(stats.files()), u128::from(stats.files_available())),
        bytes: u128::from(stats.blocks_available())
            * allocation_unit(u128::from(stats.fragment_size()), u128::from(stats.block_size())),
    })
}

#[cfg(any(unix, test))]
fn available_inodes(total: u128, available: u128) -> Option<u128> {
    (total != 0).then_some(available)
}

#[cfg(any(unix, test))]
fn allocation_unit(fragment_size: u128, block_size: u128) -> u128 {
    if fragment_size == 0 { block_size } else { fragment_size }
}

#[cfg(not(unix))]
fn free_space(_path: &Path) -> Option<FreeSpace> {
    None
}

fn format_notice(path: &Path, available: Option<FreeSpace>) -> String {
    let path = path.display();
    let mut text = format!(
        "Grok could not set up its session, so its tools can't run. \
         Check that {path} has free space and inodes, then start the session again."
    );
    if let Some(FreeSpace { inodes, bytes }) = available {
        let space = format_space(bytes);
        text.push_str(&format!("\n{path}: "));
        if let Some(inodes) = inodes {
            text.push_str(&format!("{inodes} inodes free, "));
        }
        text.push_str(&format!("{space} free"));
    }
    text
}

fn format_space(bytes: u128) -> String {
    for (scale, unit) in [
        (1_000_000_000_000, "TB"),
        (1_000_000_000, "GB"),
        (1_000_000, "MB"),
        (1_000, "kB"),
    ] {
        if bytes >= scale {
            return format!("{:.1} {unit}", bytes as f64 / scale as f64);
        }
    }
    format!("{bytes} B")
}

#[cfg(test)]
#[path = "grok_session_failure_tests.rs"]
mod tests;
