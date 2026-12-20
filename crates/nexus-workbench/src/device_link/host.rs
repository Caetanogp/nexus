//! The link host of one computer: the Gateway host connection, the direct listener, the attached runs' socket, and the
//! phones linked now. It holds the computer's lock while it runs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_link::auth::{self, Binding};
use nexus_link::channel::{self, Accepted, Responder, Signer, Socket, Verifier};
use nexus_link::gateway::Relay;
use nexus_link::local::Hub;
use nexus_link::message::Bye;
use nexus_link::session::{Outbox, Sessions};
use serde_json::Value;
use tokio::sync::{Notify, watch};

use crate::Workbench;
use crate::computer::Info;
use crate::session_sync::control_loop::Performer;
use crate::session_sync::{Backend, Identity, LinkAccess};

/// How often the host reads who it is now: local reads and the cached directory, no Gateway call.
const REFRESH: Duration = Duration::from_secs(5);
/// How long the host waits on stop for its sessions' `bye{shutting_down}` to go out.
const BYE_GRACE: Duration = Duration::from_millis(200);
/// A wall clock that moves this much more than the monotonic one between two looks: the computer slept.
const SLEPT: Duration = Duration::from_secs(60);

/// What answers the phone on this computer.
pub(crate) trait Computer: Send + Sync + 'static {
    fn workbench(&self) -> &Workbench;
    /// The computer's id, name and generation.
    fn info(&self) -> BoxFuture<'_, Option<Info>>;
    /// Answers a computer request's body from `phone`: the reply JSON.
    fn request<'a>(&'a self, phone: &'a str, body: Value) -> BoxFuture<'a, Value>;
    /// What runs a command on this computer's own threads.
    fn performer(&self) -> Arc<dyn Performer>;
    /// The local thread this computer answers for synced `thread`, or None when it is another run's: the host then hands
    /// the message to the attached run that owns it. A CLI run hosting the link answers only its own thread, though its
    /// store (the CLI's shared session log) holds every run's.
    fn owns(&self, identity: &Identity, thread: &str) -> Option<String>;
    /// Whether this host hands the link over when a process that answers requests wants it: a CLI run does.
    fn yields(&self) -> bool {
        false
    }
    /// The capabilities `hello` names.
    fn capabilities(&self) -> Vec<String>;
    /// Reads the mailbox's waiting commands once and runs them: at start, on wake and on each host (re)connect.
    fn drain(&self) -> BoxFuture<'_, ()>;
    /// Once the host holds the lock, before it serves.
    fn started(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    /// Whether this computer's device is its runner device, which vouches for the devices of the runs it carries
    /// (`machine.rs`): a computer that answers requests is.
    fn vouches(&self) -> bool {
        false
    }
    /// Gateway refused this device the computer's host route (`nexus_link::gateway::Host::refused`).
    fn refused(&self) {}
    /// Whether this computer's store lists the old session copies of the computer it hosts: false for a CLI run that
    /// hosts the desktop app's computer (`serve::delete_old_copies`).
    fn keeps_old_copies(&self) -> bool {
        true
    }
}

/// Who the computer is now.
#[derive(Clone)]
pub(super) struct State {
    pub backend: Arc<dyn Backend>,
    pub access: LinkAccess,
    pub device: String,
    pub info: Info,
    /// The person's Remote control switch is on here.
    pub switch: bool,
    /// Remote control is on and the content policy allows it.
    pub enabled: bool,
    /// The directory refused this computer: it is not one of the person's trusted devices now.
    pub untrusted: bool,
}

/// Why the host does not know who the computer is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Absent {
    /// No account, sync off here, or no link access: the person must sign in.
    SignedOut,
    /// Gateway did not answer the check of this computer's device in time, or failed it: a network problem, not a
    /// sign-out. The host tries again on its next refresh.
    Unreachable,
}

impl Absent {
    /// The link state's reason (`state.rs`).
    fn reason(self) -> &'static str {
        match self {
            Absent::SignedOut => "signed_out",
            Absent::Unreachable => "network",
        }
    }
}

/// How long the host waits for Gateway's check of this computer's device.
const DEVICE_WAIT: Duration = Duration::from_secs(10);

/// This computer's device id from `check`, or [`Absent::Unreachable`] when it fails or takes longer than `wait`.
pub(super) async fn device_or_unreachable<E>(
    check: impl std::future::Future<Output = Result<String, E>>,
    wait: Duration,
) -> Result<String, Absent> {
    match tokio::time::timeout(wait, check).await {
        Ok(Ok(device)) => Ok(device),
        Ok(Err(_)) | Err(_) => Err(Absent::Unreachable),
    }
}

/// The `bye` linked phones get when who the computer is changes from `before` to `after`. None: they stay linked.
pub(super) fn ended(before: Option<&State>, after: Result<&State, Absent>) -> Option<Bye> {
    match (before, after) {
        (Some(before), Ok(after)) if before.backend.identity() != after.backend.identity() => Some(Bye::SignedOut),
        (Some(before), Ok(after)) if !before.untrusted && after.untrusted => Some(Bye::Revoked),
        (Some(before), Ok(after)) if before.enabled && !after.enabled => Some(if after.switch {
            Bye::Policy
        } else {
            Bye::RemoteControlOff
        }),
        (Some(_), Err(Absent::SignedOut)) => Some(Bye::SignedOut),
        // Not a sign-out: the phones show the computer offline and dial again, and link once Gateway answers.
        (Some(_), Err(Absent::Unreachable)) => Some(Bye::ShuttingDown),
        _ => None,
    }
}

/// Whether the direct listener runs: the computer takes phones now, and the person turned on the same-network path.
fn listens(state: Option<&State>, same_network: bool) -> bool {
    same_network && state.is_some_and(|state| state.enabled)
}

pub(crate) struct Host {
    pub(super) computer: Arc<dyn Computer>,
    pub(super) hub: Arc<Hub>,
    pub(super) peers: Mutex<HashMap<u64, Outbox>>,
    pub(super) sessions: Arc<Sessions>,
    next: AtomicU64,
    state: Mutex<Result<State, Absent>>,
    pub(super) urls: watch::Receiver<Vec<String>>,
    urls_sender: watch::Sender<Vec<String>>,
    /// The pin of the direct listener's certificate, once it serves TLS (LINK.md 10.9).
    tls_pin: Mutex<Option<String>>,
    drain: Notify,
    /// Where the Gateway host connection stands.
    relay: Mutex<Relay>,
    /// The state last written for the panel, `nexus devices serve` and the runs' footer.
    shown: Mutex<Option<super::state::LinkState>>,
    dir: Mutex<Option<PathBuf>>,
    /// Whether the direct listener runs now ([`listens`]).
    listening: watch::Sender<bool>,
}

/// How a host's run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// Stopped, or a part of it failed.
    Stopped,
    /// A process that answers requests wanted the lock: this run handed it over.
    Yielded,
}

impl Host {
    pub(crate) fn new(computer: Arc<dyn Computer>) -> Arc<Host> {
        let (urls_sender, urls) = watch::channel(Vec::new());
        Arc::new(Host {
            computer,
            hub: Arc::new(Hub::default()),
            peers: Mutex::new(HashMap::new()),
            sessions: Arc::new(Sessions::default()),
            next: AtomicU64::new(0),
            state: Mutex::new(Err(Absent::SignedOut)),
            urls,
            urls_sender,
            tls_pin: Mutex::new(None),
            drain: Notify::new(),
            relay: Mutex::new(Relay::Idle),
            shown: Mutex::new(None),
            dir: Mutex::new(None),
            listening: watch::channel(false).0,
        })
    }

    pub(super) fn state(&self) -> Option<State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).clone().ok()
    }

    /// Sets who the computer is, for a test of the link state.
    #[cfg(test)]
    pub(super) fn set_state(&self, state: Result<State, Absent>) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = state;
    }

    pub(super) fn next_peer(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Who the computer is now, from local reads and the cached directory.
    async fn read_state(&self) -> Result<State, Absent> {
        let wb = self.computer.workbench();
        let backend = wb.inner.host.session_sync().ok_or(Absent::SignedOut)?;
        if !wb.persistent() || !backend.supports_control() || !wb.sync_current(backend.as_ref()) {
            return Err(Absent::SignedOut);
        }
        let access = backend.link_access().ok_or(Absent::SignedOut)?;
        let device = device_or_unreachable(backend.link_device(), DEVICE_WAIT).await?;
        let info = self.computer.info().await.ok_or(Absent::SignedOut)?;
        let (identity, trust) = (backend.identity(), backend.device_trust());
        let switch = wb.store().control_enabled_in(identity, trust).unwrap_or(false);
        let enabled = switch && wb.control_policy_allows(backend.as_ref()).await;
        let untrusted = backend.control_hindrance().is_some();
        Ok(State {
            backend,
            access,
            device,
            info,
            switch,
            enabled,
            untrusted,
        })
    }

    /// The identity the link offers a phone now. None while this computer takes no phone.
    pub(super) fn responder(&self) -> Option<Responder> {
        let state = self.state().filter(|state| state.enabled)?;
        let backend = state.backend.clone();
        let sign: Signer = Arc::new(move |message: &[u8]| backend.link_sign(message).unwrap_or([0; 64]));
        Some(Responder {
            binding: Binding {
                gateway_origin: auth::origin(&state.access.gateway),
                tenant_id: state.access.tenant_id,
                person_id: state.access.person_id,
                computer_id: state.info.computer_id,
            },
            device: state.device,
            sign,
        })
    }

    /// Ends every linked phone's session on purpose: `bye{reason}` and its close code.
    pub(super) fn close_all(&self, reason: Bye) {
        let peers: Vec<Outbox> = self
            .peers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
            .map(|(_, outbox)| outbox)
            .collect();
        for outbox in peers {
            outbox.close(reason);
        }
    }

    /// The link host's state now, from who the computer is, the relay and the direct listener.
    pub(super) fn link_state(&self) -> super::state::LinkState {
        use super::state::LinkState;
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let state = match state {
            Ok(state) => state,
            Err(absent) => return LinkState::error(absent.reason()),
        };
        if state.untrusted {
            return LinkState::error("revoked");
        }
        if !state.switch {
            return LinkState::error("remote_control_off");
        }
        if !state.enabled {
            return LinkState::error("policy");
        }
        let relay = *self.relay.lock().unwrap_or_else(|p| p.into_inner());
        let direct = !self.urls.borrow().is_empty();
        let phones = self.peers.lock().unwrap_or_else(|p| p.into_inner()).len();
        match relay {
            Relay::Up => LinkState::ready(phones, true, direct),
            // Access ended, or another host took the relay: phones on this network could still link, but the person
            // needs to know.
            Relay::Down(reason @ ("signed_out" | "revoked" | "replaced")) => LinkState::error(reason),
            _ if direct => LinkState::ready(phones, false, true),
            Relay::Down(reason) => LinkState::error(reason),
            Relay::Idle | Relay::Connecting => LinkState::Connecting,
        }
    }

    /// Writes the state when it changed, for the readers in other processes.
    pub(super) fn show(&self) {
        let now = self.link_state();
        let mut shown = self.shown.lock().unwrap_or_else(|p| p.into_inner());
        if shown.as_ref() == Some(&now) {
            return;
        }
        if let Some(dir) = self.dir.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            super::state::write(dir, &now);
        }
        *shown = Some(now);
    }

    /// Runs the host until `stop`, or until a process that answers requests wants the lock of a host that yields. The
    /// caller holds the computer's lock in `dir`.
    pub(crate) async fn run(self: Arc<Self>, dir: PathBuf, stop: watch::Receiver<bool>) -> Ended {
        *self.dir.lock().unwrap_or_else(|p| p.into_inner()) = Some(dir.clone());
        self.state_once().await;
        self.show();
        // The desktop app's consent goes to its link folder at once when it changes, not at the next refresh: a phone
        // must not reach `nexus devices serve` with a consent the person took back here a moment before quitting.
        let consent_changed = Arc::new(Notify::new());
        if self.computer.vouches() {
            let wake = consent_changed.clone();
            let watched = self
                .computer
                .workbench()
                .store()
                .watch_consent(Some(Box::new(move || wake.notify_one())));
            if let Err(error) = watched {
                eprintln!("nexus-workbench: device link: this computer's consent is not watched: {error}");
            }
        }
        self.keep_consent(&dir);
        self.computer.started().await;
        let refresh = async {
            loop {
                tokio::select! {
                    () = tokio::time::sleep(REFRESH) => {}
                    () = consent_changed.notified() => {}
                }
                self.state_once().await;
                self.show();
                self.keep_consent(&dir);
            }
        };
        let sleeping = async {
            loop {
                // The app's will-sleep notice, through the host's socket (`will_sleep`).
                self.hub.sleep_noticed().await;
                // The phones learn why the link ends, and dial again once this computer wakes.
                self.close_all(Bye::ComputerSleeping);
            }
        };
        let gateway = nexus_link::gateway::run(
            Arc::new(GatewayLeg(self.clone())),
            stop.clone(),
            nexus_link::gateway::Waits::default(),
        );
        // The session server's socket (`serve.rs`): it dials only after the person's yes here. Beside it, Gateway's
        // record of this device's answer, read for each account for the question (`serve::ask_gateway`), and the deletion of
        // old session copies there (`serve::delete_old_copies`).
        let serve = async {
            let socket = nexus_link::serve::run(
                Arc::new(super::serve::ServeLeg::new(self.clone())),
                stop.clone(),
                nexus_link::gateway::Waits::default(),
            );
            futures::join!(
                socket,
                super::serve::ask_gateway(self.clone()),
                super::serve::delete_old_copies(self.clone())
            );
        };
        let direct = self.clone().direct(stop.clone());
        let hub = self.clone().serve_hub(dir.clone(), stop.clone());
        let drains = async {
            // Once at start, then on wake and on each host connection.
            self.drain.notify_one();
            loop {
                self.drain.notified().await;
                self.computer.drain().await;
            }
        };
        let wakes = async {
            loop {
                if slept_through(REFRESH * 6).await {
                    self.drain.notify_one();
                }
            }
        };
        let wanted = async {
            if !self.computer.yields() {
                std::future::pending::<()>().await;
            }
            self.hub.wanted().await;
        };
        let ended = tokio::select! {
            () = nexus_link::stopped(&stop) => Ended::Stopped,
            () = refresh => Ended::Stopped,
            () = gateway => Ended::Stopped,
            () = serve => Ended::Stopped,
            () = direct => Ended::Stopped,
            () = hub => Ended::Stopped,
            () = drains => Ended::Stopped,
            () = wakes => Ended::Stopped,
            () = sleeping => Ended::Stopped,
            () = wanted => Ended::Yielded,
        };
        if self.computer.vouches() {
            let _ = self.computer.workbench().store().watch_consent(None);
            // The consent as it is when this host stops: what `nexus devices serve` reads until the desktop app is back.
            self.keep_consent(&dir);
        }
        let linked = !self.peers.lock().unwrap_or_else(|p| p.into_inner()).is_empty();
        // Stopping, or handing the link to a process that answers requests: the phones dial again and reach it.
        self.close_all(Bye::ShuttingDown);
        if linked {
            // A moment for each session's `bye` to go out before the process ends.
            tokio::time::sleep(BYE_GRACE).await;
        }
        super::state::write(&dir, &super::state::LinkState::Off);
        ended
    }

    /// A computer that vouches (the desktop app's) writes its consent to its link folder `dir`, for `nexus devices
    /// serve` to read while it hosts this computer (`consent_snapshot.rs`).
    fn keep_consent(&self, dir: &std::path::Path) {
        if let Some(state) = self.state().filter(|_| self.computer.vouches()) {
            super::consent_snapshot::keep(self.computer.workbench(), dir, &state);
        }
    }

    async fn state_once(&self) {
        let next = self.read_state().await;
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let ended = ended(state.as_ref().ok(), next.as_ref().map_err(|absent| *absent));
        let listening = listens(next.as_ref().ok(), self.computer.workbench().same_network());
        *state = next;
        drop(state);
        self.listening
            .send_if_modified(|now| std::mem::replace(now, listening) != listening);
        if let Some(reason) = ended {
            // Another account, Remote control turned off, or a policy that keeps content here: no phone stays linked.
            self.close_all(reason);
        }
    }

    /// Runs the direct listener while [`listens`] says so, and stops it when it does not: a computer with Remote control
    /// or the same-network path off opens no port, and phones reach it through the relay.
    async fn direct(self: Arc<Self>, stop: watch::Receiver<bool>) {
        // Whether `listening` came to `want`; false once the host is gone. No guard outlives it.
        async fn until(listening: &mut watch::Receiver<bool>, want: bool) -> bool {
            listening.wait_for(|on| *on == want).await.is_ok()
        }
        let mut enabled = self.listening.subscribe();
        loop {
            tokio::select! {
                on = until(&mut enabled, true) => if !on { return },
                () = nexus_link::stopped(&stop) => return,
            }
            let (off, listening) = watch::channel(false);
            let listener = self.clone().listen(listening);
            tokio::pin!(listener);
            tokio::select! {
                () = &mut listener => {}
                _ = until(&mut enabled, false) => {
                    let _ = off.send(true);
                    listener.await;
                }
                () = nexus_link::stopped(&stop) => {
                    let _ = off.send(true);
                    listener.await;
                }
            }
            self.urls_sender
                .send_if_modified(|urls| !std::mem::take(urls).is_empty());
            self.show();
        }
    }

    async fn listen(self: Arc<Self>, stop: watch::Receiver<bool>) {
        let wb = self.computer.workbench().clone();
        let stored = wb
            .store()
            .link_setting(super::PORT_KEY)
            .ok()
            .flatten()
            .and_then(|port| port.parse::<u16>().ok());
        let port = match stored {
            Some(port) => port,
            None => {
                let port = nexus_link::direct::random_port();
                let _ = wb.store().set_link_setting(super::PORT_KEY, &port.to_string());
                port
            }
        };
        let chosen_wb = wb.clone();
        let chosen: Arc<dyn Fn(u16) + Send + Sync> = Arc::new(move |port: u16| {
            let _ = chosen_wb.store().set_link_setting(super::PORT_KEY, &port.to_string());
        });
        let tls = self.direct_tls().await;
        *self.tls_pin.lock().unwrap_or_else(|p| p.into_inner()) = tls.as_ref().map(|tls| tls.pin().to_string());
        nexus_link::direct::run(
            Arc::new(DirectLeg(self.clone())),
            port,
            chosen,
            self.urls_sender.clone(),
            tls,
            stop,
        )
        .await;
    }

    /// The direct listener's TLS: the certificate kept in the link folder, made there on first use. None when it cannot
    /// be read or made: the listener then speaks plain WebSocket only, and `hello` names no `directTls`.
    async fn direct_tls(&self) -> Option<nexus_link::direct_tls::Tls> {
        let dir = self.dir.lock().unwrap_or_else(|p| p.into_inner()).clone()?;
        let made = nexus_task::spawn_blocking(move || nexus_link::direct_tls::Tls::load_or_create(&dir)).await;
        match made {
            Ok(Ok(tls)) => Some(tls),
            Ok(Err(error)) => {
                eprintln!("nexus-workbench: device link: the direct path serves no TLS: {error}");
                None
            }
            Err(_) => None,
        }
    }

    /// The `hello` for a phone linked now: who this computer is, and the direct path's addresses, plain and over TLS.
    pub(super) fn hello(&self, state: &State) -> nexus_link::message::Hello {
        let direct = self.urls.borrow().clone();
        let pin = self.tls_pin.lock().unwrap_or_else(|p| p.into_inner()).clone();
        nexus_link::message::Hello {
            name: state.info.name.clone(),
            generation: state.info.generation,
            capabilities: self.computer.capabilities(),
            direct_tls: pin.and_then(|pin| nexus_link::message::DirectTls::beside(&pin, &direct)),
            direct,
            server_time: nexus_link::auth::rfc3339(state.backend.control_now()),
            ..nexus_link::message::Hello::default()
        }
    }

    /// Sets what the direct listener would serve, for a test of the `hello`.
    #[cfg(test)]
    pub(super) fn serving(&self, urls: Vec<String>, pin: Option<String>) {
        self.urls_sender.send_replace(urls);
        *self.tls_pin.lock().unwrap_or_else(|p| p.into_inner()) = pin;
    }

    #[cfg(unix)]
    async fn serve_hub(self: Arc<Self>, dir: PathBuf, stop: watch::Receiver<bool>) {
        let host = self.clone();
        // An attached run's answer waits for room in the phone's session, and the run's next line waits for it: nothing
        // is dropped. A session stuck that long is let go; the phone dials again and re-watches from what it has.
        let reply: nexus_link::local::Reply = Arc::new(move |peer, message| {
            let host = host.clone();
            Box::pin(async move {
                let outbox = host.peers.lock().unwrap_or_else(|p| p.into_inner()).get(&peer).cloned();
                let Some(outbox) = outbox else { return };
                if tokio::time::timeout(super::SEND_WAIT, outbox.send(message))
                    .await
                    .is_err()
                {
                    host.peers.lock().unwrap_or_else(|p| p.into_inner()).remove(&peer);
                    outbox.close(Bye::Protocol);
                }
            })
        });
        if let Err(error) = self.hub.clone().serve(&dir, reply, stop).await {
            eprintln!("nexus-workbench: device link: other runs cannot attach: {error}");
        }
        std::future::pending::<()>().await;
    }

    #[cfg(not(unix))]
    async fn serve_hub(self: Arc<Self>, _dir: PathBuf, _stop: watch::Receiver<bool>) {
        std::future::pending::<()>().await;
    }

    /// Runs the link's handshake on a socket that came from `source`, then serves the phone.
    pub(super) async fn accept<S: Socket>(self: Arc<Self>, socket: S, source: String) {
        let Some(responder) = self.responder() else {
            return;
        };
        let verifier = PhoneCheck(self.clone(), source);
        if let Ok(accepted) = channel::accept(socket, &responder, &verifier).await {
            self.serve_peer(accepted).await;
        }
    }
}

/// Waits about `every`, and says whether the wall clock moved a minute more than the monotonic one: a sleep.
async fn slept_through(every: Duration) -> bool {
    let (wall, monotonic) = (std::time::SystemTime::now(), std::time::Instant::now());
    tokio::time::sleep(every).await;
    let walled = std::time::SystemTime::now().duration_since(wall).unwrap_or_default();
    walled.saturating_sub(monotonic.elapsed()) >= SLEPT
}

/// Whether a phone may finish the identity step: one of the person's verified holders. Whether it may control this
/// computer is the link's next check ([`Host::admits`]), so a holder without a grant here hears `not_allowed` inside
/// the link. The source (an address, or a relay stream) limits how often an unknown device makes the directory be read.
struct PhoneCheck(Arc<Host>, String);

impl Verifier for PhoneCheck {
    fn phone<'a>(&'a self, device: &'a str) -> BoxFuture<'a, Option<[u8; 32]>> {
        Box::pin(async move { self.0.phone_key(device, Some(&self.1)).await })
    }
}

impl Host {
    /// The phone's signing key when it is one of the person's verified holders now. `source` is where a new link came
    /// from; a linked phone's recheck has none.
    pub(super) async fn phone_key(&self, device: &str, source: Option<&str>) -> Option<[u8; 32]> {
        let state = self.state().filter(|state| state.enabled)?;
        state.backend.link_phone(device, source).await
    }

    /// Why a verified holder may not control this computer now, or None when it may: no grant given here
    /// ([`Bye::NotAllowed`], and the computer asks the person), or a browser while the organization keeps sessions out
    /// of browsers ([`Bye::Policy`]). `client`: what the device said it is in its `auth`.
    pub(super) async fn admits(&self, state: &State, device: &str, client: Option<&str>) -> Option<Bye> {
        let wb = self.computer.workbench();
        let (identity, trust) = (state.backend.identity(), state.backend.device_trust());
        if client.is_some() {
            // Kept so a browser stays one here, even if it stops saying so.
            let _ = wb.store().control_note_client(identity, device, client);
        }
        let granted = wb.store().control_allows_in(identity, trust, device).unwrap_or(false);
        if !granted {
            wb.control_asked(state.backend.as_ref(), device, client);
            return Some(Bye::NotAllowed);
        }
        if !wb.controller_kind_allowed(state.backend.as_ref(), device, client).await {
            return Some(Bye::Policy);
        }
        None
    }
}

/// The Gateway host connection's view of the host.
struct GatewayLeg(Arc<Host>);

impl nexus_link::gateway::Host for GatewayLeg {
    fn target(&self) -> Option<nexus_link::gateway::Target> {
        let state = self.0.state().filter(|state| state.enabled)?;
        Some(nexus_link::gateway::Target {
            gateway: state.access.gateway,
            computer_id: state.info.computer_id,
            device_id: state.device,
            token: state.access.token,
            client: state.access.client,
        })
    }

    fn now_ms(&self) -> i64 {
        self.0
            .state()
            .map(|state| state.backend.control_now())
            .unwrap_or_else(crate::now_ms)
    }

    fn sign(&self, message: &str) -> [u8; 64] {
        self.0
            .state()
            .and_then(|state| state.backend.link_sign(message.as_bytes()))
            .unwrap_or([0; 64])
    }

    fn relay(&self, relay: Relay) {
        *self.0.relay.lock().unwrap_or_else(|p| p.into_inner()) = relay;
        if relay == Relay::Up {
            self.0.drain.notify_one();
        }
        self.0.show();
    }

    fn stream(&self, socket: nexus_link::dial::Socket, device: Option<String>) {
        // Gateway names the device each relay stream is for: its own source.
        let source = format!("relay:{}", device.unwrap_or_default());
        nexus_task::spawn(self.0.clone().accept(socket, source));
    }

    fn refused(&self) {
        self.0.computer.refused();
    }
}

/// The direct listener's view of the host.
struct DirectLeg(Arc<Host>);

impl nexus_link::direct::Direct for DirectLeg {
    fn responder(&self) -> Option<Responder> {
        self.0.responder()
    }

    fn verifier(&self, from: std::net::SocketAddr) -> Arc<dyn Verifier> {
        Arc::new(PhoneCheck(self.0.clone(), format!("direct:{}", from.ip())))
    }

    fn linked(&self, accepted: Accepted, _from: std::net::SocketAddr) {
        nexus_task::spawn(self.0.clone().serve_peer(accepted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_short_wait_is_no_sleep() {
        assert!(!slept_through(Duration::from_millis(5)).await);
    }
}
