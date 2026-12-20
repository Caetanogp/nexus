//! The direct path: the same link on `ws://<addr>:<port>/v1/link`, with no Gateway at all. It listens on every
//! non-loopback private interface: RFC 1918 IPv4, 100.64.0.0/10 (Tailscale and carrier-grade NAT), IPv6 unique local
//! and link-local addresses. The port is the computer's own, chosen once at random and kept in its store. A peer that
//! does not finish the handshake gets nothing; at most 16 handshakes wait at once, and one address may start 10 a
//! minute. The interfaces are read again every minute, so a new network is served without a restart.
//!
//! The same port also speaks TLS (`wss://<addr>:<port>/v1/link`, LINK.md 10.9), for phones that refuse cleartext. The
//! listener peeks at the first byte of each connection without consuming it: `0x16` (a TLS handshake record) is a TLS
//! server handshake with this computer's self-signed certificate ([`crate::direct_tls`]), then the WebSocket upgrade
//! inside it; anything else is the plain upgrade. TLS adds no trust: the link's own handshake still authenticates both
//! ends. One deadline ([`channel::AUTH_DEADLINE`]) runs from the accept to an accepted link, TLS included.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

use crate::channel::{self, Accepted, Responder, Verifier};
use crate::direct_tls::Tls;

/// The path the listener answers on.
pub const PATH: &str = "/v1/link";
/// Handshakes that may wait at once.
pub const HALF_OPEN: usize = 16;
/// Handshakes one remote address may start in a minute.
pub const PER_ADDRESS: usize = 10;
/// How often the interfaces are read again.
const RESCAN: Duration = Duration::from_secs(60);
/// The ports a new choice comes from: the dynamic range.
const PORTS: std::ops::Range<u16> = 49_152..65_535;

/// Whether `ip` is one the listener serves: private, carrier-grade NAT, unique local or link-local, never loopback.
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// One address to listen on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Interface {
    pub name: String,
    pub ip: IpAddr,
    /// The IPv6 scope (interface index) of a link-local address; 0 otherwise.
    pub scope: u32,
}

impl Interface {
    fn link_local(&self) -> bool {
        matches!(self.ip, IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80)
    }

    fn socket(&self, port: u16) -> SocketAddr {
        match self.ip {
            IpAddr::V4(v4) => SocketAddr::from((v4, port)),
            IpAddr::V6(v6) => SocketAddr::V6(std::net::SocketAddrV6::new(
                v6,
                port,
                0,
                if self.link_local() { self.scope } else { 0 },
            )),
        }
    }

    /// The URL a phone dials: `ws://10.0.0.5:49200/v1/link`, `ws://[fd00::5]:49200/v1/link`, or a link-local one
    /// with its zone (`%25` and the interface name).
    pub fn url(&self, port: u16) -> String {
        match self.ip {
            IpAddr::V4(v4) => format!("ws://{v4}:{port}{PATH}"),
            IpAddr::V6(v6) if self.link_local() => format!("ws://[{v6}%25{}]:{port}{PATH}", self.name),
            IpAddr::V6(v6) => format!("ws://[{v6}]:{port}{PATH}"),
        }
    }
}

/// This computer's private addresses now. Empty where the system does not list them.
pub fn interfaces() -> Vec<Interface> {
    #[cfg(unix)]
    {
        use nix::net::if_::InterfaceFlags;
        let Ok(addresses) = nix::ifaddrs::getifaddrs() else {
            return Vec::new();
        };
        let mut found: Vec<Interface> = addresses
            .filter(|address| {
                address.flags.contains(InterfaceFlags::IFF_UP) && !address.flags.contains(InterfaceFlags::IFF_LOOPBACK)
            })
            .filter_map(|address| {
                let storage = address.address?;
                let (ip, scope) = if let Some(v4) = storage.as_sockaddr_in() {
                    (IpAddr::V4(v4.ip()), 0)
                } else {
                    let v6 = storage.as_sockaddr_in6()?;
                    (IpAddr::V6(v6.ip()), v6.scope_id())
                };
                private(ip).then(|| Interface {
                    name: address.interface_name.clone(),
                    ip,
                    scope,
                })
            })
            .collect();
        found.sort_by_key(|interface| (interface.ip.is_ipv6(), interface.ip));
        found.dedup();
        found
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

/// A new port from the dynamic range.
pub fn random_port() -> u16 {
    let mut bytes = [0u8; 2];
    let _ = getrandom::fill(&mut bytes);
    PORTS.start + u16::from_le_bytes(bytes) % (PORTS.end - PORTS.start)
}

/// Counts the handshakes each remote address started in the last minute.
#[derive(Default)]
struct Rate {
    started: HashMap<IpAddr, VecDeque<Instant>>,
}

impl Rate {
    fn allow(&mut self, ip: IpAddr, now: Instant) -> bool {
        self.started.retain(|_, times| {
            times
                .back()
                .is_some_and(|last| now.duration_since(*last) < Duration::from_secs(60))
        });
        let times = self.started.entry(ip).or_default();
        while times
            .front()
            .is_some_and(|first| now.duration_since(*first) >= Duration::from_secs(60))
        {
            times.pop_front();
        }
        if times.len() >= PER_ADDRESS {
            return false;
        }
        times.push_back(now);
        true
    }
}

/// What the listener needs from the computer.
pub trait Direct: Send + Sync + 'static {
    /// The computer's identity for a new link, or None while it takes no phone (signed out, Remote control off).
    fn responder(&self) -> Option<Responder>;
    /// Checks the phones that dial from `from`: an unknown device's directory reads are limited per address.
    fn verifier(&self, from: SocketAddr) -> Arc<dyn Verifier>;
    /// A phone linked directly.
    fn linked(&self, accepted: Accepted, from: SocketAddr);
}

/// Listens until `stop` turns true. `port` is the stored port; when another program holds it, a new one is chosen and
/// `chosen` is told, so the computer stores it. `urls` follows the addresses served (`ws://`). With `tls`, each port
/// also speaks TLS.
pub async fn run(
    direct: Arc<dyn Direct>,
    port: u16,
    chosen: Arc<dyn Fn(u16) + Send + Sync>,
    urls: watch::Sender<Vec<String>>,
    tls: Option<Tls>,
    stop: watch::Receiver<bool>,
) {
    let gate = Arc::new(Semaphore::new(HALF_OPEN));
    let rate = Arc::new(Mutex::new(Rate::default()));
    let mut port = port;
    let mut served: HashMap<Interface, tokio::task::AbortHandle> = HashMap::new();
    loop {
        let now = interfaces();
        served.retain(|interface, task| {
            let kept = now.contains(interface);
            if !kept {
                task.abort();
            }
            kept
        });
        let fresh: Vec<&Interface> = now
            .iter()
            .filter(|interface| !served.contains_key(*interface))
            .collect();
        for interface in fresh {
            let listener = match TcpListener::bind(interface.socket(port)).await {
                Ok(listener) => listener,
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && served.is_empty() => {
                    port = random_port();
                    chosen(port);
                    match TcpListener::bind(interface.socket(port)).await {
                        Ok(listener) => listener,
                        Err(_) => continue,
                    }
                }
                Err(_) => continue,
            };
            let limits = Limits {
                gate: gate.clone(),
                rate: rate.clone(),
            };
            let task = nexus_task::spawn(serve_limited(listener, direct.clone(), tls.clone(), limits));
            served.insert(interface.clone(), task.abort_handle());
        }
        let mut list: Vec<&Interface> = served.keys().collect();
        list.sort_by_key(|interface| (interface.ip.is_ipv6(), interface.ip));
        let list: Vec<String> = list.into_iter().map(|interface| interface.url(port)).collect();
        urls.send_if_modified(|current| {
            let changed = *current != list;
            *current = list;
            changed
        });
        tokio::select! {
            _ = tokio::time::sleep(RESCAN) => {}
            () = crate::stopped(&stop) => break,
        }
    }
    for task in served.values() {
        task.abort();
    }
}

/// The half-open gate and the per-address rate, shared by every address the computer listens on.
struct Limits {
    gate: Arc<Semaphore>,
    rate: Arc<Mutex<Rate>>,
}

/// Serves one bound listener, with limits of its own, until the task is dropped: what [`run`] does on each address.
/// For a listener [`run`] would not open (a test's loopback one).
pub async fn serve(listener: TcpListener, direct: Arc<dyn Direct>, tls: Option<Tls>) {
    let limits = Limits {
        gate: Arc::new(Semaphore::new(HALF_OPEN)),
        rate: Arc::new(Mutex::new(Rate::default())),
    };
    serve_limited(listener, direct, tls, limits).await;
}

async fn serve_limited(listener: TcpListener, direct: Arc<dyn Direct>, tls: Option<Tls>, limits: Limits) {
    loop {
        let Ok((stream, from)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let allowed = limits
            .rate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .allow(from.ip(), Instant::now());
        let Ok(permit) = limits.gate.clone().try_acquire_owned() else {
            continue;
        };
        if !allowed {
            continue;
        }
        let (direct, tls) = (direct.clone(), tls.clone());
        nexus_task::spawn(async move {
            let opened = handshake(stream, from, direct.as_ref(), tls.as_ref()).await;
            drop(permit);
            if let Some(opened) = opened {
                direct.linked(opened, from);
            }
        });
    }
}

// The callback's type is tungstenite's: its error is the whole HTTP response.
#[allow(clippy::result_large_err)]
fn only_link_path(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
    if request.uri().path() == PATH {
        Ok(response)
    } else {
        let mut refused = ErrorResponse::new(None);
        *refused.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::NOT_FOUND;
        Err(refused)
    }
}

/// The first byte of a TLS client: the record type of a handshake.
const TLS_HANDSHAKE: u8 = 0x16;

/// One connection, from its accept to an accepted link (or nothing), all within [`channel::AUTH_DEADLINE`].
async fn handshake(stream: TcpStream, from: SocketAddr, direct: &dyn Direct, tls: Option<&Tls>) -> Option<Accepted> {
    let _ = stream.set_nodelay(true);
    let responder = direct.responder()?;
    let verifier = direct.verifier(from);
    let opened = async {
        // Peeked, not read: the TLS handshake or the HTTP upgrade reads this byte again as its own.
        let mut first = [0u8; 1];
        if stream.peek(&mut first).await.ok()? == 0 {
            return None;
        }
        match tls {
            Some(tls) if first[0] == TLS_HANDSHAKE => {
                let stream = tls.acceptor().accept(stream).await.ok()?;
                upgrade_and_accept(stream, &responder, verifier.as_ref()).await
            }
            _ => upgrade_and_accept(stream, &responder, verifier.as_ref()).await,
        }
    };
    tokio::time::timeout(channel::AUTH_DEADLINE, opened).await.ok()?
}

/// The WebSocket upgrade on [`PATH`], then the link's handshake, on a plain or a TLS stream.
async fn upgrade_and_accept<S>(stream: S, responder: &Responder, verifier: &dyn Verifier) -> Option<Accepted>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let socket = tokio_tungstenite::accept_hdr_async(stream, only_link_path).await.ok()?;
    channel::accept(socket, responder, verifier).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loopback addresses: what [`private`] never serves.
    fn loopback() -> [IpAddr; 2] {
        [
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        ]
    }

    #[test]
    fn only_private_addresses_are_served() {
        for ip in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.1",
            "192.168.1.20",
            "100.64.0.1",
            "100.127.1.1",
        ] {
            assert!(private(ip.parse().expect("ip")), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "100.128.0.1", "100.63.0.1", "169.254.1.1"] {
            assert!(!private(ip.parse().expect("ip")), "{ip}");
        }
        for ip in ["fd00::1", "fc12::1", "fe80::1"] {
            assert!(private(ip.parse().expect("ip")), "{ip}");
        }
        for ip in ["2001:db8::1", "ff02::1"] {
            assert!(!private(ip.parse().expect("ip")), "{ip}");
        }
        assert!(loopback().iter().all(|ip| !private(*ip)));
    }

    #[test]
    fn urls_name_the_address_and_port() {
        let at = |ip: &str| Interface {
            name: "en0".into(),
            ip: ip.parse().expect("ip"),
            scope: 4,
        };
        assert_eq!(at("192.168.1.20").url(49200), "ws://192.168.1.20:49200/v1/link");
        assert_eq!(at("fd00::5").url(49200), "ws://[fd00::5]:49200/v1/link");
        assert_eq!(at("fe80::5").url(49200), "ws://[fe80::5%25en0]:49200/v1/link");
        assert!(PORTS.contains(&random_port()));
    }

    #[test]
    fn one_address_starts_ten_handshakes_a_minute() {
        let mut rate = Rate::default();
        let start = Instant::now();
        let ip: IpAddr = "10.0.0.9".parse().expect("ip");
        for _ in 0..PER_ADDRESS {
            assert!(rate.allow(ip, start));
        }
        assert!(!rate.allow(ip, start));
        assert!(rate.allow("10.0.0.10".parse().expect("ip"), start), "another address");
        assert!(rate.allow(ip, start + Duration::from_secs(61)), "a minute later");
    }
}
