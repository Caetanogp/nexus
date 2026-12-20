//! One link host per computer on this machine. The host takes an exclusive lock (`host.lock`) in the computer's link
//! folder; the first process that gets it holds the Gateway host connection and the direct listener. Other runs of the
//! same computer (each `nexus claude` or `nexus codex` run) attach to the host over a private socket (`host.sock` in the
//! same 0700 folder, and only the same user's processes are served). A run names the threads it owns; the host hands it
//! the messages for those threads, and passes its answers back to the phone.
//!
//! The socket speaks JSON lines. A run sends `{"type":"attach","threads":[…]}` (again whenever its threads change) and
//! `{"type":"send","peer":<n>,"message":{…}}`. The host sends `{"type":"deliver","peer":<n>,"device":"…","message":{…}}`
//! and `{"type":"gone","peer":<n>}` when that phone's link ends. A process that answers requests (the desktop app,
//! `nexus devices serve`) and finds a run hosting sends `{"type":"yield"}`: that run hands the host over ([`want`]).
//!
//! Nothing a run sends is dropped: the host reads its next line only once the last one is on the phone's link, so a run
//! that sends faster than the phone reads waits ([`Replier::send`]).
//!
//! The host also carries the attached runs' sessions on its own `serve` socket to the session server, so the phone
//! sees one computer ([`Hub::carry`]). While that socket is open, each run gets `{"type":"serveOpen","account":"…"}`
//! (the host's account, `scope\nuser`) and then `{"type":"serveDown","message":{…}}` for each of Gateway's messages
//! for it, starting with Gateway's `hello`. A run whose account is the host's answers with
//! `{"type":"serveUp","message":{…}}`: its sessions' rows, events, controls and command states, which the host sends
//! on as its own. `{"type":"serveEnded"}` says the socket closed. While the socket is open, the link folder's
//! [`SERVING_FILE`] names the account, so a run of another computer on the same machine finds the host ([`carries`]).
//!
//! A host that is its computer's runner device (the desktop app) also offers its computer to the runs it carries:
//! `{"type":"vouchOffer","computer":{"computerId":"…","runnerDeviceId":"…","name":"…","generation":1}}`, after
//! `serveOpen`. A run of the host's account answers once with its own device's half of the vouch
//! (`auth::same_machine_proof`):
//! `{"type":"vouch","proof":{"deviceId":"…","issuedAt":"…","deviceSignature":"…"}}`. The host signs as the runner, sends
//! both to Gateway, and tells the run `{"type":"vouched","computerId":"…"}` or
//! `{"type":"vouchRefused","computerId":"…","code":"…"}` (Gateway's error code). A vouched run may host the link under
//! that computer while no host runs there ([`Offer`]).

use nexus_task::SpawnBoxed;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
#[cfg(unix)]
use tokio::sync::watch;

use crate::message::Message;
use crate::serve_message::{Down, Up};

/// The lock's file in the link folder.
pub const LOCK_FILE: &str = "host.lock";
/// The socket's file in the link folder.
pub const SOCKET_FILE: &str = "host.sock";
/// The account (`scope\nuser`) whose sessions the host's `serve` socket carries now, in the link folder. Absent while
/// none is open ([`carries`]).
pub const SERVING_FILE: &str = "serving";
/// The longest line on the socket: a whole link message and its envelope.
#[cfg(unix)]
const MAX_LINE: u64 = crate::frame::MAX_OBJECT as u64 + 4096;
/// How long a phone's message waits for room on the run's socket before the host gives up on that run.
const FORWARD_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How the host passes a run's answer to the phone on link `peer`: it resolves once the answer is on that link (or the
/// link is gone), so the run's next line waits for it.
pub type Reply = Arc<dyn Fn(u64, Message) -> BoxFuture<'static, ()> + Send + Sync>;

fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::symlink_metadata(dir)?.is_dir() {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// The exclusive lock of the link host. Held while it lives; the system lets it go if the process dies.
pub struct Lock {
    _file: File,
    dir: PathBuf,
}

impl Lock {
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Takes the link host's lock in `dir`. None when another process holds it.
pub fn try_lock(dir: &Path) -> io::Result<Option<Lock>> {
    private_dir(dir)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock {
            _file: file,
            dir: dir.to_path_buf(),
        })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

/// Whether a link host holds the lock in `dir` now. The probe takes a shared lock for an instant.
pub fn held(dir: &Path) -> bool {
    let Ok(file) = File::open(dir.join(LOCK_FILE)) else {
        return false;
    };
    match file.try_lock_shared() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_)) => false,
    }
}

/// The account whose sessions the link host in `dir` carries on its `serve` socket now: None while no host runs there
/// or its socket is closed. A run of that account attaches there to go up as that computer's.
pub fn carries(dir: &Path) -> Option<String> {
    if !held(dir) {
        return None;
    }
    std::fs::read_to_string(dir.join(SERVING_FILE)).ok()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Line {
    Attach {
        threads: Vec<String>,
    },
    Send {
        peer: u64,
        message: Message,
    },
    Deliver {
        peer: u64,
        device: String,
        message: Message,
    },
    Gone {
        peer: u64,
    },
    /// The OS is about to sleep (LINK.md, Reliability): the host says `bye{computer_sleeping}` to its phones.
    Sleep,
    /// A process that answers requests wants the host's lock: a run hosting hands it over.
    Yield,
    /// The host's `serve` socket is open for `account` (`scope\nuser`): Gateway's messages for the run follow.
    ServeOpen {
        account: String,
    },
    /// One of Gateway's messages on the host's `serve` socket, for the run's sessions.
    ServeDown {
        message: Down,
    },
    /// A run's message for the session server, sent on the host's `serve` socket.
    ServeUp {
        message: Up,
    },
    /// The host's `serve` socket closed.
    ServeEnded,
    /// The host's computer, for a run of its account to be vouched for on it.
    VouchOffer {
        computer: Offer,
    },
    /// A run's device's half of the vouch.
    Vouch {
        proof: Vouch,
    },
    /// Gateway took the vouch: the run's device may host the link under `computer_id`.
    Vouched {
        #[serde(rename = "computerId")]
        computer_id: String,
    },
    /// Gateway refused the vouch, with its error code.
    VouchRefused {
        #[serde(rename = "computerId")]
        computer_id: String,
        code: String,
    },
}

/// A host's computer, offered to the runs of its account: its runner device vouches for theirs on it
/// (`PUT /v1/computers/{computerId}/machine-devices/{deviceId}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub computer_id: String,
    pub runner_device_id: String,
    pub name: String,
    pub generation: i64,
}

impl Offer {
    /// Whether the ids can go in a Gateway path.
    pub fn valid(&self) -> bool {
        crate::gateway::valid_segment(&self.computer_id) && crate::gateway::valid_segment(&self.runner_device_id)
    }
}

/// A run's device's half of a vouch: its standard base64 Ed25519 signature over [`crate::auth::same_machine_proof`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vouch {
    pub device_id: String,
    pub issued_at: String,
    pub device_signature: String,
}

impl Vouch {
    /// Whether the host may send it to Gateway: a device id that can go in a path, a short time, and a signature of 64
    /// bytes.
    pub fn valid(&self) -> bool {
        crate::gateway::valid_segment(&self.device_id)
            && !self.issued_at.is_empty()
            && self.issued_at.len() <= 64
            && crate::auth::unb64(&self.device_signature).is_some_and(|signature| signature.len() == 64)
    }
}

/// What the host's `serve` socket gets from the attached runs ([`Hub::carry`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Carried {
    /// Run `run`'s message for the session server.
    Up { run: u64, message: Box<Up> },
    /// Run `run` went: its sessions have no one to answer for them.
    Detached { run: u64 },
    /// Run `run`'s device's half of a vouch on the offered computer ([`Hub::offer`]). Answer with [`Hub::vouched`].
    Vouch { run: u64, proof: Vouch },
}

/// What a run gets from the host's `serve` socket ([`Attachment::serving`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Serving {
    /// The socket is open for `account` (`scope\nuser`).
    Open { account: String },
    /// Gateway's message for the run's sessions.
    Down(Box<Down>),
    /// The socket closed.
    Ended,
    /// The host's computer, for this run's device to be vouched for on it.
    Offer(Offer),
    /// Gateway's answer to this run's vouch on `computer_id`: None when it took it, else its error code.
    Vouched {
        computer_id: String,
        refused: Option<String>,
    },
}

/// The host's `serve` socket while it carries the runs' sessions.
struct Carrying {
    account: String,
    hello: Down,
    carried: mpsc::UnboundedSender<Carried>,
}

/// A message for an attached run's thread, from the phone on link `peer`.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub peer: u64,
    pub device: String,
    pub message: Message,
}

struct Run {
    threads: HashSet<String>,
    lines: mpsc::Sender<Line>,
}

/// The host's side: the attached runs and their threads.
#[derive(Default)]
pub struct Hub {
    runs: Mutex<HashMap<u64, Run>>,
    #[cfg(unix)]
    next: Mutex<u64>,
    sleep: tokio::sync::Notify,
    wanted: tokio::sync::Notify,
    /// Taken before `runs` wherever both are.
    carrying: Mutex<Option<Carrying>>,
    /// The link folder it serves, for [`SERVING_FILE`].
    dir: Mutex<Option<PathBuf>>,
    /// The host's computer, offered to the runs it carries ([`Self::offer`]).
    offer: Mutex<Option<Offer>>,
}

/// The lines that open the host's `serve` socket for a run.
fn opening(carrying: &Carrying, offer: Option<&Offer>) -> Vec<Line> {
    let mut lines = vec![Line::ServeOpen {
        account: carrying.account.clone(),
    }];
    if let Some(offer) = offer {
        lines.push(Line::VouchOffer {
            computer: offer.clone(),
        });
    }
    lines.push(Line::ServeDown {
        message: carrying.hello.clone(),
    });
    lines
}

impl Hub {
    fn runs(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Run>> {
        self.runs.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn carrying(&self) -> std::sync::MutexGuard<'_, Option<Carrying>> {
        self.carrying.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn dir(&self) -> Option<PathBuf> {
        self.dir.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn offered(&self) -> Option<Offer> {
        self.offer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Offers the host's computer to each run its `serve` socket carries from the next [`Self::carry`] on: only a host
    /// that is the computer's runner device can vouch for a run's device. None offers nothing.
    pub fn offer(&self, offer: Option<Offer>) {
        *self.offer.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = offer;
    }

    /// Tells run `run` Gateway's answer to its vouch on `computer_id`: None when Gateway took it, else its error code.
    pub fn vouched(&self, run: u64, computer_id: String, refused: Option<String>) {
        let line = match refused {
            None => Line::Vouched { computer_id },
            Some(code) => Line::VouchRefused { computer_id, code },
        };
        if let Some(run) = self.runs().get(&run) {
            let _ = run.lines.try_send(line);
        }
    }

    /// The host's `serve` socket opened for `account` (`scope\nuser`) and Gateway said `hello`: each attached run, and
    /// each run that attaches while it stays open, gets both, then Gateway's messages for it ([`Self::carry_down`]).
    /// The runs' messages for the session server come out of the receiver, until [`Self::uncarry`].
    pub fn carry(&self, account: String, hello: Down) -> mpsc::UnboundedReceiver<Carried> {
        let (carried, receiver) = mpsc::unbounded_channel();
        let mut carrying = self.carrying();
        if let Some(dir) = self.dir() {
            let _ = std::fs::write(dir.join(SERVING_FILE), &account);
        }
        let now = Carrying {
            account,
            hello,
            carried,
        };
        let offer = self.offered();
        for run in self.runs().values() {
            for line in opening(&now, offer.as_ref()) {
                let _ = run.lines.try_send(line);
            }
        }
        *carrying = Some(now);
        receiver
    }

    /// The host's `serve` socket closed: the runs hear it, and their messages go nowhere until it opens again.
    pub fn uncarry(&self) {
        let mut carrying = self.carrying();
        if let Some(dir) = self.dir() {
            let _ = std::fs::remove_file(dir.join(SERVING_FILE));
        }
        if carrying.take().is_some() {
            for run in self.runs().values() {
                let _ = run.lines.try_send(Line::ServeEnded);
            }
        }
    }

    /// Hands Gateway's message for one of run `run`'s sessions to it, waiting for room on its socket. False when the run
    /// is gone or stuck.
    pub async fn carry_down(&self, run: u64, message: Down) -> bool {
        let lines = self.runs().get(&run).map(|run| run.lines.clone());
        let Some(lines) = lines else { return false };
        lines
            .send_timeout(Line::ServeDown { message }, FORWARD_WAIT)
            .await
            .is_ok()
    }

    /// Hands Gateway's message for every session to each run: `viewers`, or a full store.
    pub fn carry_all(&self, message: Down) {
        for run in self.runs().values() {
            let _ = run.lines.try_send(Line::ServeDown {
                message: message.clone(),
            });
        }
    }

    /// The attached run that names `thread` among its threads.
    pub fn run_of(&self, thread: &str) -> Option<u64> {
        self.runs()
            .iter()
            .find(|(_, run)| run.threads.contains(thread))
            .map(|(id, _)| *id)
    }

    /// Whether an attached run owns `thread`.
    pub fn owns(&self, thread: &str) -> bool {
        self.runs().values().any(|run| run.threads.contains(thread))
    }

    /// The threads the attached runs own.
    pub fn threads(&self) -> Vec<String> {
        self.runs()
            .values()
            .flat_map(|run| run.threads.iter().cloned())
            .collect()
    }

    /// Hands `message` for `thread` to the run that owns it, waiting for room on its socket. False when none does, or it
    /// is gone or stuck.
    pub async fn forward(&self, thread: &str, peer: u64, device: &str, message: Message) -> bool {
        let lines = self
            .runs()
            .values()
            .find(|run| run.threads.contains(thread))
            .map(|run| run.lines.clone());
        let Some(lines) = lines else { return false };
        let line = Line::Deliver {
            peer,
            device: device.to_string(),
            message,
        };
        lines.send_timeout(line, FORWARD_WAIT).await.is_ok()
    }

    /// Waits until a process that answers requests wants this host's lock ([`want`]).
    pub async fn wanted(&self) {
        self.wanted.notified().await;
    }

    /// Waits for a will-sleep notice ([`will_sleep`]).
    pub async fn sleep_noticed(&self) {
        self.sleep.notified().await;
    }

    /// Tells every run that the phone on link `peer` is gone.
    pub fn gone(&self, peer: u64) {
        for run in self.runs().values() {
            let _ = run.lines.try_send(Line::Gone { peer });
        }
    }

    /// Serves the socket in `dir` until `stop`. A run's `send` goes to `reply(peer, message)`.
    #[cfg(unix)]
    pub async fn serve(self: Arc<Self>, dir: &Path, reply: Reply, stop: watch::Receiver<bool>) -> io::Result<()> {
        private_dir(dir)?;
        let path = dir.join(SOCKET_FILE);
        // The lock is held, so a socket file left here is a dead host's, and so is an account it carried.
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(dir.join(SERVING_FILE));
        *self.dir.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(dir.to_path_buf());
        let listener = tokio::net::UnixListener::bind(&path)?;
        let me = nix::unistd::getuid().as_raw();
        // The attached runs' tasks end with this host: when it stops or hands over, each run's socket closes and the
        // run looks for the next host.
        let mut runs = tokio::task::JoinSet::new();
        loop {
            while runs.try_join_next().is_some() {}
            let accepted = tokio::select! {
                accepted = listener.accept() => accepted,
                () = crate::stopped(&stop) => break,
            };
            let Ok((stream, _)) = accepted else { continue };
            if !stream.peer_cred().is_ok_and(|cred| cred.uid() == me) {
                continue;
            }
            let id = {
                let mut next = self.next.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                *next += 1;
                *next
            };
            runs.spawn(self.clone().run(id, stream, reply.clone()));
        }
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(dir.join(SERVING_FILE));
        Ok(())
    }

    #[cfg(unix)]
    async fn run(self: Arc<Self>, id: u64, stream: tokio::net::UnixStream, reply: Reply) {
        use tokio::io::AsyncWriteExt;
        let (read, mut write) = stream.into_split();
        let (lines, mut queue) = mpsc::channel::<Line>(256);
        {
            let carrying = self.carrying();
            if let Some(carrying) = carrying.as_ref() {
                for line in opening(carrying, self.offered().as_ref()) {
                    let _ = lines.try_send(line);
                }
            }
            self.runs().insert(
                id,
                Run {
                    threads: HashSet::new(),
                    lines,
                },
            );
        }
        let writer = nexus_task::spawn(async move {
            while let Some(line) = queue.recv().await {
                let Ok(mut bytes) = serde_json::to_vec(&line) else {
                    continue;
                };
                bytes.push(b'\n');
                if write.write_all(&bytes).await.is_err() {
                    break;
                }
            }
        });
        let _attached = Attached {
            hub: self.clone(),
            id,
            writer: Some(writer.abort_handle()),
        };
        let mut reader = tokio::io::BufReader::new(read);
        // A run's vouch goes to Gateway once.
        let mut vouched = false;
        while let Some(line) = read_line(&mut reader).await {
            match line {
                Line::Attach { threads } => {
                    if let Some(run) = self.runs().get_mut(&id) {
                        run.threads = threads.into_iter().take(1024).collect();
                    }
                }
                // The next line waits until this one is on the phone's link.
                Line::Send { peer, message } => reply(peer, message).await,
                Line::Sleep => self.sleep.notify_waiters(),
                Line::Yield => self.wanted.notify_waiters(),
                // Dropped while no `serve` socket is open: nothing uploads without one.
                Line::ServeUp { message } => {
                    if let Some(carrying) = self.carrying().as_ref() {
                        let _ = carrying.carried.send(Carried::Up {
                            run: id,
                            message: Box::new(message),
                        });
                    }
                }
                // Only to an offered computer, while the run is carried, and once a run.
                Line::Vouch { proof } => {
                    if !vouched
                        && proof.valid()
                        && self.offered().is_some()
                        && let Some(carrying) = self.carrying().as_ref()
                    {
                        vouched = carrying.carried.send(Carried::Vouch { run: id, proof }).is_ok();
                    }
                }
                Line::Deliver { .. }
                | Line::Gone { .. }
                | Line::ServeOpen { .. }
                | Line::ServeDown { .. }
                | Line::ServeEnded
                | Line::VouchOffer { .. }
                | Line::Vouched { .. }
                | Line::VouchRefused { .. } => {}
            }
        }
    }
}

/// How long a run's socket stays open after its run goes off the hub, for the lines already queued for it (such as
/// Gateway's answer to its vouch) to reach it.
#[cfg(unix)]
const DRAIN: std::time::Duration = std::time::Duration::from_secs(1);

/// An attached run on the hub. Its going, also when the host's task ends first, takes it off and closes its socket
/// once the lines queued for it are written, or after [`DRAIN`].
#[cfg(unix)]
struct Attached {
    hub: Arc<Hub>,
    id: u64,
    writer: Option<tokio::task::AbortHandle>,
}

#[cfg(unix)]
impl Drop for Attached {
    fn drop(&mut self) {
        {
            let carrying = self.hub.carrying();
            // The run's queue closes with its sender: the writer ends when it has written what is queued.
            self.hub.runs().remove(&self.id);
            if let Some(carrying) = carrying.as_ref() {
                let _ = carrying.carried.send(Carried::Detached { run: self.id });
            }
        }
        let Some(writer) = self.writer.take() else { return };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn_boxed(async move {
                    tokio::time::sleep(DRAIN).await;
                    writer.abort();
                });
            }
            Err(_) => writer.abort(),
        }
    }
}

#[cfg(unix)]
async fn read_line<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> Option<Line> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    loop {
        let mut buffer = Vec::new();
        let read = (&mut *reader)
            .take(MAX_LINE)
            .read_until(b'\n', &mut buffer)
            .await
            .ok()?;
        if read == 0 || buffer.last() != Some(&b'\n') {
            return None;
        }
        if let Ok(line) = serde_json::from_slice(&buffer) {
            return Some(line);
        }
    }
}

/// Tells the link host in `dir` that the OS is about to sleep, and waits until it took the notice. Fails when no host
/// serves there.
#[cfg(unix)]
pub async fn will_sleep(dir: &Path) -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::UnixStream::connect(dir.join(SOCKET_FILE)).await?;
    let mut bytes = serde_json::to_vec(&Line::Sleep).map_err(io::Error::other)?;
    bytes.push(b'\n');
    stream.write_all(&bytes).await?;
    stream.shutdown().await?;
    // The host checks who connected when it accepts, so the socket stays open until it has read the line and closed.
    let mut rest = [0u8; 64];
    while stream.read(&mut rest).await? > 0 {}
    Ok(())
}

/// A run's side: what the host hands it, and a way to answer.
pub struct Attachment {
    pub deliveries: mpsc::Receiver<Delivery>,
    /// Links that ended: their peers get nothing more.
    pub gone: mpsc::Receiver<u64>,
    /// The host's `serve` socket: when it opens and closes, and Gateway's messages for this run's sessions.
    pub serving: mpsc::Receiver<Serving>,
    lines: mpsc::Sender<Line>,
}

/// Sends a run's answers to the host, from any task.
#[derive(Clone)]
pub struct Replier(mpsc::Sender<Line>);

impl Replier {
    /// Sends `message` to the phone on link `peer`, waiting while the host passes earlier ones on. False once the host
    /// is gone.
    pub async fn send(&self, peer: u64, message: Message) -> bool {
        self.0.send(Line::Send { peer, message }).await.is_ok()
    }

    /// Sends `message` to the session server on the host's `serve` socket. False once the host is gone.
    pub async fn serve_up(&self, message: Up) -> bool {
        self.0.send(Line::ServeUp { message }).await.is_ok()
    }

    /// Sends this run's device's half of a vouch on the host's offered computer. False once the host is gone.
    pub async fn vouch(&self, proof: Vouch) -> bool {
        self.0.send(Line::Vouch { proof }).await.is_ok()
    }
}

impl Attachment {
    /// Sends `message` to the phone on link `peer`, as [`Replier::send`].
    pub async fn send(&self, peer: u64, message: Message) -> bool {
        self.lines.send(Line::Send { peer, message }).await.is_ok()
    }

    pub fn replier(&self) -> Replier {
        Replier(self.lines.clone())
    }

    /// Names the threads this run owns now.
    pub fn threads(&self, threads: Vec<String>) -> bool {
        self.lines.try_send(Line::Attach { threads }).is_ok()
    }
}

/// Attaches to the link host in `dir`, owning `threads`. Fails when no host serves there. The attachment ends (its
/// receivers close) when the host goes.
#[cfg(unix)]
pub async fn attach(dir: &Path, threads: Vec<String>) -> io::Result<Attachment> {
    use tokio::io::AsyncWriteExt;
    let stream = tokio::net::UnixStream::connect(dir.join(SOCKET_FILE)).await?;
    let (read, mut write) = stream.into_split();
    let (lines, mut queue) = mpsc::channel::<Line>(256);
    let (delivered, deliveries) = mpsc::channel(256);
    let (ended, gone) = mpsc::channel(64);
    let (served, serving) = mpsc::channel(256);
    lines
        .try_send(Line::Attach { threads })
        .map_err(|_| io::Error::other("link: the attachment closed"))?;
    nexus_task::spawn(async move {
        while let Some(line) = queue.recv().await {
            let Ok(mut bytes) = serde_json::to_vec(&line) else {
                continue;
            };
            bytes.push(b'\n');
            if write.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });
    nexus_task::spawn(async move {
        let mut reader = tokio::io::BufReader::new(read);
        while let Some(line) = read_line(&mut reader).await {
            match line {
                Line::Deliver { peer, device, message } => {
                    if delivered.send(Delivery { peer, device, message }).await.is_err() {
                        break;
                    }
                }
                Line::Gone { peer } => {
                    let _ = ended.try_send(peer);
                }
                Line::ServeOpen { account } => {
                    if served.send(Serving::Open { account }).await.is_err() {
                        break;
                    }
                }
                Line::ServeDown { message } => {
                    if served.send(Serving::Down(Box::new(message))).await.is_err() {
                        break;
                    }
                }
                Line::ServeEnded => {
                    if served.send(Serving::Ended).await.is_err() {
                        break;
                    }
                }
                Line::VouchOffer { computer } => {
                    if computer.valid() && served.send(Serving::Offer(computer)).await.is_err() {
                        break;
                    }
                }
                Line::Vouched { computer_id } => {
                    let answer = Serving::Vouched {
                        computer_id,
                        refused: None,
                    };
                    if served.send(answer).await.is_err() {
                        break;
                    }
                }
                Line::VouchRefused { computer_id, code } => {
                    let answer = Serving::Vouched {
                        computer_id,
                        refused: Some(code),
                    };
                    if served.send(answer).await.is_err() {
                        break;
                    }
                }
                Line::Attach { .. }
                | Line::Send { .. }
                | Line::Sleep
                | Line::Yield
                | Line::ServeUp { .. }
                | Line::Vouch { .. } => {}
            }
        }
    });
    Ok(Attachment {
        deliveries,
        gone,
        serving,
        lines,
    })
}

/// Asks the link host in `dir` to hand its lock over, when a run hosts it: the desktop app and `nexus devices serve`
/// answer requests a run cannot. Waits until the host took the notice. Fails when no host serves there.
#[cfg(unix)]
pub async fn want(dir: &Path) -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::UnixStream::connect(dir.join(SOCKET_FILE)).await?;
    let mut bytes = serde_json::to_vec(&Line::Yield).map_err(io::Error::other)?;
    bytes.push(b'\n');
    stream.write_all(&bytes).await?;
    stream.shutdown().await?;
    // The host checks who connected when it accepts, so the socket stays open until it has read the line and closed.
    let mut rest = [0u8; 64];
    while stream.read(&mut rest).await? > 0 {}
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        // Short: a Unix socket's path is limited to about 100 bytes.
        PathBuf::from("/tmp").join(format!("nxl-{}", &uuid_like()[..8]))
    }

    fn uuid_like() -> String {
        let mut bytes = [0u8; 8];
        let _ = getrandom::fill(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn a_sleep_line_reads_back() {
        let json = serde_json::to_string(&Line::Sleep).expect("json");
        assert_eq!(json, r#"{"type":"sleep"}"#);
        assert!(matches!(serde_json::from_str::<Line>(&json), Ok(Line::Sleep)));
    }

    #[test]
    fn one_process_holds_the_lock() {
        let dir = dir();
        let first = try_lock(&dir).expect("lock").expect("first holds it");
        assert!(try_lock(&dir).expect("lock").is_none(), "a second does not");
        assert!(held(&dir));
        drop(first);
        assert!(!held(&dir));
        assert!(try_lock(&dir).expect("lock").is_some(), "free again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_run_gets_its_threads_messages_and_answers_back() {
        let dir = dir();
        let hub = Arc::new(Hub::default());
        let (stop_tx, stop) = watch::channel(false);
        let (replied, mut replies) = mpsc::unbounded_channel();
        let reply: Reply = Arc::new(move |peer, message| {
            let _ = replied.send((peer, message));
            Box::pin(async {})
        });
        let serving = nexus_task::spawn({
            let (hub, dir) = (hub.clone(), dir.clone());
            async move { hub.serve(&dir, reply, stop).await }
        });
        let mut run = loop {
            if let Ok(run) = attach(&dir, vec!["t1".into()]).await {
                break run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        while !hub.owns("t1") {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!hub.owns("t2"));
        let watch = Message::Unwatch { thread_id: "t1".into() };
        assert!(hub.forward("t1", 7, "dev_phone", watch.clone()).await);
        assert!(
            !hub.forward("t2", 7, "dev_phone", watch.clone()).await,
            "no run owns t2"
        );
        assert_eq!(
            run.deliveries.recv().await,
            Some(Delivery {
                peer: 7,
                device: "dev_phone".into(),
                message: watch
            })
        );
        assert!(run.send(7, Message::Pong { t: 1 }).await);
        assert_eq!(replies.recv().await, Some((7, Message::Pong { t: 1 })));
        hub.gone(7);
        assert_eq!(run.gone.recv().await, Some(7));
        let noticed = nexus_task::spawn({
            let hub = hub.clone();
            async move { hub.sleep_noticed().await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        will_sleep(&dir).await.expect("the host takes the notice");
        tokio::time::timeout(std::time::Duration::from_secs(5), noticed)
            .await
            .expect("the will-sleep notice reaches the host")
            .expect("task");
        let wanted = nexus_task::spawn({
            let hub = hub.clone();
            async move { hub.wanted().await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        want(&dir).await.expect("the host takes the notice");
        tokio::time::timeout(std::time::Duration::from_secs(5), wanted)
            .await
            .expect("a host is asked to hand over")
            .expect("task");
        let _ = stop_tx.send(true);
        let _ = serving.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The host's `serve` socket carries a run's sessions only while it is open: before, the run's lines go nowhere;
    /// while open, they come out with the run's number, Gateway's messages reach the run, and its going is told.
    #[tokio::test]
    async fn a_run_is_carried_on_the_hosts_serve_socket_only_while_it_is_open() {
        let dir = dir();
        let _lock = try_lock(&dir).expect("lock").expect("the host's");
        let hub = Arc::new(Hub::default());
        let (stop_tx, stop) = watch::channel(false);
        let reply: Reply = Arc::new(|_, _| Box::pin(async {}));
        let serving = nexus_task::spawn({
            let (hub, dir) = (hub.clone(), dir.clone());
            async move { hub.serve(&dir, reply, stop).await }
        });
        let mut run = loop {
            if let Ok(run) = attach(&dir, vec!["t1".into()]).await {
                break run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        while hub.run_of("t1").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let id = hub.run_of("t1").expect("attached");
        let row = |session: &str| Up::Delete {
            session_id: session.into(),
        };
        let wait = std::time::Duration::from_secs(5);
        // No socket yet: a line the run sends now is dropped, and the run hears nothing.
        assert!(run.replier().serve_up(row("before")).await);
        // The host reads a run's lines in order: once it has the next one, it has read that one.
        assert!(run.threads(vec!["t1".into(), "t2".into()]));
        while hub.run_of("t2").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(carries(&dir), None, "no socket open");
        let hello = Down::Viewers { ready: true };
        let mut carried = hub.carry("gw|org\nperson-a".into(), hello.clone());
        assert_eq!(
            carries(&dir).as_deref(),
            Some("gw|org\nperson-a"),
            "a run finds whose it carries"
        );
        async fn next(serving: &mut mpsc::Receiver<Serving>) -> Option<Serving> {
            tokio::time::timeout(std::time::Duration::from_secs(5), serving.recv())
                .await
                .expect("in time")
        }
        assert_eq!(
            next(&mut run.serving).await,
            Some(Serving::Open {
                account: "gw|org\nperson-a".into()
            })
        );
        assert_eq!(next(&mut run.serving).await, Some(Serving::Down(Box::new(hello))));
        assert!(run.replier().serve_up(row("s1")).await);
        let got = tokio::time::timeout(wait, carried.recv()).await.expect("in time");
        assert_eq!(
            got,
            Some(Carried::Up {
                run: id,
                message: Box::new(row("s1"))
            }),
            "not the line sent before"
        );
        let appended = Down::Watching {
            session_id: "s1".into(),
            viewers: 1,
        };
        assert!(hub.carry_down(id, appended.clone()).await);
        assert!(!hub.carry_down(id + 1, appended.clone()).await, "no such run");
        assert_eq!(next(&mut run.serving).await, Some(Serving::Down(Box::new(appended))));
        hub.uncarry();
        assert_eq!(next(&mut run.serving).await, Some(Serving::Ended));
        assert_eq!(carries(&dir), None, "closed");
        let mut carried = hub.carry("gw|org\nperson-a".into(), Down::Viewers { ready: false });
        drop(run);
        let got = tokio::time::timeout(wait, async {
            loop {
                match carried.recv().await {
                    Some(Carried::Detached { run }) => return run,
                    Some(_) => {}
                    None => panic!("the socket's receiver closed"),
                }
            }
        })
        .await
        .expect("in time");
        assert_eq!(got, id);
        let _ = stop_tx.send(true);
        let _ = serving.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A host that stops, or hands over, ends its runs' attachments: they look for the next host instead of waiting on
    /// one that serves no more.
    #[tokio::test]
    async fn a_host_that_stops_ends_its_runs_attachments() {
        let dir = dir();
        let hub = Arc::new(Hub::default());
        let (stop_tx, stop) = watch::channel(false);
        let reply: Reply = Arc::new(|_, _| Box::pin(async {}));
        let serving = nexus_task::spawn({
            let (hub, dir) = (hub.clone(), dir.clone());
            async move { hub.serve(&dir, reply, stop).await }
        });
        let mut run = loop {
            if let Ok(run) = attach(&dir, vec!["t1".into()]).await {
                break run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        while !hub.owns("t1") {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let _ = stop_tx.send(true);
        let _ = serving.await;
        let ended = tokio::time::timeout(std::time::Duration::from_secs(5), run.deliveries.recv())
            .await
            .expect("the attachment ends");
        assert_eq!(ended, None);
        assert!(!hub.owns("t1"), "the run is off the hub");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_a_vouch_gateway_could_take_goes_on() {
        let good = Vouch {
            device_id: "dev_cli-1.a".into(),
            issued_at: "2026-12-04T10:00:00.000Z".into(),
            device_signature: crate::auth::b64(&[7; 64]),
        };
        assert!(good.valid());
        let bad = [
            Vouch {
                device_id: "../dev".into(),
                ..good.clone()
            },
            Vouch {
                issued_at: String::new(),
                ..good.clone()
            },
            Vouch {
                device_signature: crate::auth::b64(&[7; 63]),
                ..good.clone()
            },
            Vouch {
                device_signature: "not base64".into(),
                ..good.clone()
            },
        ];
        for vouch in bad {
            assert!(!vouch.valid(), "{vouch:?}");
        }
        let offer = Offer {
            computer_id: "c1".into(),
            runner_device_id: "dev_desk".into(),
            name: "Mac".into(),
            generation: 1,
        };
        assert!(offer.valid());
        assert!(
            !Offer {
                computer_id: "c/1".into(),
                ..offer
            }
            .valid()
        );
    }

    /// A host that offers its computer: a carried run gets the offer after `serveOpen`, its vouch reaches the host once
    /// however often it sends it, and Gateway's answer reaches the run. A host that offers nothing passes no vouch on.
    #[tokio::test]
    async fn a_runs_vouch_reaches_the_offering_host_once_and_the_answer_comes_back() {
        let dir = dir();
        let _lock = try_lock(&dir).expect("lock").expect("the host's");
        let hub = Arc::new(Hub::default());
        let (stop_tx, stop) = watch::channel(false);
        let reply: Reply = Arc::new(|_, _| Box::pin(async {}));
        let serving = nexus_task::spawn({
            let (hub, dir) = (hub.clone(), dir.clone());
            async move { hub.serve(&dir, reply, stop).await }
        });
        let mut run = loop {
            if let Ok(run) = attach(&dir, vec!["t1".into()]).await {
                break run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        while hub.run_of("t1").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let id = hub.run_of("t1").expect("attached");
        let wait = std::time::Duration::from_secs(5);
        async fn next(serving: &mut mpsc::Receiver<Serving>) -> Option<Serving> {
            tokio::time::timeout(std::time::Duration::from_secs(5), serving.recv())
                .await
                .expect("in time")
        }
        let proof = Vouch {
            device_id: "dev_cli".into(),
            issued_at: "2026-12-04T10:00:00.000Z".into(),
            device_signature: crate::auth::b64(&[7; 64]),
        };
        let hello = Down::Viewers { ready: true };

        // No offer: the run hears none, and its vouch goes nowhere.
        let mut carried = hub.carry("gw|org\nperson-a".into(), hello.clone());
        assert!(matches!(next(&mut run.serving).await, Some(Serving::Open { .. })));
        assert_eq!(
            next(&mut run.serving).await,
            Some(Serving::Down(Box::new(hello.clone())))
        );
        assert!(run.replier().vouch(proof.clone()).await);
        assert!(
            run.replier()
                .serve_up(Up::Delete {
                    session_id: "s0".into()
                })
                .await
        );
        let got = tokio::time::timeout(wait, carried.recv()).await.expect("in time");
        assert!(matches!(got, Some(Carried::Up { .. })), "not a vouch: {got:?}");
        hub.uncarry();
        assert_eq!(next(&mut run.serving).await, Some(Serving::Ended));

        let offer = Offer {
            computer_id: "c_desk".into(),
            runner_device_id: "dev_desk".into(),
            name: "Mac".into(),
            generation: 3,
        };
        hub.offer(Some(offer.clone()));
        let mut carried = hub.carry("gw|org\nperson-a".into(), hello.clone());
        assert!(matches!(next(&mut run.serving).await, Some(Serving::Open { .. })));
        assert_eq!(next(&mut run.serving).await, Some(Serving::Offer(offer)));
        assert_eq!(next(&mut run.serving).await, Some(Serving::Down(Box::new(hello))));
        let forged = Vouch {
            device_signature: "short".into(),
            ..proof.clone()
        };
        assert!(run.replier().vouch(forged).await);
        assert!(run.replier().vouch(proof.clone()).await);
        assert!(run.replier().vouch(proof.clone()).await);
        assert!(
            run.replier()
                .serve_up(Up::Delete {
                    session_id: "s1".into()
                })
                .await
        );
        let mut vouches = Vec::new();
        loop {
            match tokio::time::timeout(wait, carried.recv()).await.expect("in time") {
                Some(Carried::Vouch { run, proof }) => vouches.push((run, proof)),
                Some(Carried::Up { .. }) => break,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(vouches, vec![(id, proof)], "the valid one, once");
        hub.vouched(id, "c_desk".into(), None);
        assert_eq!(
            next(&mut run.serving).await,
            Some(Serving::Vouched {
                computer_id: "c_desk".into(),
                refused: None
            })
        );
        hub.vouched(id, "c_desk".into(), Some("device_not_trusted".into()));
        assert_eq!(
            next(&mut run.serving).await,
            Some(Serving::Vouched {
                computer_id: "c_desk".into(),
                refused: Some("device_not_trusted".into())
            })
        );
        let _ = stop_tx.send(true);
        let _ = serving.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A run that sends far more than the host can pass on at once waits: every message reaches the phone, in order.
    #[tokio::test]
    async fn a_run_that_sends_faster_than_the_phone_reads_waits_and_loses_nothing() {
        let dir = dir();
        let hub = Arc::new(Hub::default());
        let (stop_tx, stop) = watch::channel(false);
        let (replied, mut replies) = mpsc::channel(1);
        let reply: Reply = Arc::new(move |peer, message| {
            let replied = replied.clone();
            Box::pin(async move {
                // A phone's link that reads slowly.
                tokio::time::sleep(std::time::Duration::from_micros(200)).await;
                let _ = replied.send((peer, message)).await;
            })
        });
        let serving = nexus_task::spawn({
            let (hub, dir) = (hub.clone(), dir.clone());
            async move { hub.serve(&dir, reply, stop).await }
        });
        let run = loop {
            if let Ok(run) = attach(&dir, vec!["t1".into()]).await {
                break run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        const MANY: i64 = 2_000;
        let replier = run.replier();
        let sending = nexus_task::spawn(async move {
            for t in 0..MANY {
                assert!(replier.send(7, Message::Pong { t }).await, "the host is up");
            }
        });
        for t in 0..MANY {
            let got = tokio::time::timeout(std::time::Duration::from_secs(10), replies.recv())
                .await
                .expect("in time");
            assert_eq!(got, Some((7, Message::Pong { t })));
        }
        sending.await.expect("every send went through");
        let _ = stop_tx.send(true);
        let _ = serving.await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
