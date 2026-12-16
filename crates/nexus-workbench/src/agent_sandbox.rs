//! The hook an app uses to start a session's agent inside a sandbox of its own: [`install`] gives a function that
//! turns the agent's [`Spawn`] into the command that runs it sandboxed. The workbench calls it only for the agent's
//! own start, after every probe of the program (version, login, plan) ran on the plain [`Spawn`]. Without one,
//! agents start as before. A hook error stops the launch.

use std::borrow::Cow;
use std::io;
use std::sync::OnceLock;

use crate::event::SessionAgent;
use crate::process::Spawn;

/// The sandboxed command for an agent and session, or `None` to start the command as it is.
pub type Wrap = fn(&Spawn, SessionAgent, &str) -> io::Result<Option<Spawn>>;

static WRAP: OnceLock<Wrap> = OnceLock::new();

/// Sets the hook for this process. Only the first call counts.
pub fn install(wrap: Wrap) {
    let _ = WRAP.set(wrap);
}

/// The command that starts `spawn` for `agent`: the hook's, or `spawn` itself.
pub(crate) fn wrapped<'a>(spawn: &'a Spawn, agent: SessionAgent, thread: &str) -> io::Result<Cow<'a, Spawn>> {
    let Some(wrap) = WRAP.get() else {
        return Ok(Cow::Borrowed(spawn));
    };
    Ok(wrap(spawn, agent, thread)?.map_or(Cow::Borrowed(spawn), Cow::Owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_hook_receives_the_session_id_and_can_stop_the_launch() {
        const TEST_PROGRAM: &str = "agent-sandbox-hook-test";
        install(|spawn, agent, thread| {
            if spawn.program.as_os_str() != TEST_PROGRAM {
                return Ok(None);
            }
            assert_eq!(agent, SessionAgent::Claude);
            if thread == "blocked-session" {
                return Err(io::Error::other("cannot prepare sandbox"));
            }
            let mut spawn = spawn.clone();
            spawn.args.push(thread.to_string());
            Ok(Some(spawn))
        });
        let spawn = Spawn {
            program: TEST_PROGRAM.into(),
            args: Vec::new(),
            env: Default::default(),
            cwd: std::env::temp_dir(),
        };
        let wrapped_spawn = wrapped(&spawn, SessionAgent::Claude, "session-id").expect("wrapped spawn");
        assert_eq!(wrapped_spawn.args, ["session-id"]);
        let error = wrapped(&spawn, SessionAgent::Claude, "blocked-session").expect_err("blocked launch");
        assert_eq!(error.to_string(), "cannot prepare sandbox");
    }
}
