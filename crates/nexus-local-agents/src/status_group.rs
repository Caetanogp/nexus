use std::process::{Child, Command};

pub(super) fn isolate(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

pub(super) fn kill(mut child: Child) {
    #[cfg(unix)]
    if let Ok(id) = i32::try_from(child.id()) {
        use nix::sys::signal::{Signal, killpg};
        use nix::unistd::Pid;
        let _ = killpg(Pid::from_raw(id), Signal::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    use crate::{Agent, Login, read_check, run_status};

    #[test]
    fn timed_out_status_kills_a_grandchild_after_the_leader_exits() {
        let dir = tempfile::tempdir().expect("test directory");
        let launcher = dir.path().join("opencode");
        let pid_file = dir.path().join("pid");
        crate::output::write_fake_script(&launcher, "#!/bin/sh\n/bin/sleep 20 &\nprintf '%s' \"$!\" > \"$1\"\n");
        let mut command = super::Command::new(launcher);
        command.arg(&pid_file);
        let started = Instant::now();
        let deadline = Agent::Opencode.entry().sign_in.status_timeout;
        let output = run_status(Agent::Opencode, command);
        let elapsed = started.elapsed();
        let pid: i32 = std::fs::read_to_string(pid_file)
            .expect("grandchild PID file")
            .parse()
            .expect("PID");
        let exited = || {
            let stat = super::Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .expect("ps");
            !stat.status.success() || String::from_utf8_lossy(&stat.stdout).trim_start().starts_with('Z')
        };
        let cleanup_deadline = Instant::now() + Duration::from_secs(1);
        while !exited() && Instant::now() < cleanup_deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !exited() {
            let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
            panic!("status check left its grandchild running");
        }
        assert_eq!(read_check(Agent::Opencode, output.as_ref()), (Login::Unknown, None));
        assert!(
            (deadline..deadline + Duration::from_secs(2)).contains(&elapsed),
            "{elapsed:?}"
        );
    }
}
