//! This computer's host connection to Gateway's blind switchboard:
//!
//! 1. `GET /v1/computers/{computerId}/link/host`, upgraded: the control connection. Gateway sends a text frame
//!    `{"type":"open","stream":"<id>","device":"<phoneDeviceId>"}` for each phone that connects.
//! 2. For each `open`, `GET /v1/computers/{computerId}/link/host/streams/{stream}`: the computer's leg of that stream.
//!    Gateway passes every frame through as it is; the link's own handshake runs over it ([`crate::channel::accept`]).
//!
//! Every dial carries the person's token and the device's proof: `x-nexus-device-id`, `x-nexus-link-proof` (the
//! device's Ed25519 signature over [`crate::auth::gateway_proof`]) and `x-nexus-link-issued-at`, by Gateway's clock.
//! The connection pings every 20 s; 45 s without a frame from Gateway is a lost connection. A lost connection is dialled
//! again after 1 s, doubled up to 30 s, times a random factor in [0.5, 1.0]; a connection that stayed up 60 s starts
//! over at 1 s. A 429 or 503 with `Retry-After` waits that long plus 0–5 s. A refusal (401, 403, 404, or a close with
//! 1008) waits 5 minutes. Each change goes to the computer as a [`Relay`], for the link host's state.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::dial::{self, DialError, Socket};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message as Frame;

use crate::auth::{self, Leg};

/// How often the host pings Gateway.
pub const PING: Duration = Duration::from_secs(20);
/// With no frame from Gateway for this long, the connection is lost.
pub const QUIET: Duration = Duration::from_secs(45);

/// Where and as whom to dial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Gateway's base URL, as the person's client uses it.
    pub gateway: String,
    pub computer_id: String,
    /// This computer's runner device id.
    pub device_id: String,
    /// The person's token.
    pub token: String,
    /// `x-nexus-client`: who is dialling.
    pub client: String,
}

/// What the host connection asks of the computer.
pub trait Host: Send + Sync + 'static {
    /// Who to dial as now. None while the computer is signed out, untrusted, or has Remote control off: no dial.
    fn target(&self) -> Option<Target>;
    /// Gateway's clock, in Unix milliseconds, as far as the computer knows it.
    fn now_ms(&self) -> i64;
    /// The device's Ed25519 signature over `message`.
    fn sign(&self, message: &str) -> [u8; 64];
    /// Where the host connection stands now.
    fn relay(&self, relay: Relay);
    /// A phone's stream, opened. The computer runs the link's handshake on it.
    fn stream(&self, socket: Socket, device: Option<String>);
    /// Gateway refused the host connection for this computer and device: a dial's 403, 404 or 409, or a close with
    /// 1008. A device that hosts another device's computer ([`crate::auth::same_machine_proof`]) stops doing so then.
    fn refused(&self) {}
}

/// Whether a dial's `status` says Gateway refuses this device the computer's host route ([`Host::refused`]).
pub fn refuses_host(status: Option<u16>) -> bool {
    matches!(status, Some(403 | 404 | 409))
}

/// Where the host connection stands (LINK.md, Reliability: the link host's state).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relay {
    /// Nothing to dial: signed out, or Remote control off.
    Idle,
    Connecting,
    Up,
    /// Down, with why: `signed_out`, `revoked`, `replaced`, `network`, `proxy` or `gateway_restart`.
    Down(&'static str),
}

/// Why a refused dial failed, as the link host's state names it.
pub fn dial_reason(error: &DialError) -> &'static str {
    match error.status {
        _ if error.proxy => "proxy",
        Some(401) => "signed_out",
        Some(403) => "revoked",
        _ => "network",
    }
}

/// Why Gateway closed the host connection, by its close code: 1000 `replaced` (another link host took over this
/// computer), 1008 access ended, 1012 Gateway restarting, 1013 a host that did not open in time.
pub fn close_reason(code: u16) -> &'static str {
    match code {
        1000 => "replaced",
        1008 => "revoked",
        1012 => "gateway_restart",
        _ => "network",
    }
}

/// The waits between dials.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub first: Duration,
    pub max: Duration,
    /// A control connection that lasted this long starts the waits over.
    pub healthy: Duration,
    /// After Gateway refused the dial.
    pub refused: Duration,
    /// While there is nothing to dial.
    pub idle: Duration,
}

impl Default for Waits {
    fn default() -> Waits {
        Waits {
            first: Duration::from_secs(1),
            max: Duration::from_secs(30),
            healthy: Duration::from_secs(60),
            refused: Duration::from_secs(5 * 60),
            idle: Duration::from_secs(5),
        }
    }
}

#[derive(Deserialize)]
struct Control {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    stream: Option<String>,
    #[serde(default)]
    device: Option<String>,
}

/// A stream id is Gateway's own: letters, digits, `-`, `_` and `.`, so it is safe in a path.
fn valid_stream(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A path segment Gateway's routes take: the ids this computer has.
pub(crate) fn valid_segment(id: &str) -> bool {
    valid_stream(id)
}

/// The headers of one dial: the token, the client, and the device's proof for the `host` role.
pub fn headers(target: &Target, issued_at_ms: i64, sign: &dyn Fn(&str) -> [u8; 64]) -> Vec<(String, String)> {
    leg_headers(Leg::Host, target, issued_at_ms, sign)
}

/// The headers of one dial for `leg`. For [`Leg::Connect`], `target.device_id` is the dialling device, not the
/// computer's runner.
pub fn leg_headers(
    leg: Leg,
    target: &Target,
    issued_at_ms: i64,
    sign: &dyn Fn(&str) -> [u8; 64],
) -> Vec<(String, String)> {
    let origin = auth::origin(&target.gateway);
    let issued_at = auth::rfc3339(issued_at_ms);
    let proof = auth::gateway_proof(leg, &origin, &target.computer_id, &target.device_id, &issued_at);
    vec![
        ("authorization".into(), format!("Bearer {}", target.token)),
        ("x-nexus-client".into(), target.client.clone()),
        ("x-nexus-device-id".into(), target.device_id.clone()),
        ("x-nexus-link-proof".into(), auth::b64(&sign(&proof))),
        ("x-nexus-link-issued-at".into(), issued_at),
    ]
}

/// A random fraction in [0, 1).
fn fraction() -> f64 {
    let mut bytes = [0u8; 8];
    let _ = getrandom::fill(&mut bytes);
    (u64::from_le_bytes(bytes) >> 11) as f64 / (1u64 << 53) as f64
}

/// `wait` times a random factor in [0.5, 1.0], so hosts back from a Gateway restart do not dial at once.
pub(crate) fn jitter(wait: Duration) -> Duration {
    wait.mul_f64(0.5 + fraction() / 2.0)
}

/// Gateway's `Retry-After`, plus 0–5 s of jitter.
pub(crate) fn after(retry: Duration) -> Duration {
    retry + Duration::from_secs(5).mul_f64(fraction())
}

/// Waits `wait`, or less when `stop` turns true. True when it stopped.
pub(crate) async fn rest(wait: Duration, stop: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(wait) => {},
        () = crate::stopped(stop) => {},
    }
    *stop.borrow()
}

/// A controller's leg on the relay, `GET /v1/computers/{computerId}/link/connect`: the phone's side, taken by a
/// desktop that controls another computer. Run [`crate::channel::connect`] on the socket. Gateway answers 409
/// `computer_offline` when the computer has no host connection.
pub async fn connect(
    target: &Target,
    now_ms: i64,
    sign: &(dyn Fn(&str) -> [u8; 64] + Sync),
) -> Result<Socket, DialError> {
    if !valid_segment(&target.computer_id) {
        return Err(DialError::network("not a computer id"));
    }
    let path = format!("/v1/computers/{}/link/connect", target.computer_id);
    let url = dial::ws_url(&target.gateway, &path).map_err(DialError::network)?;
    dial::dial(&url, &leg_headers(Leg::Connect, target, now_ms, sign)).await
}

async fn dial_as(host: &dyn Host, target: &Target, path: &str) -> Result<Socket, DialError> {
    let url = dial::ws_url(&target.gateway, path).map_err(DialError::network)?;
    let headers = headers(target, host.now_ms(), &|message| host.sign(message));
    dial::dial(&url, &headers).await
}

#[derive(Debug, PartialEq)]
enum Ended {
    /// Lost, with the reason the link host's state shows.
    Lost(&'static str),
    /// Gateway closed with 1008: access ended (revoked, signed out, not this computer's device).
    Refused,
    Stopped,
    /// The target changed (another account, Remote control off): dial again at once.
    Changed,
}

/// Keeps the host connection up until `stop` turns true.
pub async fn run(host: Arc<dyn Host>, mut stop: watch::Receiver<bool>, waits: Waits) {
    let mut delay = waits.first;
    loop {
        if *stop.borrow() {
            return;
        }
        let Some(target) = host.target().filter(|target| {
            valid_segment(&target.computer_id) && !target.device_id.is_empty() && !target.token.is_empty()
        }) else {
            host.relay(Relay::Idle);
            if rest(waits.idle, &mut stop).await {
                return;
            }
            continue;
        };
        let base = format!("/v1/computers/{}/link/host", target.computer_id);
        host.relay(Relay::Connecting);
        let wait = match dial_as(host.as_ref(), &target, &base).await {
            Ok(control) => {
                let started = Instant::now();
                host.relay(Relay::Up);
                let ended = control_loop(control, host.clone(), &target, &base, &mut stop).await;
                // A connection that stayed up 60 s starts the waits over.
                if started.elapsed() >= waits.healthy {
                    delay = waits.first;
                }
                match ended {
                    Ended::Stopped => return,
                    Ended::Changed => {
                        delay = waits.first;
                        continue;
                    }
                    Ended::Refused => {
                        host.relay(Relay::Down("revoked"));
                        host.refused();
                        eprintln!("nexus-link: Gateway ended the host connection's access; trying again later");
                        waits.refused
                    }
                    Ended::Lost(reason) => {
                        host.relay(Relay::Down(reason));
                        jitter(delay)
                    }
                }
            }
            Err(error) => {
                host.relay(Relay::Down(dial_reason(&error)));
                if refuses_host(error.status) {
                    host.refused();
                }
                match (error.status, error.retry_after) {
                    (Some(429 | 503), Some(retry)) => after(retry),
                    (Some(401 | 403 | 404 | 426), _) => {
                        eprintln!(
                            "nexus-link: Gateway refused the host connection ({}); trying again in {} s",
                            error.status.unwrap_or(0),
                            waits.refused.as_secs()
                        );
                        delay = waits.first;
                        waits.refused
                    }
                    _ => {
                        eprintln!("nexus-link: host connection: {error}");
                        jitter(delay)
                    }
                }
            }
        };
        if rest(wait, &mut stop).await {
            return;
        }
        delay = (delay * 2).min(waits.max);
    }
}

async fn control_loop(
    control: Socket,
    host: Arc<dyn Host>,
    target: &Target,
    base: &str,
    stop: &mut watch::Receiver<bool>,
) -> Ended {
    let (mut sink, mut source) = control.split();
    let mut pings = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
    let mut check = tokio::time::interval(Duration::from_secs(5));
    let quiet = tokio::time::sleep(QUIET);
    tokio::pin!(quiet);
    loop {
        tokio::select! {
            () = crate::stopped(stop) => {
                let _ = sink.send(Frame::Close(None)).await;
                return Ended::Stopped;
            }
            _ = pings.tick() => {
                if sink.send(Frame::Ping(Vec::new().into())).await.is_err() {
                    return Ended::Lost("network");
                }
            }
            _ = check.tick() => {
                if host.target().as_ref() != Some(target) {
                    let _ = sink.send(Frame::Close(None)).await;
                    return Ended::Changed;
                }
            }
            () = &mut quiet => {
                eprintln!("nexus-link: Gateway went quiet; dialling again");
                return Ended::Lost("network");
            }
            frame = source.next() => {
                quiet.as_mut().reset(tokio::time::Instant::now() + QUIET);
                match frame {
                    Some(Ok(Frame::Text(text))) => {
                        let Ok(control) = serde_json::from_str::<Control>(text.as_str()) else { continue };
                        match control.stream {
                            Some(id) if control.kind == "open" && valid_stream(&id) => {
                                let (host, target, path) = (host.clone(), target.clone(), format!("{base}/streams/{id}"));
                                nexus_task::spawn(async move {
                                    match dial_as(host.as_ref(), &target, &path).await {
                                        Ok(socket) => host.stream(socket, control.device),
                                        Err(error) => eprintln!("nexus-link: stream: {error}"),
                                    }
                                });
                            }
                            _ => {}
                        }
                    }
                    Some(Ok(Frame::Close(frame))) => {
                        return match frame.map(|frame| u16::from(frame.code)) {
                            Some(1008) => Ended::Refused,
                            Some(code) => Ended::Lost(close_reason(code)),
                            None => Ended::Lost("network"),
                        };
                    }
                    Some(Err(_)) | None => return Ended::Lost("network"),
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gateways_own_stream_ids_are_dialled() {
        assert!(valid_stream("st_01HZX-abc.9"));
        assert!(!valid_stream(""));
        assert!(!valid_stream("../../x"));
        assert!(!valid_stream("a/b"));
        assert!(!valid_stream(&"a".repeat(129)));
    }

    #[test]
    fn each_dial_carries_the_token_and_the_devices_proof() {
        let target = Target {
            gateway: "https://gw.example/".into(),
            computer_id: "c1".into(),
            device_id: "dev_mac".into(),
            token: "nx_token".into(),
            client: "desktop/1".into(),
        };
        let signed = std::sync::Mutex::new(String::new());
        let headers = headers(&target, 1_764_842_400_000, &|message| {
            *signed.lock().expect("lock") = message.to_string();
            [9; 64]
        });
        let get = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
                .expect(name)
        };
        assert_eq!(get("authorization"), "Bearer nx_token");
        assert_eq!(get("x-nexus-device-id"), "dev_mac");
        assert_eq!(get("x-nexus-link-issued-at"), "2025-12-04T10:00:00.000Z");
        assert_eq!(get("x-nexus-link-proof"), auth::b64(&[9; 64]));
        assert_eq!(
            *signed.lock().expect("lock"),
            "nexus-link-gateway-v1\nhost\nhttps://gw.example\nc1\ndev_mac\n2025-12-04T10:00:00.000Z"
        );
    }

    #[test]
    fn jitter_is_half_to_the_whole_wait_and_retry_after_adds_up_to_five_seconds() {
        let wait = Duration::from_secs(8);
        for _ in 0..100 {
            let got = jitter(wait);
            assert!(got >= wait / 2 && got <= wait, "{got:?}");
            let later = after(Duration::from_secs(7));
            assert!(
                later >= Duration::from_secs(7) && later <= Duration::from_secs(12),
                "{later:?}"
            );
        }
    }

    #[test]
    fn refusals_and_closes_name_the_link_hosts_reason() {
        let refused = |status| DialError {
            status: Some(status),
            ..DialError::network("")
        };
        assert_eq!(dial_reason(&refused(401)), "signed_out");
        assert_eq!(dial_reason(&refused(403)), "revoked");
        assert_eq!(dial_reason(&refused(503)), "network");
        let proxy = DialError {
            proxy: true,
            ..DialError::network("")
        };
        assert_eq!(dial_reason(&proxy), "proxy");
        assert_eq!(close_reason(1000), "replaced");
        assert_eq!(close_reason(1008), "revoked");
        assert_eq!(close_reason(1012), "gateway_restart");
        assert_eq!(close_reason(1013), "network");
        // Only a refusal of this device for this computer: not a sign-out, and not a Gateway that is down.
        assert!(refuses_host(Some(403)) && refuses_host(Some(404)) && refuses_host(Some(409)));
        assert!(!refuses_host(Some(401)) && !refuses_host(Some(503)) && !refuses_host(None));
    }
}
