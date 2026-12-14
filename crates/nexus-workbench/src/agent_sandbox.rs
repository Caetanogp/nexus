//! The hook an app uses to start a session's agent inside a sandbox of its own: [`install`] gives a function that
//! turns the agent's [`Spawn`] into the command that runs it sandboxed. The workbench calls it only for the agent's
//! own start, after every probe of the program (version, login, plan) ran on the plain [`Spawn`]. Without one,
//! agents start as before.

use std::sync::OnceLock;

use crate::event::SessionAgent;
use crate::process::Spawn;

/// The sandboxed command for an agent's [`Spawn`], or `None` to start it as it is.
pub type Wrap = fn(&Spawn, SessionAgent) -> Option<Spawn>;

static WRAP: OnceLock<Wrap> = OnceLock::new();

/// Sets the hook for this process. Only the first call counts.
pub fn install(wrap: Wrap) {
    let _ = WRAP.set(wrap);
}

/// The command that starts `spawn` for `agent`: the hook's, or `spawn` itself.
pub(crate) fn wrapped(spawn: &Spawn, agent: SessionAgent) -> std::borrow::Cow<'_, Spawn> {
    match WRAP.get().and_then(|wrap| wrap(spawn, agent)) {
        Some(sandboxed) => std::borrow::Cow::Owned(sandboxed),
        None => std::borrow::Cow::Borrowed(spawn),
    }
}
