//! Putting a session to rest when it goes dormant (archived or settled, `snooze.rs`): its agent stops, and every
//! command it runs stops, so nothing of it runs on. Its wake-up and its background tasks live in the agent's process and
//! end with it. The transcript names what stopped. Once the session is back, its agent hears which commands stopped
//! with its next message, so it can start again the ones it still needs.
//!
//! Its subsessions are not stopped: they finish their work, and their results wait until the session is back.

use nexus_task::SpawnBoxed;
use std::sync::Arc;
use std::time::Duration;

use crate::event::{ThreadSummary, WbEvent};
use crate::{Live, StopReason, Workbench};

impl Workbench {
    /// Stops what session `summary` runs, now that it is dormant. Nothing ran: nothing is said.
    pub(crate) fn put_to_rest(&self, summary: &ThreadSummary) {
        let id = &summary.id;
        let commands = self.inner.terminals.rest_thread(&self.config().scope, id);
        let agent = self.live(id).is_some_and(|live| self.rest_agent(id, live));
        let why = if summary.archived { "archived" } else { "settled" };
        let Some(row) = rest_row(why, agent, &commands) else {
            return;
        };
        if let Err(error) = self.append(id, WbEvent::notice(row)) {
            eprintln!("nexus-workbench: {id}: {error}");
        }
        if let Some(owed) = owed_notice(why, &commands) {
            self.inner.terminals.owe_notice(id, owed);
        }
    }

    /// Stops a dormant session's agent: at once when idle; in a turn, once that turn ends, at most [`TURN_END_WAIT`]
    /// later. The turn finishes what it was saying, such as the answer to its own `archive_session`, and no turn comes
    /// after it: a dormant session takes none (`snooze::dormant_refusal`). True when there was an agent to stop.
    fn rest_agent(&self, id: &str, live: Arc<Live>) -> bool {
        // Stopping needs the runtime (`stop_live`). Called with none, the idle stop takes it within a minute, once its
        // turn ends (`reap_idle`).
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return true;
        };
        if live.state().turns.is_empty() {
            return self.stop_live(&live, StopReason::Stop, None).is_some();
        }
        let this = self.clone();
        let id = id.to_owned();
        runtime.spawn_boxed(async move {
            let until = tokio::time::Instant::now() + TURN_END_WAIT;
            while !live.state().turns.is_empty() && tokio::time::Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if this.is_dormant(&id) {
                this.stop_live(&live, StopReason::Stop, None);
            }
        });
        true
    }
}

/// How long a dormant session's turn may run on before its agent stops anyway: as long as a handoff waits for one.
const TURN_END_WAIT: Duration = Duration::from_secs(120);

/// The transcript's row: what Nexus stopped when the session became `why` (archived or settled). None when nothing ran.
fn rest_row(why: &str, agent: bool, commands: &[String]) -> Option<String> {
    let listed = list(commands);
    let what = match (agent, commands.len()) {
        (false, 0) => return None,
        (true, 0) => "its agent".to_string(),
        (true, 1) => format!("its agent and 1 command: {listed}"),
        (true, n) => format!("its agent and {n} commands: {listed}"),
        (false, 1) => format!("1 command: {listed}"),
        (false, n) => format!("{n} commands: {listed}"),
    };
    Some(format!("This session was {why}, so Nexus stopped {what}."))
}

/// What the agent hears with its next message once the session is back: the commands that stopped. None when none ran.
fn owed_notice(why: &str, commands: &[String]) -> Option<String> {
    (!commands.is_empty()).then(|| {
        format!(
            "While this session was {why}, Nexus stopped these commands: {}. Start again any you still need.",
            list(commands)
        )
    })
}

fn list(commands: &[String]) -> String {
    commands
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn the_row_names_what_stopped_and_nothing_when_nothing_ran() {
        assert_eq!(rest_row("settled", false, &[]), None);
        assert_eq!(
            rest_row("settled", true, &[]).as_deref(),
            Some("This session was settled, so Nexus stopped its agent.")
        );
        assert_eq!(
            rest_row("archived", true, &names(&["pnpm dev"])).as_deref(),
            Some("This session was archived, so Nexus stopped its agent and 1 command: `pnpm dev`.")
        );
        assert_eq!(
            rest_row("settled", false, &names(&["pnpm dev", "cargo watch"])).as_deref(),
            Some("This session was settled, so Nexus stopped 2 commands: `pnpm dev`, `cargo watch`.")
        );
    }

    #[test]
    fn the_agent_is_owed_the_commands_only() {
        assert_eq!(owed_notice("settled", &[]), None);
        assert_eq!(
            owed_notice("archived", &names(&["pnpm dev"])).as_deref(),
            Some(
                "While this session was archived, Nexus stopped these commands: `pnpm dev`. Start again any you still need."
            )
        );
    }
}
