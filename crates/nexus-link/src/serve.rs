//! This computer's `serve` socket to the session server: `GET /v1/computers/{computerId}/serve`, upgraded. Gateway
//! holds the person's sessions; the computer streams each session's events up and gets commands and requests down
//! ([`crate::serve_message`]).
//!
//! The dial carries the person's token and the device's proof: `x-nexus-device-id`, `x-nexus-link-issued-at` (by
//! Gateway's clock) and `x-nexus-link-proof`, the device's Ed25519 signature over
//! [`crate::auth::session_server_proof`] with the role `serve`.
//!
//! Gateway pings every 20 s and the computer answers; 45 s without a frame is a lost socket. A lost socket is dialled
//! again with the host connection's waits ([`crate::gateway::Waits`]): 1 s doubled up to 30 s with jitter, and
//! `Retry-After` when Gateway sends one; a 503 (`session_server_unavailable`) waits the same way. An organization with
//! end-to-end encrypted sessions keeps the computer on today's path with 409 `end_to_end_org`: [`State::Refused`],
//! dialled again after the long wait. An open socket that Gateway closes after `bye{end_to_end_org}` is refused the
//! same way. A 403 `remote_control_not_enabled` means Gateway has not recorded the person's
//! yes: the computer records it ([`Computer::consent`]) and dials again once. A close with 1000 (and `bye{replaced}`)
//! means another `serve` socket took this computer: it waits the long wait too, and does not fight it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use futures::{SinkExt, StreamExt};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message as Frame;

use crate::auth;
use crate::dial::{self, DialError, Socket};
use crate::gateway::{QUIET, Target, Waits, after, jitter, rest, valid_segment};
use crate::serve_message::{Down, MAX_FRAME, Up};

/// The 409 an organization with end-to-end encrypted sessions answers.
pub const END_TO_END_ORG: &str = "end_to_end_org";
/// The 503 a Gateway whose session store cannot be reached answers: a back-off, as any 503.
pub const UNAVAILABLE: &str = "session_server_unavailable";
/// The 403 Gateway answers while it has no record of the person's yes on this device.
pub const NOT_ENABLED: &str = "remote_control_not_enabled";
/// The 409, and the `bye` reason, of an organization that approves new devices, while this device waits for an
/// approval: [`State::Refused`], dialled again after the long wait. It is not a revocation, so nothing local is
/// deleted.
pub const DEVICE_APPROVAL_REQUIRED: &str = "device_approval_required";
/// The header that names the `serve` contract this computer speaks, and its value: it keeps sealed copies until
/// Gateway says every phone reads the session server (`viewersReady`). Gateway answers a computer without it as an
/// end-to-end organization's, so an older build stays on sealed sync. It goes on the dial and on every proved call.
pub const CONTRACT_HEADER: (&str, &str) = ("x-nexus-serve", "viewers-v1");
/// How many messages wait for the socket before a sender waits for room.
const OUTBOX: usize = 64;

/// Where the `serve` socket stands, for the Remote control panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Nothing to dial: the person did not agree here, Remote control is off, or signed out.
    Idle,
    Connecting,
    Up,
    /// Gateway keeps this computer on today's path, and why: [`END_TO_END_ORG`].
    Refused(String),
    /// Down, with why: `network`, `proxy`, `signed_out`, `revoked`, `replaced`, `gateway_restart`, `busy`,
    /// `unavailable` or `not_enabled`.
    Down(String),
}

/// One open socket, for the computer: what it sends and what Gateway sent. Gateway's pings are answered here.
pub struct Link {
    pub outbox: mpsc::Sender<Up>,
    pub inbox: mpsc::UnboundedReceiver<Down>,
}

/// What the `serve` socket asks of the computer.
pub trait Computer: Send + Sync + 'static {
    /// Who to dial as now. None while the socket must stay closed.
    fn target(&self) -> Option<Target>;
    /// Gateway's clock, in Unix milliseconds, as far as the computer knows it.
    fn now_ms(&self) -> i64;
    /// The device's Ed25519 signature over `message`.
    fn sign(&self, message: &str) -> [u8; 64];
    /// Where the socket stands now.
    fn state(&self, state: State);
    /// Records with Gateway that the person said yes on this device, after a 403 [`NOT_ENABLED`]. True when Gateway
    /// took it.
    fn consent(&self) -> BoxFuture<'static, bool>;
    /// Serves one open socket: it ends when the socket does, or earlier to close it.
    fn serve(&self, link: Link) -> BoxFuture<'static, ()>;
}

/// The headers of one dial: the token, the client, the device's proof for the `serve` role, and the contract
/// ([`CONTRACT_HEADER`]).
pub fn headers(target: &Target, issued_at_ms: i64, sign: &dyn Fn(&str) -> [u8; 64]) -> Vec<(String, String)> {
    let origin = auth::origin(&target.gateway);
    let issued_at = auth::rfc3339(issued_at_ms);
    let proof = auth::session_server_proof("serve", &origin, &target.computer_id, &target.device_id, &issued_at);
    vec![
        ("authorization".into(), format!("Bearer {}", target.token)),
        ("x-nexus-client".into(), target.client.clone()),
        ("x-nexus-device-id".into(), target.device_id.clone()),
        ("x-nexus-link-proof".into(), auth::b64(&sign(&proof))),
        ("x-nexus-link-issued-at".into(), issued_at),
        (CONTRACT_HEADER.0.into(), CONTRACT_HEADER.1.into()),
    ]
}

/// How one socket ended.
#[derive(Debug, PartialEq)]
enum Ended {
    Lost(&'static str),
    /// Closed with 1000: another `serve` socket took this computer.
    Replaced,
    /// Closed with 1008: access ended.
    Revoked,
    /// Closed with `bye{end_to_end_org}`: the organization turned on end-to-end encrypted sessions.
    Refused(&'static str),
    Stopped,
    /// The target changed, or the computer closed the socket: dial again at once.
    Changed,
}

/// How a socket ended that Gateway closed with `code`, after a `bye` with the reason `bye`. The reason comes first:
/// Gateway closes an end-to-end organization's socket with 1008 too, and that computer goes back to today's path.
fn closed(code: Option<u16>, bye: Option<&str>) -> Ended {
    match (code, bye) {
        (_, Some(END_TO_END_ORG)) => Ended::Refused(END_TO_END_ORG),
        (_, Some(DEVICE_APPROVAL_REQUIRED)) => Ended::Refused(DEVICE_APPROVAL_REQUIRED),
        (Some(1000), _) | (_, Some("replaced")) => Ended::Replaced,
        (Some(1008), _) => Ended::Revoked,
        (Some(1012), _) => Ended::Lost("gateway_restart"),
        _ => Ended::Lost("network"),
    }
}

/// What to do after a refused dial: the state to show and how long to wait.
pub(crate) fn refusal(error: &DialError, waits: &Waits, delay: Duration) -> (State, Duration) {
    let code = error.code.as_deref();
    match error.status {
        Some(409) => (State::Refused(code.unwrap_or(END_TO_END_ORG).into()), waits.refused),
        Some(429 | 503) if error.retry_after.is_some() => {
            (State::Down("busy".into()), after(error.retry_after.unwrap_or_default()))
        }
        Some(503) => (State::Down("unavailable".into()), jitter(delay)),
        Some(403) if code == Some(NOT_ENABLED) => (State::Down("not_enabled".into()), waits.refused),
        Some(401 | 403 | 404 | 426) => (State::Down(crate::gateway::dial_reason(error).into()), waits.refused),
        _ => (State::Down(crate::gateway::dial_reason(error).into()), jitter(delay)),
    }
}

/// Keeps the `serve` socket up while the computer has a target, until `stop` turns true.
pub async fn run(computer: Arc<dyn Computer>, mut stop: watch::Receiver<bool>, waits: Waits) {
    let mut delay = waits.first;
    // A 403 `remote_control_not_enabled` records the person's yes and dials again once, until a socket opens.
    let mut consented = false;
    loop {
        if *stop.borrow() {
            return;
        }
        let Some(target) = computer.target().filter(|target| {
            valid_segment(&target.computer_id) && !target.device_id.is_empty() && !target.token.is_empty()
        }) else {
            computer.state(State::Idle);
            if rest(waits.idle, &mut stop).await {
                return;
            }
            continue;
        };
        computer.state(State::Connecting);
        let path = format!("/v1/computers/{}/serve", target.computer_id);
        let dialled = match dial::ws_url(&target.gateway, &path) {
            Ok(url) => {
                let headers = headers(&target, computer.now_ms(), &|message| computer.sign(message));
                dial::dial(&url, &headers).await
            }
            Err(error) => Err(DialError::network(error)),
        };
        let wait = match dialled {
            Ok(socket) => {
                consented = false;
                let started = Instant::now();
                computer.state(State::Up);
                let ended = serve(socket, computer.clone(), &target, &mut stop).await;
                if started.elapsed() >= waits.healthy {
                    delay = waits.first;
                }
                match ended {
                    Ended::Stopped => return,
                    Ended::Changed => {
                        delay = waits.first;
                        continue;
                    }
                    Ended::Replaced => {
                        computer.state(State::Down("replaced".into()));
                        eprintln!("nexus-link: another serve socket took this computer; trying again later");
                        waits.refused
                    }
                    Ended::Revoked => {
                        computer.state(State::Down("revoked".into()));
                        waits.refused
                    }
                    Ended::Refused(code) => {
                        delay = waits.first;
                        computer.state(State::Refused(code.into()));
                        waits.refused
                    }
                    Ended::Lost(reason) => {
                        computer.state(State::Down(reason.into()));
                        jitter(delay)
                    }
                }
            }
            Err(error) => {
                let not_enabled = error.status == Some(403) && error.code.as_deref() == Some(NOT_ENABLED);
                if not_enabled && !consented {
                    consented = true;
                    if computer.consent().await {
                        continue;
                    }
                }
                let (state, wait) = refusal(&error, &waits, delay);
                if matches!(state, State::Refused(_)) {
                    delay = waits.first;
                } else {
                    eprintln!("nexus-link: serve socket: {error}");
                }
                computer.state(state);
                wait
            }
        };
        if rest(wait, &mut stop).await {
            return;
        }
        delay = (delay * 2).min(waits.max);
    }
}

/// Runs one open socket: the computer's messages out, Gateway's in, pings answered.
async fn serve(
    socket: Socket,
    computer: Arc<dyn Computer>,
    target: &Target,
    stop: &mut watch::Receiver<bool>,
) -> Ended {
    let (mut sink, mut source) = socket.split();
    let (outbox, mut outgoing) = mpsc::channel::<Up>(OUTBOX);
    // Unbounded, so the socket never waits on the computer while the computer waits on the socket.
    let (incoming, inbox) = mpsc::unbounded_channel::<Down>();
    let session = computer.serve(Link { outbox, inbox });
    tokio::pin!(session);
    let mut check = tokio::time::interval(Duration::from_secs(5));
    let quiet = tokio::time::sleep(QUIET);
    tokio::pin!(quiet);
    let mut bye: Option<String> = None;
    let send = |up: &Up| match serde_json::to_string(up) {
        Ok(text) if text.len() <= MAX_FRAME => Some(Frame::Text(text.into())),
        Ok(_) => {
            eprintln!("nexus-link: serve socket: a message over 4 MiB was not sent");
            None
        }
        Err(_) => None,
    };
    loop {
        tokio::select! {
            () = crate::stopped(stop) => {
                if let Some(frame) = send(&Up::Bye { reason: "shutting_down".into() }) {
                    let _ = sink.send(frame).await;
                }
                let _ = sink.send(Frame::Close(None)).await;
                return Ended::Stopped;
            }
            () = &mut session => {
                let _ = sink.send(Frame::Close(None)).await;
                return Ended::Changed;
            }
            _ = check.tick() => {
                if computer.target().as_ref() != Some(target) {
                    let _ = sink.send(Frame::Close(None)).await;
                    return Ended::Changed;
                }
            }
            () = &mut quiet => {
                eprintln!("nexus-link: the session server went quiet; dialling again");
                return Ended::Lost("network");
            }
            up = outgoing.recv() => {
                let Some(up) = up else { continue };
                if let Some(frame) = send(&up)
                    && sink.send(frame).await.is_err()
                {
                    return Ended::Lost("network");
                }
            }
            frame = source.next() => {
                quiet.as_mut().reset(tokio::time::Instant::now() + QUIET);
                match frame {
                    Some(Ok(Frame::Text(text))) => match serde_json::from_str::<Down>(text.as_str()) {
                        Ok(Down::Ping { t }) => {
                            if let Some(frame) = send(&Up::Pong { t })
                                && sink.send(frame).await.is_err()
                            {
                                return Ended::Lost("network");
                            }
                        }
                        Ok(Down::Pong { .. } | Down::Unknown) => {}
                        Ok(Down::Bye { reason }) => bye = Some(reason),
                        Ok(down) => {
                            let _ = incoming.send(down);
                        }
                        Err(_) => eprintln!("nexus-link: serve socket: a message from Gateway did not read"),
                    },
                    Some(Ok(Frame::Close(frame))) => {
                        return closed(frame.map(|frame| u16::from(frame.code)), bye.as_deref());
                    }
                    Some(Err(_)) | None => return Ended::Lost("network"),
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod tests;
