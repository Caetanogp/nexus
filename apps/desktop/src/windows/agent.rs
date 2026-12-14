//! An agent's window commands (`nexus_workbench::app_actions::window`), as the agent's browser calls reach the windows
//! (`side/browser/agent.rs`): the store's owner checks the call, then hands it here through [`run`], on its own
//! thread; the GPUI thread runs it on one window's workspace (`workspace/dispatch.rs`) and answers.
//!
//! - In the app, the runner's host calls [`run`] (`code_run.rs`, `GpuiHost::window`).
//! - In the background service, the service pushes the command to the app (`WINDOW_EVENT`), and the app's service
//!   connection calls [`run`] (`code_run.rs`, `ServiceSink`).
//!
//! The command goes to the window that shows the calling session, else to the window focused last
//! ([`super::agent_target`]). With no window open, none opens: the answer is `ui_unavailable`.

use std::sync::OnceLock;
use std::sync::mpsc;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui_kit::*;
use nexus_workbench::app_actions::{WindowCall, WindowCommand, window};
use nexus_workbench::linked::OrchError;
use serde_json::Value;

use crate::workspace::AgentReply as Reply;

type Answer = Result<Value, OrchError>;

struct Ask {
    call: WindowCall,
    reply: mpsc::Sender<Answer>,
}

static ASKS: OnceLock<UnboundedSender<Ask>> = OnceLock::new();

/// Answer agents' window commands on the GPUI thread from now on.
pub(crate) fn install(cx: &mut App) {
    let (send, mut asks) = unbounded::<Ask>();
    if ASKS.set(send).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(Ask { call, reply }) = asks.next().await {
            cx.update(|cx| answer(call, sender(reply), cx));
        }
    })
    .detach();
}

/// Sends a window's answer back to the waiting caller, once.
fn sender(reply: mpsc::Sender<Answer>) -> Reply {
    Box::new(move |answer| {
        if reply.send(answer).is_err() {
            log::debug!("an agent's window command answered after its caller stopped waiting");
        }
    })
}

/// Runs `call` in a window and waits for its answer, up to the command's wait (`WindowCommand::wait`). Never on the
/// GPUI thread: it waits for it.
pub(crate) fn run(call: WindowCall) -> Answer {
    let wait = call.command.wait();
    let (reply, answer) = mpsc::channel();
    let posted = ASKS
        .get()
        .is_some_and(|asks| asks.unbounded_send(Ask { call, reply }).is_ok());
    if !posted {
        return Err(window::unavailable());
    }
    answer.recv_timeout(wait).unwrap_or_else(|_| Err(window::unavailable()))
}

/// The window's answer to `call`, on the GPUI thread. Most commands answer at once; a project create answers once the
/// project is made (`workspace/agent_project_create.rs`).
fn answer(call: WindowCall, reply: Reply, cx: &mut App) {
    let Some((handle, workspace)) = super::agent_target(&call.caller, cx) else {
        return reply(Err(window::unavailable()));
    };
    // The reply goes into the window's update, which may not run: then the window is gone.
    let slot = std::rc::Rc::new(std::cell::Cell::new(Some(reply)));
    let inside = slot.clone();
    let ran = handle.update(cx, |_, window, cx| {
        let Some(reply) = inside.take() else { return };
        workspace.update(cx, |workspace, cx| match call.command {
            WindowCommand::CreateProject { name, repos, personal } => {
                workspace.agent_create_project(name, repos, personal, reply, window, cx)
            }
            command => reply(workspace.on_window_command(&command, window, cx)),
        })
    });
    if ran.is_err()
        && let Some(reply) = slot.take()
    {
        reply(Err(window::unavailable()));
    }
}
