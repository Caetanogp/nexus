//! Who runs the link host: a computer that answers requests ([`Api::run_device_link_until_shutdown`]), or a single
//! `nexus claude` / `nexus codex` run ([`Workbench::run_thread_link`]) that attaches to its computer's host, or hosts
//! the link itself when none runs.

#[cfg(unix)]
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_link::local::Offer;
#[cfg(unix)]
use nexus_link::local::Serving;
#[cfg(unix)]
use nexus_link::message::{CommandState, Message};
#[cfg(unix)]
use nexus_link::serve_message::{Down, Up};
use serde_json::Value;
#[cfg(unix)]
use tokio::sync::mpsc;
use tokio::sync::watch;

use super::host::{Computer, Ended, Host};
use super::leasing::Leasing;
use crate::Workbench;
use crate::api::Api;
use crate::computer::Info;
use crate::session_sync::control::OwnedDesktop;
use crate::session_sync::control_loop::Performer;
use crate::session_sync::{Backend, Identity};

/// How long a process that is not the host waits before it tries again.
const AGAIN: Duration = Duration::from_secs(5);
/// The longest a stopped run waits for Gateway to take its last lease. Past it, the lease lapses on its own.
const END_LEASE: Duration = Duration::from_secs(5);
/// After handing the host over, a run only attaches for this long, so the process that wanted the lock gets it.
const HANDED_OVER: Duration = Duration::from_secs(30);
/// How long a process that answers requests keeps trying for the lock after it asked a run to hand it over.
#[cfg(unix)]
const TAKE_OVER: Duration = Duration::from_secs(5);
/// The capabilities a computer that answers requests offers, as its signed presence names them.
pub(super) const CAPABILITIES: [&str; 4] = ["changes", "projects", "settings", "start"];

/// A computer that answers requests: the desktop app, its service, `nexus-host`, `nexus devices serve`.
pub(super) struct Answering(pub(super) Api);

impl Computer for Answering {
    fn workbench(&self) -> &Workbench {
        self.0.workbench()
    }

    fn info(&self) -> BoxFuture<'_, Option<Info>> {
        Box::pin(async move { self.0.computer_info().await.ok() })
    }

    fn request<'a>(&'a self, phone: &'a str, body: Value) -> BoxFuture<'a, Value> {
        Box::pin(self.0.link_request(phone, body))
    }

    fn performer(&self) -> Arc<dyn Performer> {
        Arc::new(OwnedDesktop(self.0.workbench().clone()))
    }

    /// Every session in this computer's own store is its own, except one `nexus devices serve` started under the
    /// desktop app's computer: that one stays the desktop's (`desktop_sessions.rs`).
    fn owns(&self, identity: &Identity, thread: &str) -> Option<String> {
        let wb = self.0.workbench();
        let target = wb.store().control_by_sync(identity, thread).ok().flatten()?;
        (!wb.desktop_holds(identity, &target.local)).then_some(target.local)
    }

    fn capabilities(&self) -> Vec<String> {
        CAPABILITIES.iter().map(|capability| capability.to_string()).collect()
    }

    /// Renews the leases first: Gateway lists and hands out a waiting command only while this computer's lease is on.
    fn drain(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.workbench().control_sessions_once())
    }

    fn vouches(&self) -> bool {
        true
    }
}

impl Api {
    /// Hosts this computer's device link until the workbench shuts down, while this process holds the computer's lock.
    /// Another process that holds it (the desktop app beside its service) leaves this one waiting.
    ///
    /// With [`crate::Config::desktop_link`] (`nexus devices serve`), while the desktop app does not run and a CLI run
    /// kept its computer for this account, the service hosts the desktop's computer instead (`away.rs`).
    pub async fn run_device_link_until_shutdown(&self) {
        let wb = self.workbench().clone();
        let Some(dir) = wb.link_dir() else { return };
        let stop = wb.inner.session_sync_stop.subscribe();
        let mut handed_over: Option<tokio::time::Instant> = None;
        loop {
            if *stop.borrow() {
                return;
            }
            if let Some((machine, desktop)) = self.desktop_to_host(handed_over)
                && let Some(ended) = self.host_desktop_away(machine, &desktop, &stop).await
            {
                if ended == Ended::Yielded {
                    // The desktop app took its computer back: its host runs before this one looks again.
                    handed_over = Some(tokio::time::Instant::now());
                }
                continue;
            }
            if let Some(lock) = take_lock(&dir).await {
                let moved = self.host_own(&dir, &stop, handed_over).await;
                drop(lock);
                if !moved {
                    return;
                }
                continue;
            }
            tokio::select! {
                _ = tokio::time::sleep(AGAIN * 2) => {}
                () = nexus_link::stopped(&stop) => return,
            }
        }
    }

    /// The desktop's computer to host now, unless the desktop app took it back less than [`HANDED_OVER`] ago.
    fn desktop_to_host(&self, handed_over: Option<tokio::time::Instant>) -> Option<(Offer, PathBuf)> {
        handed_over
            .is_none_or(|at| at.elapsed() >= HANDED_OVER)
            .then(|| self.desktop_away())
            .flatten()
    }

    /// Hosts this computer's own link from `dir` until `stop`, or until the desktop's computer may be hosted. That
    /// needs two looks in a row, [`AGAIN`] apart: the desktop app quit at least that long ago, and a restart of the
    /// desktop app does not make the link flap. True when the service moves to the desktop's computer.
    async fn host_own(
        &self,
        dir: &std::path::Path,
        stop: &watch::Receiver<bool>,
        handed_over: Option<tokio::time::Instant>,
    ) -> bool {
        let (stepped_down, hosting) = watch::channel(false);
        let hosted = Host::new(Arc::new(Answering(self.clone()))).run(dir.to_path_buf(), hosting);
        tokio::pin!(hosted);
        let watched = async {
            let mut away = false;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(AGAIN) => {}
                    () = nexus_link::stopped(stop) => return false,
                }
                let now = self.desktop_to_host(handed_over).is_some();
                if away && now {
                    return true;
                }
                away = now;
            }
        };
        // Beside it, the sessions this service started under the desktop's computer go back to the desktop app's host.
        let moved = tokio::select! {
            _ = &mut hosted => return false,
            moved = watched => moved,
            () = self.hand_back(stop) => false,
        };
        // The host sees `stepped_down` and says goodbye to its phones.
        let _ = stepped_down.send(true);
        hosted.await;
        moved
    }
}

/// The computer's lock for a process that answers requests. When a CLI run hosts the link, it is asked to hand it over
/// (it then attaches as a run), and the lock is tried again for a few seconds.
async fn take_lock(dir: &std::path::Path) -> Option<nexus_link::local::Lock> {
    if let Ok(Some(lock)) = nexus_link::local::try_lock(dir) {
        return Some(lock);
    }
    #[cfg(unix)]
    if nexus_link::local::want(dir).await.is_ok() {
        let until = tokio::time::Instant::now() + TAKE_OVER;
        while tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if let Ok(Some(lock)) = nexus_link::local::try_lock(dir) {
                return Some(lock);
            }
        }
    }
    None
}

/// A `nexus claude` or `nexus codex` run that hosts its computer's link: it answers its own thread, and the other runs
/// attach to it. It starts no session: a request is refused with how to start one. It hands the link over when
/// `nexus devices serve` wants it.
pub(super) struct ThreadRun {
    pub(super) wb: Workbench,
    pub(super) performer: Arc<dyn Performer>,
    pub(super) local: String,
    /// The run's synced thread: the only one it answers, though the CLI's shared session log holds every run's.
    pub(super) sync_id: String,
    /// The computer's store (`nexus devices serve`'s), for its id and name.
    pub(super) computer: PathBuf,
    /// The desktop app's computer this run hosts the link under, its device vouched for there (`machine.rs`). None:
    /// the CLI's own computer.
    pub(super) machine: Option<Offer>,
    /// Gateway refused this device the desktop's computer: the run stops hosting it.
    pub(super) void: tokio::sync::Notify,
    /// The run's part in its computer's lease, which it ends when it stops as the computer's last live run. Shared by
    /// the run's tries.
    pub(super) leasing: Arc<Leasing>,
}

impl ThreadRun {
    fn backend(&self) -> Option<Arc<dyn Backend>> {
        self.wb
            .inner
            .host
            .session_sync()
            .filter(|backend| self.wb.sync_current(backend.as_ref()))
    }
}

impl Computer for ThreadRun {
    fn workbench(&self) -> &Workbench {
        &self.wb
    }

    fn info(&self) -> BoxFuture<'_, Option<Info>> {
        Box::pin(async move {
            let backend = self.backend()?;
            if let Some(machine) = &self.machine {
                return Some(super::machine::info(machine));
            }
            let identity = backend.identity();
            let store = crate::store::Store::open(&self.computer).ok()?;
            store.computer_info(&identity.scope, &identity.user).ok()
        })
    }

    fn request<'a>(&'a self, _phone: &'a str, body: Value) -> BoxFuture<'a, Value> {
        Box::pin(async move {
            crate::computer::link_request::refusal_reply(
                &body,
                "unavailable",
                "To start sessions here from your phone, run `nexus devices serve` on this computer.",
            )
        })
    }

    fn performer(&self) -> Arc<dyn Performer> {
        self.performer.clone()
    }

    /// Only this run's thread: another run's, in the same session log, belongs to that run's agent.
    fn owns(&self, _identity: &Identity, thread: &str) -> Option<String> {
        (thread == self.sync_id).then(|| self.local.clone())
    }

    fn yields(&self) -> bool {
        true
    }

    fn capabilities(&self) -> Vec<String> {
        Vec::new()
    }

    fn drain(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Some(backend) = self.backend() else { return };
            let Ok(Some(target)) = self.wb.store().sync_target(&self.local) else {
                return;
            };
            let (identity, trust) = (backend.identity(), backend.device_trust());
            // Bound first: the store's guard is not held across the policy read.
            let switch = self.wb.store().control_enabled_in(identity, trust).unwrap_or(false);
            let on = switch && self.performer.ready() && self.wb.control_policy_allows(backend.as_ref()).await;
            // Gateway lists and hands out a waiting command only while the computer's lease is on: publish it first.
            if on {
                match backend.control_lease(&target.sync_id, true).await {
                    Ok(()) => self.leasing.leased(),
                    Err(_) => eprintln!(
                        "nexus-workbench: device link: the control lease was not published; the drain may find nothing"
                    ),
                }
            }
            self.wb
                .control_commands_once(backend.as_ref(), on, Some(&target.sync_id), self.performer.as_ref())
                .await;
        })
    }

    fn refused(&self) {
        if self.machine.is_some() {
            self.void.notify_one();
        }
    }

    fn keeps_old_copies(&self) -> bool {
        self.machine.is_none()
    }

    /// The computer's signed record, once: Gateway's host route needs the computer listed. The desktop's computer is
    /// listed by its runner device.
    fn started(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if self.machine.is_some() {
                return;
            }
            let Some(backend) = self.backend() else { return };
            let Some(info) = self.info().await else { return };
            let (identity, trust) = (backend.identity(), backend.device_trust());
            let on = self.wb.store().control_enabled_in(identity, trust).unwrap_or(false);
            if let Some(transport) = backend.computer() {
                let published = tokio::time::timeout(Duration::from_secs(5), transport.presence(info, on)).await;
                if !matches!(published, Ok(Ok(()))) {
                    eprintln!("nexus-workbench: device link: this computer's record was not published");
                }
            }
        })
    }
}

/// How one try of a CLI run's link ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tried {
    /// Nothing to do now: try again in a few seconds.
    Waited,
    /// The run hosted the link and handed it to a process that answers requests.
    Yielded,
    /// The desktop app's host carries the run's account now: go there at once.
    Moved,
}

impl From<Ended> for Tried {
    fn from(ended: Ended) -> Tried {
        match ended {
            Ended::Stopped => Tried::Waited,
            Ended::Yielded => Tried::Yielded,
        }
    }
}

/// Where a CLI run finds the link hosts on this machine.
struct Places {
    /// The CLI's computer's link folder.
    dir: PathBuf,
    /// The CLI's computer's store.
    computer: PathBuf,
    /// The desktop app's link folder.
    desktop: Option<PathBuf>,
}

impl Places {
    /// The desktop's link folder, while its host carries `account`'s sessions.
    fn desktop_for(&self, account: &str) -> Option<&std::path::Path> {
        let desktop = self.desktop.as_deref()?;
        (nexus_link::local::carries(desktop).as_deref() == Some(account)).then_some(desktop)
    }

    /// The desktop's link folder, when a run of `account` attaches there: its host carries the account, or, for a run
    /// vouched for on the desktop's computer, a host runs there and carries no other account yet.
    #[cfg(unix)]
    fn desktop_to_attach(&self, account: &str, vouched: bool) -> Option<&std::path::Path> {
        let desktop = self.desktop.as_deref()?;
        match nexus_link::local::carries(desktop) {
            Some(carried) => (carried == account).then_some(desktop),
            None => (vouched && nexus_link::local::held(desktop)).then_some(desktop),
        }
    }

    /// The desktop's computer that `identity`'s device may host the link under, while the desktop app does not run.
    fn machine(&self, identity: &crate::session_sync::Identity) -> Option<Offer> {
        self.desktop.as_ref()?;
        super::machine::kept(&self.computer, identity)
    }
}

impl Workbench {
    /// The device link of one CLI run's thread `local`, until `stop`. The run attaches to its computer's link host in
    /// `dir` and answers its own thread's commands and watches there. When no host runs, it takes the host's lock and
    /// hosts the link itself (`computer` is the computer's store). `performer` applies its commands.
    ///
    /// `desktop` is the desktop app's link folder on this machine. While the desktop's host carries this run's account
    /// on its `serve` socket (`nexus_link::local::carries`), the run attaches there instead: its session goes up as
    /// the desktop computer's, and the phone sees one computer. A run that hosts the CLI's link hands it over then.
    ///
    /// There the desktop vouches for the run's device on its computer (`machine.rs`). While the desktop app does not
    /// run, a vouched run hosts the link under the desktop's computer, in the desktop's link folder, and hands it over
    /// when the desktop app asks for the lock.
    ///
    /// When `stop` comes, the last live run of this computer ends the computer's lease ([`Workbench::end_thread_lease`]),
    /// so the phone reads the session offline at once and not 45 seconds later. While another run still lives, the
    /// lease stays on, so that run's session does not read offline (`leasing.rs`).
    pub async fn run_thread_link(
        &self,
        local: String,
        performer: Arc<dyn Performer>,
        dir: PathBuf,
        computer: PathBuf,
        desktop: Option<PathBuf>,
        mut stop: watch::Receiver<bool>,
    ) {
        let leasing = Arc::new(Leasing::start(&dir));
        let places = Places { dir, computer, desktop };
        self.thread_link_until_stopped(&local, &performer, &places, &leasing, &mut stop)
            .await;
        self.end_thread_lease(&local, &leasing).await;
    }

    /// Ends the computer's lease through the run's thread `local`, once, when no other run of this computer still lives
    /// and a run published the lease: Gateway keeps one lease for each computer. The last lease is disabled, so no command is taken, and
    /// it lapses about a second later ([`Backend::control_lease_end`]). Without it the lease lapses 45 seconds after
    /// the last drain published it, which stays the fallback when the run crashes.
    async fn end_thread_lease(&self, local: &str, leasing: &Leasing) {
        if !leasing.last() {
            return;
        }
        let Some(backend) = self.inner.host.session_sync() else {
            return;
        };
        if !self.sync_current(backend.as_ref()) {
            return;
        }
        let Ok(Some(target)) = self.store().sync_target(local) else {
            return;
        };
        let ended = tokio::time::timeout(END_LEASE, backend.control_lease_end(&target.sync_id)).await;
        if !matches!(ended, Ok(Ok(()))) {
            eprintln!("nexus-workbench: device link: the run's last lease was not published; it lapses on its own");
        }
    }

    /// Attaches to the link host, or hosts the link, until `stop`.
    async fn thread_link_until_stopped(
        &self,
        local: &str,
        performer: &Arc<dyn Performer>,
        places: &Places,
        leasing: &Arc<Leasing>,
        stop: &mut watch::Receiver<bool>,
    ) {
        let mut handed_over: Option<tokio::time::Instant> = None;
        loop {
            if *stop.borrow() {
                return;
            }
            let may_host = handed_over.is_none_or(|at| at.elapsed() >= HANDED_OVER);
            match self
                .thread_link_once(local, performer, places, leasing, may_host, stop)
                .await
            {
                Tried::Yielded => {
                    handed_over = Some(tokio::time::Instant::now());
                    // Attach to the new host as soon as it serves.
                    continue;
                }
                // On to the desktop's host now. Back on the CLI's link it may host again at once.
                Tried::Moved => continue,
                Tried::Waited => {}
            }
            tokio::select! {
                _ = tokio::time::sleep(AGAIN) => {}
                () = nexus_link::stopped(stop) => return,
            }
        }
    }

    /// One try: attach to the host, or host the link when `may_host` and none runs. Says how a host it ran ended.
    async fn thread_link_once(
        &self,
        local: &str,
        performer: &Arc<dyn Performer>,
        places: &Places,
        leasing: &Arc<Leasing>,
        may_host: bool,
        stop: &mut watch::Receiver<bool>,
    ) -> Tried {
        let Some(backend) = self.inner.host.session_sync() else {
            return Tried::Waited;
        };
        let Some(target) = self.store().sync_target(local).ok().flatten() else {
            return Tried::Waited;
        };
        if target.identity != *backend.identity() || target.confirmed == 0 || !self.sync_current(backend.as_ref()) {
            return Tried::Waited;
        }
        let account = super::serve::account(backend.identity());
        let machine = places.machine(backend.identity());
        let thread_run = |machine: Option<Offer>| {
            Arc::new(ThreadRun {
                wb: self.clone(),
                performer: performer.clone(),
                local: local.to_string(),
                sync_id: target.sync_id.clone(),
                computer: places.computer.clone(),
                machine,
                void: tokio::sync::Notify::new(),
                leasing: leasing.clone(),
            })
        };
        let run = thread_run(None);
        #[cfg(unix)]
        if let Some(desktop) = places.desktop_to_attach(&account, machine.is_some())
            && let Ok(attachment) = nexus_link::local::attach(desktop, vec![target.sync_id.clone()]).await
        {
            // Back to the CLI's own link once the desktop's socket closes: no one would carry the session then.
            self.serve_attachment(attachment, backend, run, Leave::Unserved, stop)
                .await;
            return Tried::Waited;
        }
        #[cfg(unix)]
        if let Ok(attachment) = nexus_link::local::attach(&places.dir, vec![target.sync_id.clone()]).await {
            // On to the desktop's host once it carries this account, also from `nexus devices serve`'s.
            let desktop = || places.desktop_for(&account).is_some();
            self.serve_attachment(attachment, backend, run, Leave::When(&desktop), stop)
                .await;
            return if desktop() { Tried::Moved } else { Tried::Waited };
        }
        if !may_host {
            return Tried::Waited;
        }
        // Vouched for on the desktop's computer, and the desktop app does not run: the run hosts that computer, in the
        // desktop's link folder. The lock there keeps one host per computer: the desktop app asks for it when it starts.
        if let Some(machine) = machine
            && let Some(desktop) = places.desktop.as_deref()
            && let Some(lock) = nexus_link::local::try_lock(desktop).ok().flatten()
        {
            let computer_id = machine.computer_id.clone();
            let tried = self.host_desktop(thread_run(Some(machine)), desktop, stop).await;
            drop(lock);
            return match tried {
                Some(tried) => tried,
                None => {
                    // Gateway refused this device the desktop's computer: on to the CLI's own at once.
                    super::machine::forget(&places.computer, backend.identity(), &computer_id);
                    Tried::Moved
                }
            };
        }
        let Some(lock) = nexus_link::local::try_lock(&places.dir).ok().flatten() else {
            return Tried::Waited;
        };
        // The run hosts the CLI's link until the desktop's host carries its account: then it hands the link over, and
        // it and the runs attached to it go to the desktop's.
        let (stepped_down, hosting) = watch::channel(false);
        let watched = async {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(AGAIN) => {}
                    () = nexus_link::stopped(stop) => {
                        let _ = stepped_down.send(true);
                        return false;
                    }
                }
                if places.desktop_for(&account).is_some() {
                    let _ = stepped_down.send(true);
                    return true;
                }
            }
        };
        let hosted = Host::new(run).run(places.dir.clone(), hosting);
        tokio::pin!(hosted);
        let tried = tokio::select! {
            ended = &mut hosted => Tried::from(ended),
            desktop = watched => {
                // The host saw `stepped_down` and is saying goodbye to its phones.
                let ended = hosted.await;
                if desktop { Tried::Moved } else { Tried::from(ended) }
            }
        };
        drop(lock);
        tried
    }

    /// Hosts the desktop's computer in its link folder `desktop` until `stop`, or until the desktop app asks for the
    /// lock (the run yields, as to `nexus devices serve`). None when Gateway refused this device that computer.
    async fn host_desktop(
        &self,
        run: Arc<ThreadRun>,
        desktop: &std::path::Path,
        stop: &mut watch::Receiver<bool>,
    ) -> Option<Tried> {
        let (stepped_down, hosting) = watch::channel(false);
        let hosted = Host::new(run.clone()).run(desktop.to_path_buf(), hosting);
        tokio::pin!(hosted);
        let refused = tokio::select! {
            ended = &mut hosted => return Some(Tried::from(ended)),
            () = run.void.notified() => true,
            () = nexus_link::stopped(stop) => false,
        };
        // The host sees `stepped_down` and says goodbye to its phones.
        let _ = stepped_down.send(true);
        let ended = hosted.await;
        (!refused).then_some(Tried::from(ended))
    }

    /// Answers what the host hands this run, until the host goes, `leave` says so, or `stop`. While the host's `serve`
    /// socket is open for this run's account, the run's session goes up on it ([`Carried`]).
    #[cfg(unix)]
    pub(super) async fn serve_attachment(
        &self,
        mut attachment: nexus_link::local::Attachment,
        backend: Arc<dyn Backend>,
        run: Arc<ThreadRun>,
        leave: Leave<'_>,
        stop: &mut watch::Receiver<bool>,
    ) {
        let (local, thread, performer) = (run.local.as_str(), run.sync_id.as_str(), &run.performer);
        let replier = attachment.replier();
        let mut watches: HashMap<u64, tokio::task::AbortHandle> = HashMap::new();
        // Only the desktop app's host offers a computer to vouch on: the CLI's own host is this device's computer.
        let mut carried = Carried {
            vouches: matches!(leave, Leave::Unserved),
            ..Carried::default()
        };
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + AGAIN, AGAIN);
        // The serving receiver owns EOF. The socket can close both other channels with a vouch reply still queued.
        loop {
            let delivery = tokio::select! {
                Some(delivery) = attachment.deliveries.recv() => delivery,
                Some(peer) = attachment.gone.recv() => {
                    if let Some(task) = watches.remove(&peer) {
                        task.abort();
                    }
                    continue;
                }
                serving = attachment.serving.recv() => {
                    let Some(serving) = serving else { break };
                    let ended = serving == Serving::Ended;
                    carried.take(serving, &run, &backend, &replier);
                    if matches!(leave, Leave::Unserved) && (ended || !carried.ours) {
                        break;
                    }
                    continue;
                }
                _ = tick.tick(), if matches!(leave, Leave::When(_)) => {
                    if let Leave::When(moved) = leave && moved() {
                        break;
                    }
                    continue;
                }
                () = nexus_link::stopped(stop) => break,
            };
            let (peer, device) = (delivery.peer, delivery.device);
            match delivery.message {
                Message::Command(command) if command.thread_id == thread => {
                    let (wb, backend, performer) = (self.clone(), backend.clone(), performer.clone());
                    let replier = replier.clone();
                    // In order, and never dropped: each waits for the host to pass the last on.
                    let states = super::in_order(move |message| {
                        let replier = replier.clone();
                        async move { replier.send(peer, message).await }
                    });
                    nexus_task::spawn(async move {
                        let id = command.id.clone();
                        let state = move |state: &str, reason: Option<&str>| {
                            let _ = states.send(Message::CommandState(CommandState {
                                id: id.clone(),
                                state: state.into(),
                                reason: reason.map(String::from),
                            }));
                        };
                        wb.control_direct(backend.as_ref(), &device, command, performer.as_ref(), &state)
                            .await;
                    });
                }
                Message::Watch(watch) if watch.thread_id == thread => {
                    if let Some(old) = watches.remove(&peer) {
                        old.abort();
                    }
                    let replier = replier.clone();
                    // The host passes each on before it reads the next, so a backlog waits instead of being dropped.
                    let send: super::watch::Send = Arc::new(move |message| {
                        let replier = replier.clone();
                        Box::pin(async move { replier.send(peer, message).await })
                    });
                    let task = nexus_task::spawn(super::watch::watch(
                        self.clone(),
                        backend.clone(),
                        device,
                        local.to_string(),
                        thread.to_string(),
                        watch.after,
                        performer.clone(),
                        send,
                    ));
                    watches.insert(peer, task.abort_handle());
                }
                Message::Unwatch { thread_id } if thread_id == thread => {
                    if let Some(task) = watches.remove(&peer) {
                        task.abort();
                    }
                }
                _ => {}
            }
        }
        for task in watches.values() {
            task.abort();
        }
        carried.end();
    }
}

/// When an attached run leaves its host before the host goes.
#[cfg(unix)]
#[derive(Clone, Copy)]
pub(super) enum Leave<'a> {
    /// Never.
    #[cfg_attr(not(test), allow(dead_code))]
    Never,
    /// Once the host's `serve` socket closes or serves another account: the desktop app's host, which carries the run.
    Unserved,
    /// Once this says so, checked every few seconds: a CLI host, left for the desktop app's.
    When(&'a (dyn Fn() -> bool + Sync)),
}

/// An attached run's session on its host's `serve` socket: it goes up while the socket is open for the run's account.
#[cfg(unix)]
#[derive(Default)]
struct Carried {
    /// The socket is open for this run's account.
    ours: bool,
    /// Gateway's messages for the run's session, and the tasks that serve it.
    serving: Option<(mpsc::UnboundedSender<Down>, [tokio::task::AbortHandle; 2])>,
    /// The run answers the host's offer of its computer (`machine.rs`): the host is the desktop app's.
    vouches: bool,
    /// The computer the host offered and the run asked to be vouched for on.
    offered: Option<Offer>,
}

#[cfg(unix)]
impl Carried {
    fn take(
        &mut self,
        serving: Serving,
        run: &Arc<ThreadRun>,
        backend: &Arc<dyn Backend>,
        replier: &nexus_link::local::Replier,
    ) {
        match serving {
            Serving::Open { account } => {
                self.end();
                // Another account's host never gets this run's sessions.
                self.ours = account == super::serve::account(backend.identity());
            }
            Serving::Down(down) => {
                let down = *down;
                if self.serving.is_none() && self.ours && matches!(down, Down::Hello { .. }) {
                    self.start(run, backend, replier);
                }
                if let Some((inbox, _)) = &self.serving {
                    let _ = inbox.send(down);
                }
            }
            Serving::Ended => {
                self.end();
                self.ours = false;
            }
            // Only a host of this run's account: another person's desktop never vouches for this device.
            Serving::Offer(offer) => {
                if self.vouches && self.ours && self.offered.is_none() {
                    self.offered = Some(offer.clone());
                    nexus_task::spawn(answer_offer(run.clone(), backend.clone(), replier.clone(), offer));
                }
            }
            Serving::Vouched { computer_id, refused } => {
                let Some(offer) = self.offered.as_ref().filter(|offer| offer.computer_id == computer_id) else {
                    return;
                };
                let identity = backend.identity();
                match refused {
                    None => super::machine::keep(&run.computer, identity, offer),
                    Some(code) => {
                        eprintln!("nexus-workbench: device link: Gateway did not vouch for this device ({code})");
                        super::machine::forget(&run.computer, identity, &computer_id);
                    }
                }
            }
        }
    }

    fn start(&mut self, run: &Arc<ThreadRun>, backend: &Arc<dyn Backend>, replier: &nexus_link::local::Replier) {
        let (outbox, mut ups) = mpsc::channel::<Up>(64);
        let (inbox, downs) = mpsc::unbounded_channel();
        let replier = replier.clone();
        let forward = nexus_task::spawn(async move {
            while let Some(up) = ups.recv().await {
                if !replier.serve_up(up).await {
                    break;
                }
            }
        });
        let session = nexus_task::spawn(super::serve::carried(
            run.clone(),
            backend.clone(),
            nexus_link::serve::Link { outbox, inbox: downs },
        ));
        self.serving = Some((inbox, [forward.abort_handle(), session.abort_handle()]));
    }

    fn end(&mut self) {
        if let Some((_, tasks)) = self.serving.take() {
            for task in tasks {
                task.abort();
            }
        }
    }
}

/// The run's answer to the desktop host's offer of its computer: its device's half of the vouch, or, when its device is
/// the computer's runner device, the computer kept at once.
#[cfg(unix)]
async fn answer_offer(
    run: Arc<ThreadRun>,
    backend: Arc<dyn Backend>,
    replier: nexus_link::local::Replier,
    offer: Offer,
) {
    match super::machine::proof(backend.as_ref(), &offer).await {
        Some(super::machine::Answer::Runner) => super::machine::keep(&run.computer, backend.identity(), &offer),
        Some(super::machine::Answer::Proof(proof)) => {
            replier.vouch(proof).await;
        }
        None => {}
    }
}
