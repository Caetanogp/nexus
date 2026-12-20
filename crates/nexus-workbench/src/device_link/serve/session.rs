//! One open `serve` socket: `hello` both ways, then the sessions' list rows and events up, and commands, requests and
//! viewers down.
//!
//! Uploads start from what Gateway's `hello` says it holds, live sessions first, then the newest; at most two
//! sessions upload at once, one `append` each. A live session's events go up every 10 s, at once while someone
//! watches it. Gateway's `seq_gap` resends from the seq it expects; `seq_conflict` uploads the session again under a
//! new id; `session_store_full` stops every upload and tells the panel, so nothing is dropped without a word.
//!
//! Migration: sealed sync leaves a session alone once Gateway confirms it holds it, by its `appended` or its `hello`
//! (`Workbench::held_sessions`). Once Gateway holds the session's last event, its sealed copy and key copies go, under
//! the session's sync lock, but only while Gateway says every phone reads the session server (`viewersReady`, in the
//! `hello` and in each `viewers` message).
//!
//! The link host's socket also carries the attached runs' sessions ([`super::carry`]). A run serves its own sessions
//! the same way, through the host ([`carried`]): it says no `hello` and answers no request.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nexus_link::local::{Carried, Hub, Offer, Vouch};
use nexus_link::serve::Link;
use nexus_link::serve_message::{Down, EVENTS_PER_APPEND, Summary, Up};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::carry::Carriage;
use super::plan;
use crate::device_link::host::{Computer, State};
use crate::session_sync::{Backend, Identity};
use crate::store::{Kept, Served};

/// How often the socket looks for new events and changed list rows.
const TICK: Duration = Duration::from_millis(250);
/// How often a live session nobody watches uploads.
const UPLOAD_GAP: Duration = Duration::from_secs(10);
/// How many sessions upload at once.
const UPLOADING: usize = 2;
/// How often a watched session's `control` is read again.
const CONTROL_EVERY: Duration = Duration::from_secs(5);
/// How long after a failed delete a sealed copy is tried again.
const SEALED_RETRY: Duration = Duration::from_secs(60);

/// What one socket knows about the sessions it serves.
#[derive(Default)]
struct Uploads {
    /// The last seq Gateway holds, by the session's id there. -1: none.
    held: HashMap<String, i64>,
    /// The last seq of the `append` that waits for its `appended`, by the session's id there.
    in_flight: HashMap<String, i64>,
    /// The list row last sent, by sync id.
    rows: HashMap<String, Row>,
    /// When each session last uploaded.
    uploaded: HashMap<String, Instant>,
    viewers: HashMap<String, u32>,
    /// The `control` last sent, by the session's id there, and when.
    controls: HashMap<String, ((bool, Option<&'static str>), Instant)>,
    /// Sessions another computer holds.
    others: HashSet<String>,
    /// Gateway's store is full: nothing uploads on this socket.
    full: bool,
    /// When a sealed copy whose delete failed is tried again, by the session's id there.
    sealed_retry: HashMap<String, Instant>,
}

/// A session's list row as last sent: a change to any part of it sends it again.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    server_id: String,
    updated_at: i64,
    status: &'static str,
    archived: bool,
    summary: Summary,
}

/// The parts of the link host one socket uses.
struct Serving {
    computer: Arc<dyn Computer>,
    backend: Arc<dyn Backend>,
    /// Who the computer is, for a request. None for a run the host carries: the host answers requests.
    state: Option<State>,
    identity: Identity,
    up: mpsc::UnboundedSender<Up>,
    full: Arc<dyn Fn() + Send + Sync>,
    /// Where the sessions run, as the device link's events name it.
    origin: Option<Value>,
}

/// The `account` line a carried run checks against its own: `scope\nuser`.
pub(crate) fn account(identity: &Identity) -> String {
    format!("{}\n{}", identity.scope, identity.user)
}

/// Serves one open socket until Gateway or the link host closes it. It carries the sessions of the runs attached to
/// `hub` beside the computer's own.
pub(super) async fn run(
    computer: Arc<dyn Computer>,
    state: State,
    link: Link,
    full: Arc<dyn Fn() + Send + Sync>,
    hub: Arc<Hub>,
) {
    let hello = Up::Hello {
        name: state.info.name.clone(),
        generation: state.info.generation,
        capabilities: computer.capabilities(),
        features: Vec::new(),
    };
    let backend = state.backend.clone();
    // The runner device offers its computer to the runs it carries, to vouch for their devices (`machine.rs`).
    hub.offer(computer.vouches().then(|| Offer {
        computer_id: state.info.computer_id.clone(),
        runner_device_id: state.device.clone(),
        name: state.info.name.clone(),
        generation: state.info.generation,
    }));
    serve(computer, backend, Some(state), link, full, Some((hello, hub))).await;
}

/// Serves an attached run's own sessions on the link host's socket (`link`, from the host's `serveDown` lines and to
/// its `serveUp` lines), until the host closes it.
pub(crate) async fn carried(computer: Arc<dyn Computer>, backend: Arc<dyn Backend>, link: Link) {
    serve(computer, backend, None, link, Arc::new(|| {}), None).await;
}

async fn serve(
    computer: Arc<dyn Computer>,
    backend: Arc<dyn Backend>,
    state: Option<State>,
    link: Link,
    full: Arc<dyn Fn() + Send + Sync>,
    host: Option<(Up, Arc<Hub>)>,
) {
    let Link { outbox, mut inbox } = link;
    // One queue, sent in order: a command's states, replies and uploads never pass each other.
    let (up, mut queued) = mpsc::unbounded_channel::<Up>();
    let forward = nexus_task::spawn(async move {
        while let Some(message) = queued.recv().await {
            if outbox.send(message).await.is_err() {
                break;
            }
        }
    });
    let (hello, hub) = host.unzip();
    if let Some(hello) = hello {
        let _ = up.send(hello);
    }
    let identity = backend.identity().clone();
    let origin = computer
        .workbench()
        .store()
        .computer_origin(&identity.scope, &identity.user)
        .ok()
        .and_then(|origin| serde_json::to_value(origin).ok());
    let serving = Serving {
        computer,
        backend,
        state,
        identity,
        up,
        full,
        origin,
    };
    let mut uploads = Uploads::default();
    // Nothing uploads before Gateway says what it holds.
    let said = loop {
        let Some(down) = inbox.recv().await else {
            return forward.abort();
        };
        match &down {
            Down::Hello {
                sessions,
                viewers_ready,
                ..
            } => {
                serving.wb().set_viewers_ready(&serving.identity, *viewers_ready);
                uploads.held = sessions
                    .iter()
                    .map(|held| (held.session_id.clone(), held.last_seq))
                    .collect();
                for kept in serving.kept().values() {
                    if uploads.held.contains_key(&kept.server_id) {
                        serving.confirm(kept);
                    }
                }
            }
            Down::Viewers { ready } => {
                serving.wb().set_viewers_ready(&serving.identity, *ready);
                continue;
            }
            _ => continue,
        }
        break down;
    };
    // The attached runs' sessions go up beside this computer's own, while this socket is open.
    let mut carriage = hub.map(|hub| {
        let carried = hub.carry(account(&serving.identity), said);
        (Carriage::new(hub), carried)
    });
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let from_runs = async {
            match carriage.as_mut() {
                Some((_, carried)) => carried.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            down = inbox.recv() => match down {
                Some(down) => serving.down_or_carry(&mut uploads, carriage.as_ref().map(|(carriage, _)| carriage), down).await,
                None => break,
            },
            carried = from_runs => match (carried, carriage.as_mut()) {
                (Some(Carried::Vouch { run, proof }), Some((carriage, _))) => serving.vouch(carriage.hub().clone(), run, proof),
                (Some(carried), Some((carriage, _))) => {
                    for up in carriage.up(carried) {
                        serving.send(up);
                    }
                }
                _ => {}
            },
            _ = tick.tick() => serving.tick(&mut uploads).await,
        }
    }
    if let Some((carriage, _)) = carriage {
        carriage.hub().uncarry();
    }
    forward.abort();
}

impl Serving {
    /// Gateway's message: to the attached run whose session it names, else this computer's. `viewers` and a full
    /// store go to both.
    async fn down_or_carry(&self, uploads: &mut Uploads, carriage: Option<&Carriage>, down: Down) {
        if let Some(carriage) = carriage {
            if Carriage::for_all(&down) {
                carriage.hub().carry_all(down.clone());
            } else if let Some(run) = carriage.run_for(&down, |session| self.holds(session)) {
                if !carriage.hub().carry_down(run, down.clone()).await
                    && let Down::Command { id, .. } = &down
                {
                    self.command_state(id, "rejected", Some("unknown_thread"));
                }
                return;
            }
        }
        self.down(uploads, down).await;
    }

    /// Sends run `run`'s vouch to Gateway beside this computer's half, as its runner device, and tells the run the
    /// answer. Only a host that offered its computer gets one ([`Hub::offer`]).
    fn vouch(&self, hub: Arc<Hub>, run: u64, proof: Vouch) {
        let Some(state) = self.state.clone() else { return };
        nexus_task::spawn(async move {
            let answer = crate::device_link::machine::vouch(&state, &proof).await;
            if let Err(code) = &answer {
                eprintln!("nexus-workbench: device link: Gateway did not take a vouch for a device here ({code})");
            }
            hub.vouched(run, state.info.computer_id, answer.err());
        });
    }

    /// Whether this computer's own store put `session` on the server.
    fn holds(&self, session: &str) -> bool {
        self.kept().values().any(|kept| kept.server_id == session)
    }

    fn wb(&self) -> &crate::Workbench {
        self.computer.workbench()
    }

    fn send(&self, up: Up) {
        let _ = self.up.send(up);
    }

    /// This computer's synced sessions, which of them it answers for (a CLI run answers its own only), and the ones it
    /// put on the session server. One read of the store: a session that binds again under a new sync id
    /// (`Store::reseal_served`) never shows its old id in one list and its new id in the other.
    fn sessions(&self) -> (Vec<Served>, Vec<Served>, HashMap<String, Kept>) {
        let (all, kept) = {
            let store = self.wb().store();
            let all = store.served(&self.identity).unwrap_or_default();
            (all, store.kept(&self.identity).unwrap_or_default())
        };
        let kept = kept.into_iter().map(|kept| (kept.sync_id.clone(), kept)).collect();
        let mut own: Vec<Served> = all
            .iter()
            .filter(|session| self.computer.owns(&self.identity, &session.sync_id).is_some())
            .cloned()
            .collect();
        plan::order(&mut own);
        (all, own, kept)
    }

    fn kept(&self) -> HashMap<String, Kept> {
        let kept = self.wb().store().kept(&self.identity).unwrap_or_default();
        kept.into_iter().map(|kept| (kept.sync_id.clone(), kept)).collect()
    }

    /// Gateway said it holds `kept`: sealed sync leaves it alone from now on (`Workbench::held_sessions`).
    fn confirm(&self, kept: &Kept) {
        if !kept.confirmed {
            let _ = self.wb().store().confirm_served(&self.identity, &kept.sync_id);
        }
    }

    /// The session's id on the server, kept from now on. Sealed sync goes on until Gateway confirms it ([`Self::confirm`]).
    fn server_id(&self, kept: &mut HashMap<String, Kept>, session: &Served) -> String {
        if let Some(kept) = kept.get(&session.sync_id) {
            return kept.server_id.clone();
        }
        let _ = self
            .wb()
            .store()
            .keep_served(&self.identity, &session.sync_id, &session.local);
        session.sync_id.clone()
    }

    async fn tick(&self, uploads: &mut Uploads) {
        let (all, own, mut kept) = self.sessions();
        // A session whose binding is gone leaves the server too.
        let present: HashSet<&str> = all.iter().map(|session| session.sync_id.as_str()).collect();
        for gone in kept.values().filter(|kept| !present.contains(kept.sync_id.as_str())) {
            self.send(Up::Delete {
                session_id: gone.server_id.clone(),
            });
            let _ = self.wb().store().forget_served(&self.identity, &gone.sync_id);
            uploads.rows.remove(&gone.sync_id);
        }
        for session in &own {
            let server_id = self.server_id(&mut kept, session);
            if uploads.others.contains(&server_id) {
                continue;
            }
            self.row(uploads, session, &server_id);
            if !uploads.full {
                self.upload(uploads, session, &server_id);
            }
        }
        self.controls(uploads, &own, &kept).await;
        self.migrate(uploads, &own, &kept).await;
    }

    /// Deletes the sealed copy and key copies of one session Gateway now holds whole, with sealed sync's own delete
    /// (`DELETE /v1/threads/{t}`), and keeps that it is gone. One a tick; a failure waits [`SEALED_RETRY`]. It holds
    /// the session's sync lock, so no sealed upload runs beside it, and sealed sync skips the session after it. Only
    /// while Gateway says every phone reads the session server (`Workbench::viewers_ready`): until then, phones that
    /// read only sealed sync need the copy.
    async fn migrate(&self, uploads: &mut Uploads, own: &[Served], kept: &HashMap<String, Kept>) {
        if !self.wb().viewers_ready(&self.identity) {
            return;
        }
        let now = Instant::now();
        for session in own {
            let Some(kept) = kept.get(&session.sync_id).filter(|kept| !kept.sealed_deleted) else {
                continue;
            };
            if uploads.sealed_retry.get(&kept.server_id).is_some_and(|due| *due > now) {
                continue;
            }
            let held = uploads.held.get(&kept.server_id).copied();
            if !plan::whole(held, session.last) {
                continue;
            }
            let lock = self.wb().session_sync_lock(&session.local);
            // A sealed upload holds it: try on a later tick, so Gateway's messages are read meanwhile.
            let Ok(_sealing) = lock.try_lock() else {
                continue;
            };
            // Read under the lock: a sealed upload that just ended may have changed the sealed copy.
            let target = self.wb().store().sync_target(&session.local).ok().flatten();
            let Some(target) = target.filter(|target| target.identity == self.identity && !target.deleted) else {
                continue;
            };
            if !plan::sealed_copy_goes(held, session.last, target.confirmed, target.epoch) {
                continue;
            }
            match self.backend.delete(&kept.sync_id).await {
                Ok(()) => {
                    let _ = self.wb().store().mark_sealed_deleted(&self.identity, &kept.sync_id);
                }
                Err(error) => {
                    eprintln!("nexus-workbench: session server: a sealed copy stays for now ({error})");
                    uploads.sealed_retry.insert(kept.server_id.clone(), now + SEALED_RETRY);
                }
            }
            return;
        }
    }

    /// Sends the session's list row when it changed.
    fn row(&self, uploads: &mut Uploads, session: &Served, server_id: &str) {
        let row = Row {
            server_id: server_id.to_string(),
            updated_at: session.updated_at,
            status: plan::status(&session.status, session.last),
            archived: session.archived,
            summary: Summary {
                title: session.title.clone(),
                project_name: session.project_name.clone(),
                project_path: session.project_path.clone(),
                agent: session.agent.clone(),
                model: session.model.clone(),
                origin: self.origin.clone(),
            },
        };
        if uploads.rows.get(&session.sync_id) == Some(&row) {
            return;
        }
        self.send(Up::Session {
            session_id: server_id.to_string(),
            summary: row.summary.clone(),
            status: row.status.to_string(),
            archived: session.archived.then_some(true),
        });
        uploads.rows.insert(session.sync_id.clone(), row);
    }

    /// Sends the session's next `append`, when it has events Gateway does not hold and its turn has come.
    fn upload(&self, uploads: &mut Uploads, session: &Served, server_id: &str) {
        if uploads.in_flight.contains_key(server_id) || uploads.in_flight.len() >= UPLOADING {
            return;
        }
        let held = uploads.held.get(server_id).copied().unwrap_or(-1);
        // Local events number from 1, the server's from 0.
        if session.last - 1 <= held {
            return;
        }
        let watched = uploads.viewers.get(server_id).is_some_and(|viewers| *viewers > 0);
        let waited = uploads
            .uploaded
            .get(server_id)
            .is_none_or(|at| at.elapsed() >= UPLOAD_GAP);
        if plan::live(session) && !watched && !waited {
            return;
        }
        // The device link's own events, as a watching phone gets them (`watch.rs`).
        let target = self.wb().store().sync_target(&session.local).ok().flatten();
        let Some(target) = target.filter(|target| target.identity == self.identity && !target.deleted) else {
            return;
        };
        let Ok((header, raw)) = self.wb().store().link_events(&target, held + 1, EVENTS_PER_APPEND) else {
            return;
        };
        let objects = raw
            .into_iter()
            .map(|event| crate::device_link::watch::event_object(&header, event))
            .collect();
        let events = plan::append(objects);
        let (Some(first), Some(last)) = (events.first(), events.last()) else {
            return;
        };
        if first.seq != held + 1 {
            // A hole in the local numbers: nothing to send that Gateway would take.
            return;
        }
        uploads.in_flight.insert(server_id.to_string(), last.seq);
        uploads.uploaded.insert(server_id.to_string(), Instant::now());
        self.send(Up::Append {
            session_id: server_id.to_string(),
            events,
        });
    }

    /// Sends whether commands run now for each watched session, when it changed or every few seconds.
    async fn controls(&self, uploads: &mut Uploads, own: &[Served], kept: &HashMap<String, Kept>) {
        let performer = self.computer.performer();
        for session in own {
            let Some(server_id) = kept.get(&session.sync_id).map(|kept| kept.server_id.clone()) else {
                continue;
            };
            if !uploads.viewers.get(&server_id).is_some_and(|viewers| *viewers > 0) {
                continue;
            }
            let fresh = uploads
                .controls
                .get(&server_id)
                .is_some_and(|(_, at)| at.elapsed() < CONTROL_EVERY);
            if fresh {
                continue;
            }
            let now = self
                .wb()
                .control_state(self.backend.as_ref(), None, &session.local, performer.as_ref())
                .await;
            let changed = uploads.controls.get(&server_id).map(|(sent, _)| *sent) != Some(now);
            uploads.controls.insert(server_id.clone(), (now, Instant::now()));
            if changed {
                self.send(Up::Control {
                    session_id: server_id,
                    enabled: now.0,
                    reason: now.1.map(String::from),
                });
            }
        }
    }

    async fn down(&self, uploads: &mut Uploads, down: Down) {
        match down {
            Down::Appended {
                session_id,
                last_seq,
                placeholders,
            } => {
                if !placeholders.is_empty() {
                    eprintln!(
                        "nexus-workbench: session server: {} events stand as placeholders",
                        placeholders.len()
                    );
                }
                uploads.in_flight.remove(&session_id);
                if let Some(kept) = self.kept().values().find(|kept| kept.server_id == session_id) {
                    self.confirm(kept);
                }
                uploads.held.insert(session_id, last_seq);
            }
            Down::Error {
                code,
                session_id,
                expected,
                id,
            } => self.error(uploads, &code, session_id, expected, id),
            Down::Viewers { ready } => self.wb().set_viewers_ready(&self.identity, ready),
            Down::Watching { session_id, viewers } => {
                uploads.viewers.insert(session_id.clone(), viewers);
                // The next tick sends `control` for it at once.
                uploads.controls.remove(&session_id);
            }
            Down::Command {
                id,
                session_id,
                action,
                device,
                issued_at,
                expires_at,
            } => {
                let expiry = plan::command_expiry(&action, &issued_at, &expires_at);
                self.command(id, &session_id, action, device, expiry)
            }
            Down::Request {
                id,
                request,
                device,
                expires_at,
            } => self.request(id, request, device, &expires_at),
            _ => {}
        }
    }

    fn error(
        &self,
        uploads: &mut Uploads,
        code: &str,
        session_id: Option<String>,
        expected: Option<i64>,
        id: Option<String>,
    ) {
        match (code, session_id) {
            ("seq_gap", Some(session)) => {
                uploads.in_flight.remove(&session);
                uploads.held.insert(session, expected.unwrap_or(0) - 1);
            }
            ("seq_conflict", Some(session)) => {
                // Another history holds this id: the session goes up again, whole, under a new one.
                uploads.in_flight.remove(&session);
                let kept = self.kept();
                let Some(kept) = kept.values().find(|kept| kept.server_id == session) else {
                    return;
                };
                let renamed = uuid::Uuid::now_v7().hyphenated().to_string();
                if self
                    .wb()
                    .store()
                    .rename_served(&self.identity, &kept.sync_id, &renamed)
                    .is_ok()
                {
                    uploads.rows.remove(&kept.sync_id);
                    uploads.held.insert(renamed, -1);
                }
            }
            ("session_store_full", _) => {
                eprintln!("nexus-workbench: session server: Gateway's store is full; uploads stop");
                uploads.full = true;
                uploads.in_flight.clear();
                (self.full)();
            }
            ("session_other_computer", Some(session)) => {
                uploads.in_flight.remove(&session);
                uploads.others.insert(session);
            }
            (code, _) => eprintln!(
                "nexus-workbench: session server: Gateway answered {code}{}",
                id.map(|id| format!(" for {id}")).unwrap_or_default()
            ),
        }
    }

    fn command_state(&self, id: &str, state: &str, reason: Option<&str>) {
        self.send(Up::CommandState {
            id: id.to_string(),
            state: state.to_string(),
            reason: reason.map(String::from),
        });
    }

    /// Runs a command through the link's checks (`Workbench::control_direct`); its states go back in order. Gateway's
    /// queue keeps a command until `expiry` (`plan::command_expiry`): a `send` to a sleeping computer runs when it wakes.
    fn command(&self, id: String, session_id: &str, action: Value, device: String, expiry: Option<i64>) {
        if expiry.is_some_and(|at| at < self.backend.control_now()) {
            return self.command_state(&id, "rejected", Some("expired"));
        }
        let kept = self.kept();
        let Some(sync_id) = kept
            .values()
            .find(|kept| kept.server_id == session_id)
            .map(|kept| kept.sync_id.clone())
            .filter(|sync_id| self.computer.owns(&self.identity, sync_id).is_some())
        else {
            return self.command_state(&id, "rejected", Some("unknown_thread"));
        };
        let wb = self.wb().clone();
        let backend = self.backend.clone();
        let performer = self.computer.performer();
        let up = self.up.clone();
        nexus_task::spawn(async move {
            let command = nexus_link::message::Command {
                id: id.clone(),
                thread_id: sync_id,
                action,
            };
            let state = move |state: &str, reason: Option<&str>| {
                let _ = up.send(Up::CommandState {
                    id: id.clone(),
                    state: state.into(),
                    reason: reason.map(String::from),
                });
            };
            wb.control_direct(backend.as_ref(), &device, command, performer.as_ref(), &state)
                .await;
        });
    }

    /// Answers a request through the link's request code (`Api::link_request`): the bare operation goes in the
    /// request body a phone seals today, issued now for this computer, and expiring when Gateway's `expires_at` says
    /// (`plan::request_expiry`).
    fn request(&self, id: String, request: Value, device: String, expires_at: &Value) {
        // A carried run: the host answers requests, and passes none on.
        let Some(state) = self.state.as_ref() else { return };
        let now = self.backend.control_now();
        let expiry = plan::request_expiry(now, expires_at);
        let body = request_body(state, &id, request, &device, now, expiry);
        let computer = self.computer.clone();
        let up = self.up.clone();
        nexus_task::spawn(async move {
            let reply = computer.request(&device, body).await;
            let _ = up.send(Up::Reply { id, reply });
        });
    }
}

/// The body `Api::link_request` reads for a request from the socket: `request` is the phone's bare operation
/// (`packages/kit/src/fixtures/served-requests.json`), issued `now` for this computer and expiring at `expiry`.
fn request_body(state: &State, id: &str, request: Value, device: &str, now: i64, expiry: i64) -> Value {
    json!({
        "version": 1,
        "kind": "computerRequest",
        "scope": {
            "gateway": state.access.gateway,
            "tenantId": state.access.tenant_id,
            "personId": state.access.person_id,
        },
        "computerId": state.info.computer_id,
        "id": id,
        "senderDeviceId": device,
        "runnerDeviceId": state.device,
        "generation": state.info.generation,
        "issuedAt": now,
        "expiresAt": expiry,
        "operation": request,
    })
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
