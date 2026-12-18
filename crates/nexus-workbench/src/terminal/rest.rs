//! A session put to rest (`crate::rest`): every command it runs stops, and a watched one sends no exit notice.

use super::Terminals;

impl Terminals {
    /// Stops every command session `thread` runs in `scope`: `keep_running` ones, the person's own and interactive
    /// shells too, since nothing of a dormant session runs on. A watched one's notice is cancelled first, so its exit
    /// tells no agent. The names of the commands that ran, oldest first, as the agent sees them.
    pub(crate) fn rest_thread(&self, scope: &str, thread: &str) -> Vec<String> {
        let registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let mut stopped: Vec<(i64, String)> = Vec::new();
        for entry in registry
            .entries
            .iter()
            .filter(|entry| entry.scope == scope && entry.thread == thread)
        {
            let info = entry.info().for_agent();
            let shell = info.interactive && matches!(info.status.as_str(), "starting" | "running");
            if !info.runs() && !shell && info.status != "awaitingUser" {
                continue;
            }
            entry.state().watch.cancel();
            entry.stop();
            let name = match super::watch::notice_name(&info.name).as_str() {
                "" => super::watch::notice_name(&info.command),
                name => name.to_string(),
            };
            stopped.push((info.started_at.unwrap_or(info.created_at), name));
        }
        stopped.sort_by_key(|(at, _)| *at);
        stopped.into_iter().map(|(_, name)| name).collect()
    }
}
