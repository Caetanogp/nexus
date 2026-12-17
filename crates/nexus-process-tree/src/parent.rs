//! A process's parent, so a caller can walk a process's ancestors.

/// The parent of `pid`. None when the process is gone, on a platform without a reader (Windows), or for a process
/// with no parent (pid 0).
pub fn parent(pid: u32) -> Option<u32> {
    parent_of(pid).filter(|parent| *parent != 0)
}

#[cfg(target_os = "linux")]
fn parent_of(pid: u32) -> Option<u32> {
    parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The parent in a `/proc/<pid>/stat` line: field 4. The name (field 2) is in parentheses and can hold spaces and
/// parentheses, so the fields are counted from the last `)`.
#[cfg(any(test, target_os = "linux"))]
fn parse_stat(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    crate::macos::bsd_info(pid).map(|info| info.pbi_ppid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn parent_of(_pid: u32) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_parent_after_a_name_with_parentheses() {
        let stat = "42 (a (b) c) S 7 42 42 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 98765 1000 10";
        assert_eq!(parse_stat(stat), Some(7));
        assert_eq!(parse_stat("42 (sh) S"), None);
        assert_eq!(parse_stat("no name"), None);
    }

    /// A child's parent is this process.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_child_names_this_process_as_its_parent() {
        // A test stand-in, never shipped: it needs no console rule.
        #[allow(clippy::disallowed_methods)]
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .unwrap_or_else(|e| panic!("sleep: {e}"));
        let found = parent(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(found, Some(std::process::id()));
    }
}
