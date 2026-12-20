//! Watched commands that Nexus closed on. Closing stops every command, and a restart restores none, so no exit notice
//! would ever come. Closing marks each watched command (`Info::nexus_closed`); the next start ends it `interrupted`
//! (`Store::terminal_recover`), and its session hears that it ended with Nexus. A subsession's agent is started with
//! the notice, so its parent is not left waiting. Any other session gets it with its next message, and its transcript
//! says so at once.

use super::super::{Execution, Info, Terminals};
use super::notice_name;
use crate::Workbench;
use nexus_task::SpawnBoxed;

/// A watched command Nexus closed on, found at startup.
pub(crate) struct Restarted {
    pub(crate) scope: String,
    pub(crate) thread: String,
    pub(crate) info: Info,
}

/// What the session is told about a watched command Nexus closed on.
pub(crate) fn restart_notice(info: &Info) -> String {
    let command = match notice_name(&info.for_agent().name).as_str() {
        "" => info.id.clone(),
        name => format!("\"{name}\" ({})", info.id),
    };
    let retry = if info.user_handoff {
        "If you still need its result, ask the person to run it again with terminal_request_user."
    } else {
        "Run it again if you still need its result."
    };
    format!(
        "The watched command {command} ended when Nexus restarted, so no exit notice came and its output is gone. {retry}"
    )
}

/// What a subsession is asked after it hears of a restart: its parent waits on its result.
const REPORT_IT: &str = "Then tell your parent session what happened, with report_to_parent or your final answer.";

impl Execution {
    /// Nexus closes while this command may run: a watched one sends no notice now, and is marked for the next start.
    pub(in crate::terminal) fn nexus_closing(&self) {
        let mut state = self.state();
        if state.watch.requested && !state.watch.done && state.info.runs() && !state.keep_running {
            state.watch.cancel();
            state.info.nexus_closed = true;
            self.persist_result(&state, "nexusClosed");
        }
    }
}

impl Terminals {
    /// The watched commands Nexus closed on, taken once.
    pub(crate) fn take_restarted(&self) -> Vec<Restarted> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|p| p.into_inner()).restarted)
    }

    pub(crate) fn owe_notice(&self, thread: &str, text: String) {
        let mut registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        registry.owed_notices.entry(thread.into()).or_default().push(text);
    }

    /// The restart notices session `thread` is owed, taken: said to its agent before its next message.
    pub(crate) fn take_owed_notices(&self, thread: &str) -> Option<String> {
        let mut registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        registry.owed_notices.remove(thread).map(|texts| texts.join("\n"))
    }
}

impl Workbench {
    /// At startup, once sessions are recovered: tells each session whose watched command Nexus closed on.
    pub(crate) fn tell_restarted_watches(&self) {
        let mut by_thread: Vec<(String, Vec<String>)> = Vec::new();
        for restarted in self.inner.terminals.take_restarted() {
            if restarted.scope != self.config().scope {
                continue;
            }
            let text = restart_notice(&restarted.info);
            match by_thread.iter_mut().find(|(thread, _)| *thread == restarted.thread) {
                Some((_, texts)) => texts.push(text),
                None => by_thread.push((restarted.thread, vec![text])),
            }
        }
        for (thread, texts) in by_thread {
            let Ok(Some(record)) = self.reader().thread(&thread) else {
                continue;
            };
            if record.summary.dormant() || !self.in_scope(&record.scope) {
                continue;
            }
            let text = texts.join("\n");
            let wakes = record.summary.parent_thread_id.is_some() && crate::linked::Halt::of(&record).is_none();
            match tokio::runtime::Handle::try_current() {
                Ok(runtime) if wakes => {
                    let this = self.clone();
                    runtime.spawn_boxed(async move { this.wake_restarted(&thread, text).await });
                }
                _ => self.owe_restart_notice(&thread, text),
            }
        }
    }

    /// Starts the subsession's agent with the notice, as a turn of its own. The transcript shows the notice, never a
    /// message in the person's name. When it cannot start, it is owed.
    async fn wake_restarted(&self, thread: &str, text: String) {
        let said = format!("{text}\n{REPORT_IT}");
        let context = crate::SendContext {
            by_nexus: Some(crate::ByNexus::Notice(Box::new(crate::event::WbEvent::notice(
                text.clone(),
            )))),
            ..crate::SendContext::default()
        };
        let sent = self.send_with(thread, &said, vec![], None, false, context).await;
        if let Err(error) = sent {
            eprintln!("nexus-workbench: {thread}: the restart notice could not start the agent: {error}");
            self.owe_restart_notice(thread, text);
        }
    }

    /// The transcript says it now; the agent hears it with the session's next message.
    fn owe_restart_notice(&self, thread: &str, text: String) {
        self.note_watch(thread, crate::event::WbEvent::notice(text.clone()));
        self.inner.terminals.owe_notice(thread, text);
    }
}
