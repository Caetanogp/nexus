//! A session whose machine the app can't reach says so over its composer, with the seconds to the next try and "Try
//! now" (the web change's line). The machine tries again every 30 s at most, with no cap ([`nexus_remote::retry`]):
//! a cloud machine by itself, a saved server when the open view asks on the working tick
//! (`Workspace::retry_waiting_machine`). The line is `Workspace::render_machine_retry` (`composer.rs`) and the
//! new-session offline blocker (`start_blockers.rs`).

/// What the line says, `left` seconds before the next try.
pub(super) fn retry_line(left: u64) -> String {
    format!("Can't reach the machine. Retrying in {} s", left.max(1))
}

#[cfg(test)]
mod tests {
    #[test]
    fn says_the_seconds_to_the_next_try_never_zero() {
        assert_eq!(super::retry_line(30), "Can't reach the machine. Retrying in 30 s");
        assert_eq!(super::retry_line(0), "Can't reach the machine. Retrying in 1 s");
    }
}
