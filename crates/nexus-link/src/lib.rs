//! Device link v1: one end-to-end encrypted link between a phone and this computer (LINK.md beside
//! `crates/nexus-workbench/src/session_sync/README.md`). Gateway only carries its bytes when the two can't reach each
//! other.
//!
//! - [`channel::accept`]: answers a phone on any WebSocket. Noise NN, then the `auth` exchange over the handshake
//!   hash, then [`message::Message`]s both ways, with pings and the 45 s silence rule.
//! - [`gateway::run`]: this computer's host connection to Gateway, with reconnect backoff. Each stream Gateway opens is
//!   handed over as a WebSocket to accept.
//! - [`direct::run`]: the same link on the private interfaces (`ws://<addr>:<port>/v1/link`), and over TLS on the same
//!   port (`wss://`) with this computer's self-signed certificate ([`direct_tls`]).
//! - [`local`]: one link host per computer: an exclusive lock, and a private socket the other runs attach to.
//!
//! [`noise`], [`auth`], [`frame`] and [`message`] are the wire, with no I/O.

pub mod auth;
pub mod channel;
pub mod dial;
pub mod direct;
pub mod direct_tls;
pub mod frame;
pub mod gateway;
pub mod local;
pub mod message;
pub mod noise;
pub mod serve;
pub mod serve_message;
pub mod session;

/// Done when `stop` turns true or its sender is gone. A unit future, so a `select!` arm holds no watch guard and the
/// task stays `Send`.
pub async fn stopped(stop: &tokio::sync::watch::Receiver<bool>) {
    let mut stop = stop.clone();
    let _ = stop.wait_for(|stopped| *stopped).await;
}
