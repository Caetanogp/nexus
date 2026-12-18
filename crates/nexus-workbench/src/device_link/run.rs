//! Who runs the link host: a computer that answers requests ([`Api::run_device_link_until_shutdown`]), or a single
//! `nexus claude` / `nexus codex` run ([`Workbench::run_thread_link`]) that attaches to its computer's host, or hosts
//! the link itself when none runs.

#[cfg(unix)]
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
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
use crate::Workbench;
use crate::api::Api;
use crate::computer::Info;
use crate::session_sync::control::OwnedDesktop;
use crate::session_sync::control_loop::Performer;
use crate::session_sync::{Backend, Identity};

/// How long a process that is not the host waits before it tries again.
const AGAIN: Duration = Duration::from_secs(5);
/// After handing the host over, a run only attaches for this long, so the process that wanted the lock gets it.
const HANDED_OVER: Duration = Duration::from_secs(30);
/// How long a process that answers requests keeps trying for the lock after it asked a run to hand it over.
#[cfg(unix)]
const TAKE_OVER: Duration = Duration::from_secs(5);
/// The capabilities a computer that answers requests offers, as its signed presence names them.
const CAPABILITIES: [&str; 4] = ["changes", "projects", "settings", "start"];

/// A computer that answers requests: the desktop app, its service, `nexus-host`, `nexus devices serve`.
struct Answering(Api);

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

    /// Every session in this computer's own store is its own.
    fn owns(&self, identity: &Identity, thread: &str) -> Option<String> {
        self.0
            .workbench()
            .store()
            .control_by_sync(identity, thread)
            .ok()
            .flatten()
            .map(|target| target.local)
    }

    fn capabilities(&self) -> Vec<String> {
        CAPABILITIES.iter().map(|capability| capability.to_string()).collect()
    }

    fn drain(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.workbench().control_desktop_commands_once())
    }
}

impl Api {
    /// Hosts this computer's device link until the workbench shuts down, while this process holds the computer's lock.
    /// Another process that holds it (the desktop app beside its service) leaves this one waiting.
    pub async fn run_device_link_until_shutdown(&self) {
        let wb = self.workbench().clone();
        let Some(dir) = wb.link_dir() else { return };
        let stop = wb.inner.session_sync_stop.subscribe();
        loop {
            if *stop.borrow() {
                return;
            }
            if let Some(lock) = take_lock(&dir).await {
                Host::new(Arc::new(Answering(self.clone())))
                    .run(dir.clone(), stop.clone())
                    .await;
                drop(lock);
                return;
            }
            tokio::select! {
                _ = tokio::time::sleep(AGAIN * 2) => {}
                () = nexus_link::stopped(&stop) => return,
            }
        }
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
            self.wb
                .control_commands_once(backend.as_ref(), on, Some(&target.sync_id), self.performer.as_ref())
                .await;
        })
    }

    /// The computer's signed record, once: Gateway's host route needs the computer listed.
    fn started(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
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
}

impl Workbench {
    /// The device link of one CLI run's thread `local`, until `stop`. The run attaches to its computer's link host in
    /// `dir` and answers its own thread's commands and watches there. When no host runs, it takes the host's lock and
    /// hosts the link itself (`computer` is the computer's store). `performer` applies its commands.
    ///
    /// `desktop` is the desktop app's link folder on this machine. While the desktop's host carries this run's account
    /// on its `serve` socket (`nexus_link::local::carries`), the run attaches there instead: its session goes up as
    /// the desktop computer's, and the phone sees one computer. A run that hosts the CLI's link hands it over then.
    pub async fn run_thread_link(
        &self,
        local: String,
        performer: Arc<dyn Performer>,
        dir: PathBuf,
        computer: PathBuf,
        desktop: Option<PathBuf>,
        mut stop: watch::Receiver<bool>,
    ) {
        let places = Places { dir, computer, desktop };
        let mut handed_over: Option<tokio::time::Instant> = None;
        loop {
            if *stop.borrow() {
                return;
            }
            let may_host = handed_over.is_none_or(|at| at.elapsed() >= HANDED_OVER);
            match self
                .thread_link_once(&local, &performer, &places, may_host, &mut stop)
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
                () = nexus_link::stopped(&stop) => return,
            }
        }
    }

    /// One try: attach to the host, or host the link when `may_host` and none runs. Says how a host it ran ended.
    async fn thread_link_once(
        &self,
        local: &str,
        performer: &Arc<dyn Performer>,
        places: &Places,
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
        let run = Arc::new(ThreadRun {
            wb: self.clone(),
            performer: performer.clone(),
            local: local.to_string(),
            sync_id: target.sync_id.clone(),
            computer: places.computer.clone(),
        });
        #[cfg(unix)]
        if let Some(desktop) = places.desktop_for(&account)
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
        let mut carried = Carried::default();
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + AGAIN, AGAIN);
        loop {
            let delivery = tokio::select! {
                delivery = attachment.deliveries.recv() => match delivery {
                    Some(delivery) => delivery,
                    None => break,
                },
                gone = attachment.gone.recv() => {
                    if let Some(task) = gone.and_then(|peer| watches.remove(&peer)) {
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
                    tokio::spawn(async move {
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
                    let task = tokio::spawn(super::watch::watch(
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
        }
    }

    fn start(&mut self, run: &Arc<ThreadRun>, backend: &Arc<dyn Backend>, replier: &nexus_link::local::Replier) {
        let (outbox, mut ups) = mpsc::channel::<Up>(64);
        let (inbox, downs) = mpsc::unbounded_channel();
        let replier = replier.clone();
        let forward = tokio::spawn(async move {
            while let Some(up) = ups.recv().await {
                if !replier.serve_up(up).await {
                    break;
                }
            }
        });
        let session = tokio::spawn(super::serve::carried(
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
