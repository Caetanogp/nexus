//! When a process started, as a number that never repeats for one pid while the system runs: a pid and its start time
//! name one process, and a pid the system gave to another process has another start time.

/// The start time of `pid`: clock ticks since boot on Linux (`/proc/<pid>/stat`, field 22), microseconds since the
/// epoch on macOS. None when the process is gone, when it is a zombie, or on another platform.
pub fn start_time(pid: u32) -> Option<u64> {
    start_time_of(pid)
}

#[cfg(target_os = "linux")]
fn start_time_of(pid: u32) -> Option<u64> {
    parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// The start time in a `/proc/<pid>/stat` line, unless the process is a zombie. The name (field 2) is in parentheses
/// and can hold spaces and parentheses, so the fields are counted from the last `)`: the state is field 3, the start
/// time field 22.
#[cfg(any(test, target_os = "linux"))]
fn parse_stat(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace();
    if fields.next()? == "Z" {
        return None;
    }
    fields.nth(22 - 4)?.parse().ok()
}

#[cfg(target_os = "macos")]
fn start_time_of(pid: u32) -> Option<u64> {
    crate::macos::start_time(pid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn start_time_of(_pid: u32) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_start_time_after_a_name_with_parentheses() {
        let stat = "42 (a (b) c) S 1 42 42 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 98765 1000 10 18446744073709551615";
        assert_eq!(parse_stat(stat), Some(98765));
        let zombie = "42 (sh) Z 1 42 42 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 98765 0 0";
        assert_eq!(parse_stat(zombie), None);
        assert_eq!(parse_stat("42 (sh) S 1"), None);
    }

    /// This process has one start time for its whole life, and a process that ended has none.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_running_process_has_a_steady_start_time_and_an_ended_one_has_none() {
        let own = std::process::id();
        let first = start_time(own);
        assert!(first.is_some());
        assert_eq!(start_time(own), first);
        // A test stand-in, never shipped: it needs no console rule.
        #[allow(clippy::disallowed_methods)]
        let mut child = std::process::Command::new("true")
            .spawn()
            .unwrap_or_else(|e| panic!("true: {e}"));
        let pid = child.id();
        let _ = child.wait();
        assert_eq!(start_time(pid), None);
    }
}
