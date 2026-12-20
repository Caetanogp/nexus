//! One link over one WebSocket: the handshake, the `auth` exchange, then messages both ways until either side closes.
//! Each binary frame is one Noise message; a text frame ends the link. Either side pings when it sent nothing for 10 s,
//! and 30 s of silence ends the link. It also ends after 24 hours or 2^32 messages each way, so the phone dials
//! again under new keys.

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use futures::{Sink, SinkExt, Stream, StreamExt};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::auth::{self, Binding, Side};
use crate::frame::{self, Joiner};
use crate::message::{Auth, Message, Resume};
use crate::noise::{Handshake, Role, Transport};
use serde_json::Value;

/// How long a peer has from the WebSocket's open until both identities are verified.
pub const AUTH_DEADLINE: Duration = Duration::from_secs(10);
/// A link that sent nothing this long pings (LINK.md, Reliability).
pub const IDLE: Duration = Duration::from_secs(10);
/// A link that heard nothing this long is dead.
pub const SILENCE: Duration = Duration::from_secs(30);
/// A link lasts at most this long under one pair of keys.
pub const MAX_LIFE: Duration = Duration::from_secs(24 * 60 * 60);
/// Messages each way under one pair of keys.
pub const MAX_MESSAGES: u64 = 1 << 32;
/// The largest message a peer may send before both identities verified: an `auth` is a few hundred bytes. A peer that
/// has not signed in cannot make this computer hold more than this per connection.
pub const AUTH_MAX: usize = 64 * 1024;

/// A WebSocket, whatever its transport: Gateway's relay leg or a direct connection.
pub trait Socket:
    Stream<Item = Result<Frame, WsError>> + Sink<Frame, Error = WsError> + Unpin + Send + 'static
{
}
impl<T> Socket for T where
    T: Stream<Item = Result<Frame, WsError>> + Sink<Frame, Error = WsError> + Unpin + Send + 'static
{
}

/// Signs with this device's Ed25519 key.
pub type Signer = Arc<dyn Fn(&[u8]) -> [u8; 64] + Send + Sync>;

/// Decides whether a phone device may link: its Ed25519 signing key when it is a verified holder this computer lets
/// control it, else None. The computer refreshes its directory once for a device it does not know.
pub trait Verifier: Send + Sync {
    fn phone<'a>(&'a self, device: &'a str) -> BoxFuture<'a, Option<[u8; 32]>>;
}

/// What the computer side needs to answer a phone.
#[derive(Clone)]
pub struct Responder {
    pub binding: Binding,
    /// This computer's runner device id.
    pub device: String,
    pub sign: Signer,
}

/// Why a link did not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The socket closed or failed.
    Closed,
    /// The handshake was malformed or did not open.
    Handshake,
    /// An identity did not verify, or something but `auth` came first.
    Auth,
    /// Both identities were not verified in time.
    Timeout,
}

/// What a link carries out: one JSON document, or a close with its code (LINK.md, Reliability).
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Doc(Value),
    Close { code: u16, reason: String },
}

/// A verified link's documents, both ways. Pings and pongs stay inside the link; everything else comes up as JSON, so
/// the session layer ([`crate::session`]) reads each document's number. [`Link::inbox`] ends when the link does;
/// dropping [`Link::outbox`] closes it.
pub struct Link {
    pub inbox: mpsc::Receiver<Value>,
    pub outbox: mpsc::Sender<Out>,
}

impl Link {
    /// Closes the link on purpose before any session runs on it: `bye{reason}`, then the close code.
    pub async fn close(self, reason: crate::message::Bye) {
        if reason.says_bye()
            && let Ok(bye) = serde_json::to_value(Message::Bye {
                reason: reason.reason().into(),
            })
        {
            let _ = self.outbox.send(Out::Doc(bye)).await;
        }
        let _ = self
            .outbox
            .send(Out::Close {
                code: reason.code(),
                reason: reason.reason().into(),
            })
            .await;
    }
}

/// A verified link and the peer's `auth`: its device, features and resume request.
pub struct Accepted {
    pub device: String,
    pub auth: Auth,
    pub link: Link,
}

async fn next_binary<S: Socket>(socket: &mut S) -> Result<Vec<u8>, Failure> {
    loop {
        match socket.next().await {
            Some(Ok(Frame::Binary(bytes))) => return Ok(bytes.to_vec()),
            Some(Ok(Frame::Ping(_) | Frame::Pong(_))) => continue,
            Some(Ok(Frame::Text(_))) => return Err(Failure::Handshake),
            _ => return Err(Failure::Closed),
        }
    }
}

async fn close<S: Socket>(socket: &mut S, code: CloseCode, reason: &str) {
    let _ = socket
        .send(Frame::Close(Some(CloseFrame {
            code,
            reason: reason.to_string().into(),
        })))
        .await;
}

fn seal<T: serde::Serialize>(transport: &mut Transport, message: &T) -> Option<Vec<Vec<u8>>> {
    let json = serde_json::to_vec(message).ok()?;
    frame::split(&json)
        .ok()?
        .iter()
        .map(|plain| transport.encrypt(plain).ok())
        .collect()
}

async fn send_message<S: Socket, T: serde::Serialize>(socket: &mut S, transport: &mut Transport, message: &T) -> bool {
    let Some(frames) = seal(transport, message) else {
        return false;
    };
    for bytes in frames {
        if socket.send(Frame::Binary(bytes.into())).await.is_err() {
            return false;
        }
    }
    true
}

/// Reads one whole message during the handshake's identity step.
async fn read_message<S: Socket>(
    socket: &mut S,
    transport: &mut Transport,
    joiner: &mut Joiner,
) -> Result<Message, Failure> {
    loop {
        let bytes = next_binary(socket).await?;
        let plain = transport.decrypt(&bytes).map_err(|_| Failure::Handshake)?;
        if let Some(json) = joiner.push(&plain).map_err(|_| Failure::Handshake)? {
            return Message::read(&json).map_err(|_| Failure::Auth);
        }
    }
}

/// Answers a phone on `socket`: the computer's side of the handshake and the identity step. On success the link runs
/// in its own task.
pub async fn accept<S: Socket>(
    mut socket: S,
    responder: &Responder,
    verifier: &dyn Verifier,
) -> Result<Accepted, Failure> {
    let opened = tokio::time::timeout(AUTH_DEADLINE, async {
        let mut handshake = Handshake::new(Role::Responder, &responder.binding.prologue()).limit(MAX_MESSAGES);
        let first = next_binary(&mut socket).await?;
        handshake.read_message(&first).map_err(|_| Failure::Handshake)?;
        let second = handshake.write_message(&[]).map_err(|_| Failure::Handshake)?;
        socket
            .send(Frame::Binary(second.into()))
            .await
            .map_err(|_| Failure::Closed)?;
        let mut transport = handshake.split().map_err(|_| Failure::Handshake)?;
        let hash = transport.hash();
        // The phone proves who it is first: a peer that does not gets nothing from this computer, not even who it is.
        let mut joiner = Joiner::with_limit(AUTH_MAX);
        let theirs = match read_message(&mut socket, &mut transport, &mut joiner).await? {
            Message::Auth(theirs) if theirs.computer.is_none() => match verifier.phone(&theirs.device).await {
                Some(key) if auth::verify(&key, &auth::auth_message(Side::Phone, &hash), &theirs.sig) => theirs,
                _ => return Err(Failure::Auth),
            },
            _ => return Err(Failure::Auth),
        };
        let mine = Message::Auth(Auth {
            device: responder.device.clone(),
            computer: Some(responder.binding.computer_id.clone()),
            sig: auth::b64(&(responder.sign)(&auth::auth_message(Side::Computer, &hash))),
            // The computer offers its features in `hello`.
            features: Vec::new(),
            resume: None,
            client: None,
        });
        if !send_message(&mut socket, &mut transport, &mine).await {
            return Err(Failure::Closed);
        }
        Ok((theirs, transport))
    })
    .await;
    let (theirs, transport) = match opened {
        Ok(Ok(opened)) => opened,
        Ok(Err(failure)) => {
            close(&mut socket, CloseCode::Policy, "auth_failed").await;
            return Err(failure);
        }
        Err(_) => {
            close(&mut socket, CloseCode::Policy, "auth_failed").await;
            return Err(Failure::Timeout);
        }
    };
    Ok(Accepted {
        device: theirs.device.clone(),
        auth: theirs,
        link: run(socket, transport),
    })
}

/// The phone's side, for tests and a future controller: dials nothing, takes an open socket. `expect` is the
/// computer's runner device and its signing key. `features` and `resume` go in the phone's `auth`.
pub async fn connect<S: Socket>(
    mut socket: S,
    binding: &Binding,
    device: &str,
    sign: &Signer,
    expect: (&str, [u8; 32]),
    features: Vec<String>,
    resume: Option<Resume>,
) -> Result<Accepted, Failure> {
    let opened = tokio::time::timeout(AUTH_DEADLINE, async {
        let mut handshake = Handshake::new(Role::Initiator, &binding.prologue()).limit(MAX_MESSAGES);
        let first = handshake.write_message(&[]).map_err(|_| Failure::Handshake)?;
        socket
            .send(Frame::Binary(first.into()))
            .await
            .map_err(|_| Failure::Closed)?;
        let second = next_binary(&mut socket).await?;
        handshake.read_message(&second).map_err(|_| Failure::Handshake)?;
        let mut transport = handshake.split().map_err(|_| Failure::Handshake)?;
        let hash = transport.hash();
        let mine = Message::Auth(Auth {
            device: device.to_string(),
            computer: None,
            sig: auth::b64(&sign(&auth::auth_message(Side::Phone, &hash))),
            features,
            resume,
            client: None,
        });
        if !send_message(&mut socket, &mut transport, &mine).await {
            return Err(Failure::Closed);
        }
        let mut joiner = Joiner::with_limit(AUTH_MAX);
        match read_message(&mut socket, &mut transport, &mut joiner).await? {
            Message::Auth(theirs)
                if theirs.device == expect.0
                    && theirs.computer.as_deref() == Some(binding.computer_id.as_str())
                    && auth::verify(&expect.1, &auth::auth_message(Side::Computer, &hash), &theirs.sig) =>
            {
                Ok((theirs, transport))
            }
            _ => Err(Failure::Auth),
        }
    })
    .await;
    match opened {
        Ok(Ok((theirs, transport))) => Ok(Accepted {
            device: theirs.device.clone(),
            auth: theirs,
            link: run(socket, transport),
        }),
        Ok(Err(failure)) => {
            close(&mut socket, CloseCode::Policy, "auth_failed").await;
            Err(failure)
        }
        Err(_) => Err(Failure::Timeout),
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|at| at.as_millis() as i64)
        .unwrap_or(0)
}

/// Runs the verified link in its own task. Only now may a message be as large as [`frame::MAX_OBJECT`].
fn run<S: Socket>(socket: S, transport: Transport) -> Link {
    let (inbound, inbox) = mpsc::channel(256);
    let (outbox, outbound) = mpsc::channel(256);
    nexus_task::spawn(pump(socket, transport, Joiner::default(), inbound, outbound));
    Link { inbox, outbox }
}

fn close_code(code: u16) -> CloseCode {
    CloseCode::from(code)
}

async fn pump<S: Socket>(
    mut socket: S,
    mut transport: Transport,
    mut joiner: Joiner,
    inbound: mpsc::Sender<Value>,
    mut outbound: mpsc::Receiver<Out>,
) {
    let born = Instant::now();
    let mut heard = Instant::now();
    let mut sent = Instant::now();
    let ticker = tokio::time::sleep(Duration::from_secs(1));
    tokio::pin!(ticker);
    loop {
        tokio::select! {
            frame = socket.next() => {
                let bytes = match frame {
                    Some(Ok(Frame::Binary(bytes))) => bytes,
                    Some(Ok(Frame::Ping(_) | Frame::Pong(_))) => { heard = Instant::now(); continue; }
                    // Text frames are never used on the link; anything else ends it.
                    _ => break,
                };
                heard = Instant::now();
                let Ok(plain) = transport.decrypt(&bytes) else { break };
                let json = match joiner.push(&plain) {
                    Ok(Some(json)) => json,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                // A document that is not JSON is a protocol error.
                let Ok(doc) = serde_json::from_slice::<Value>(&json) else {
                    close(&mut socket, close_code(4000), "protocol").await;
                    break;
                };
                match doc.get("type").and_then(Value::as_str) {
                    Some("ping") => {
                        let pong = serde_json::json!({"type": "pong", "t": doc.get("t").cloned().unwrap_or(Value::Null)});
                        if !send_message(&mut socket, &mut transport, &pong).await { break; }
                        sent = Instant::now();
                    }
                    Some("pong" | "auth") => {}
                    _ => {
                        if inbound.send(doc).await.is_err() { break; }
                    }
                }
            }
            out = outbound.recv() => {
                match out {
                    None => {
                        close(&mut socket, CloseCode::Normal, "").await;
                        break;
                    }
                    Some(Out::Close { code, reason }) => {
                        close(&mut socket, close_code(code), &reason).await;
                        break;
                    }
                    Some(Out::Doc(doc)) => {
                        if !send_message(&mut socket, &mut transport, &doc).await { break; }
                        sent = Instant::now();
                    }
                }
            }
            () = &mut ticker => {
                ticker.as_mut().reset(Instant::now() + Duration::from_secs(1));
                let (out, received) = transport.counts();
                if born.elapsed() >= MAX_LIFE || out >= MAX_MESSAGES - 2 || received >= MAX_MESSAGES - 2 {
                    close(&mut socket, CloseCode::Normal, "rekey").await;
                    break;
                }
                if heard.elapsed() >= SILENCE {
                    break;
                }
                if sent.elapsed() >= IDLE {
                    if !send_message(&mut socket, &mut transport, &Message::Ping { t: now_ms() }).await { break; }
                    sent = Instant::now();
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod tests;
