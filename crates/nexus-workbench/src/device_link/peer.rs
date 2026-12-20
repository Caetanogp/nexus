//! One linked phone on the link host: its messages, routed to this computer's handlers or to the attached run that owns
//! the thread. Every send waits for room in the phone's session: a reply, a `command.state` or a watch's backlog is never
//! dropped, and while the link is down the session holds the sender until the phone resumes or the session ends.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use nexus_link::channel::Accepted;
use nexus_link::message::{Bye, CommandState, Message};
use nexus_link::session::{App, Outbox};
use tokio::task::AbortHandle;

use super::host::Host;

/// How often a link looks whether the host still keeps it.
const LOOK: Duration = Duration::from_secs(5);
/// Every this many looks (a minute), the phone is checked again against the directory and the switch, and its "last
/// seen" kept.
const RECHECK_LOOKS: u32 = 12;

/// A watch's way to the phone: it waits for room in the session, at most [`super::SEND_WAIT`].
pub(super) fn link_send(outbox: Outbox) -> super::watch::Send {
    Arc::new(move |message| {
        let outbox = outbox.clone();
        Box::pin(async move {
            tokio::time::timeout(super::SEND_WAIT, outbox.send(message))
                .await
                .unwrap_or(false)
        })
    })
}

impl Host {
    /// Serves one verified link. A link that resumes a kept session joins it, and that session's own task goes on
    /// serving it: its watches and pending commands survive the drop.
    pub(super) async fn serve_peer(self: Arc<Self>, accepted: Accepted) {
        let Some(state) = self.state() else {
            return accepted.link.close(Bye::SignedOut).await;
        };
        if !state.enabled {
            let reason = if state.switch {
                Bye::Policy
            } else {
                Bye::RemoteControlOff
            };
            return accepted.link.close(reason).await;
        }
        let client = accepted.auth.client.clone();
        if let Some(refused) = self.admits(&state, &accepted.device, client.as_deref()).await {
            return accepted.link.close(refused).await;
        }
        let hello = self.hello(&state);
        let Some(App {
            device,
            mut inbox,
            outbox,
            ..
        }) = self.sessions.attach(accepted, hello)
        else {
            return;
        };
        let peer = self.next_peer();
        self.peers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(peer, outbox.clone());
        state.backend.link_peers(true);
        self.show();
        let wb = self.computer.workbench().clone();
        let identity = state.backend.identity().clone();
        let seen = |wb: &crate::Workbench| {
            if let Err(error) = wb.store().link_phone_seen(&identity, &device, crate::now_ms()) {
                eprintln!("nexus-workbench: device link: a linked phone was not recorded: {error}");
            }
        };
        seen(&wb);
        let mut watches: HashMap<String, AbortHandle> = HashMap::new();
        let mut look = tokio::time::interval_at(tokio::time::Instant::now() + LOOK, LOOK);
        let mut looks: u32 = 0;
        loop {
            let message = tokio::select! {
                message = inbox.recv() => match message {
                    Some(message) => message,
                    None => break,
                },
                _ = look.tick() => {
                    // The host let this phone go: another account, Remote control off, or a session stuck too long.
                    if !self.peers.lock().unwrap_or_else(|p| p.into_inner()).contains_key(&peer) {
                        break;
                    }
                    looks = looks.wrapping_add(1);
                    if looks.is_multiple_of(RECHECK_LOOKS) {
                        seen(&wb);
                        if self.phone_key(&device, None).await.is_none() {
                            // Revoked, or the directory could not be read for too long: the link ends.
                            outbox.close(Bye::Revoked);
                            break;
                        }
                        // Removed here, a lapsed browser grant, or browsers turned off for the organization.
                        if let Some(refused) = self.admits(&state, &device, client.as_deref()).await {
                            outbox.close(refused);
                            break;
                        }
                    }
                    continue;
                }
            };
            self.route(peer, &device, &state, message, &outbox, &mut watches).await;
        }
        for watch in watches.values() {
            watch.abort();
        }
        seen(&wb);
        self.forget(peer);
    }

    fn forget(&self, peer: u64) {
        self.hub.gone(peer);
        let empty = {
            let mut peers = self.peers.lock().unwrap_or_else(|p| p.into_inner());
            peers.remove(&peer);
            peers.is_empty()
        };
        if empty && let Some(state) = self.state() {
            state.backend.link_peers(false);
        }
        self.show();
    }

    /// Answers one message from the phone on link `peer`. A thread this computer does not answer itself
    /// ([`super::host::Computer::owns`]) goes to the attached run that owns it.
    pub(super) async fn route(
        self: &Arc<Self>,
        peer: u64,
        device: &str,
        state: &super::host::State,
        message: Message,
        outbox: &Outbox,
        watches: &mut HashMap<String, AbortHandle>,
    ) {
        let wb = self.computer.workbench().clone();
        let identity = state.backend.identity().clone();
        match message {
            Message::Request { id, request } => {
                let (host, outbox, device) = (self.clone(), outbox.clone(), device.to_string());
                nexus_task::spawn(async move {
                    let reply = host.computer.request(&device, request).await;
                    outbox.send(Message::Reply { id, reply }).await;
                });
            }
            Message::Command(command) => {
                let thread = command.thread_id.clone();
                if self.computer.owns(&identity, &thread).is_none() {
                    if !self
                        .hub
                        .forward(&thread, peer, device, Message::Command(command.clone()))
                        .await
                    {
                        outbox
                            .send(Message::CommandState(CommandState {
                                id: command.id,
                                state: "rejected".into(),
                                reason: Some("unknown_thread".into()),
                            }))
                            .await;
                    }
                    return;
                }
                let (backend, device) = (state.backend.clone(), device.to_string());
                let performer = self.computer.performer();
                let session = outbox.clone();
                let states = super::in_order(move |message| {
                    let session = session.clone();
                    async move { session.send(message).await }
                });
                nexus_task::spawn(async move {
                    let id = command.id.clone();
                    let send = move |state: &str, reason: Option<&str>| {
                        let _ = states.send(Message::CommandState(CommandState {
                            id: id.clone(),
                            state: state.into(),
                            reason: reason.map(String::from),
                        }));
                    };
                    wb.control_direct(backend.as_ref(), &device, command, performer.as_ref(), &send)
                        .await;
                });
            }
            Message::Watch(watch) => {
                let thread = watch.thread_id.clone();
                if let Some(old) = watches.remove(&thread) {
                    old.abort();
                }
                let Some(local) = self.computer.owns(&identity, &thread) else {
                    if !self.hub.forward(&thread, peer, device, Message::Watch(watch)).await {
                        let error =
                            Message::watch_error(&thread, "unknown_thread", "This computer has no such session.");
                        outbox.send(error).await;
                    }
                    return;
                };
                let task = nexus_task::spawn(super::watch::watch(
                    wb.clone(),
                    state.backend.clone(),
                    device.to_string(),
                    local,
                    thread.clone(),
                    watch.after,
                    self.computer.performer(),
                    link_send(outbox.clone()),
                ));
                watches.insert(thread, task.abort_handle());
            }
            Message::Unwatch { thread_id } => match watches.remove(&thread_id) {
                Some(task) => task.abort(),
                None => {
                    let unwatch = Message::Unwatch {
                        thread_id: thread_id.clone(),
                    };
                    let _ = self.hub.forward(&thread_id, peer, device, unwatch).await;
                }
            },
            _ => {}
        }
    }
}
