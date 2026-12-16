//! The processes whose environment carries a variable, on each platform.

/// The processes of this user whose environment sets `var` to a value `wanted` accepts. Never this process. Processes
/// of other users, and processes that ended while being read, are left out. Empty on a platform without a reader.
pub fn with_env(var: &str, wanted: impl Fn(&str) -> bool) -> Vec<u32> {
    let own = std::process::id();
    pids()
        .into_iter()
        .filter(|pid| *pid != own)
        .filter(|pid| environ(*pid).is_some_and(|environ| value_of(&environ, var).is_some_and(|value| wanted(&value))))
        .collect()
}

/// Whether `pid` still runs with `var=value` in its environment: checked again right before a signal, so a pid the
/// system gave to another process since [`with_env`] is never signalled.
pub fn has_env(pid: u32, var: &str, value: &str) -> bool {
    env_value(pid, var).as_deref() == Some(value)
}

/// The value of `var` in the environment `pid` started with. None when it is not set, or the process is gone or
/// belongs to another user.
pub fn env_value(pid: u32, var: &str) -> Option<String> {
    environ(pid).and_then(|environ| value_of(&environ, var))
}

/// The value of `var` in a block of `NAME=value` entries, each ended by a NUL.
pub(crate) fn value_of(environ: &[u8], var: &str) -> Option<String> {
    environ
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(var.as_bytes())?.strip_prefix(b"="))
        .map(|value| String::from_utf8_lossy(value).into_owned())
}

#[cfg(target_os = "linux")]
fn pids() -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

#[cfg(target_os = "linux")]
fn environ(pid: u32) -> Option<Vec<u8>> {
    std::fs::read(format!("/proc/{pid}/environ")).ok()
}

#[cfg(target_os = "macos")]
fn pids() -> Vec<u32> {
    crate::macos::pids()
}

#[cfg(target_os = "macos")]
fn environ(pid: u32) -> Option<Vec<u8>> {
    crate::macos::environ(pid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn pids() -> Vec<u32> {
    Vec::new()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn environ(_pid: u32) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_found_by_its_whole_name_only() {
        let environ = b"NEXUS_RUNNER=x\0NEXUS_RUN=a.1\0HOME=/h\0";
        assert_eq!(value_of(environ, "NEXUS_RUN").as_deref(), Some("a.1"));
        assert_eq!(value_of(environ, "NEXUS_RUNNER").as_deref(), Some("x"));
        assert_eq!(value_of(environ, "NEXUS"), None);
        assert_eq!(value_of(b"", "NEXUS_RUN"), None);
        assert_eq!(value_of(b"NEXUS_RUN=\0", "NEXUS_RUN").as_deref(), Some(""));
    }

    /// A child started with a mark is found by it, and this process never is.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn finds_a_child_by_its_mark_and_never_itself() {
        let mark = format!("test-{}-{:?}", std::process::id(), std::time::SystemTime::now());
        // A test stand-in, never shipped: it needs no console rule.
        #[allow(clippy::disallowed_methods)]
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .env("NEXUS_PROCESS_TREE_TEST", &mark)
            .spawn()
            .unwrap_or_else(|e| panic!("sleep: {e}"));
        let found = with_env("NEXUS_PROCESS_TREE_TEST", |value| value == mark);
        let marked = has_env(child.id(), "NEXUS_PROCESS_TREE_TEST", &mark);
        let other = has_env(child.id(), "NEXUS_PROCESS_TREE_TEST", "another");
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(found, vec![child.id()]);
        assert!(marked);
        assert!(!other);
    }
}
