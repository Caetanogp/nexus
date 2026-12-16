use super::*;

/// An agent that never joined a job has none to end or let go of: a stop falls back to the old way.
#[test]
fn an_agent_with_no_job_has_none_to_end() {
    let pid = u32::MAX - 7;
    assert!(!end(pid));
    assert!(!release(pid));
}

/// Waits up to 5 s for `child` to end.
#[cfg(windows)]
fn ended(child: &mut std::process::Child) -> bool {
    (0..250).any(|_| {
        let done = matches!(child.try_wait(), Ok(Some(_)));
        if !done {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        done
    })
}

/// A long-running command: `ping` waits about a second between its 60 echoes.
#[cfg(windows)]
fn long_running() -> std::process::Child {
    crate::process::command("ping")
        .args(["-n", "60", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("ping: {e}"))
}

#[cfg(windows)]
#[test]
fn ending_a_held_agents_job_ends_the_agent() {
    let mut child = long_running();
    hold(child.id());
    assert!(end(child.id()));
    assert!(ended(&mut child), "the agent outlived its job's end");
    assert!(release(child.id()));
    assert!(!release(child.id()), "a job was let go of twice");
}

#[cfg(windows)]
#[test]
fn letting_go_of_a_job_ends_what_is_still_in_it() {
    let mut child = long_running();
    hold(child.id());
    assert!(release(child.id()));
    assert!(ended(&mut child), "a process outlived its closed job");
}
