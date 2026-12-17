//! The run-once loop for phone commands. The desktop's runner and each `nexus claude` or `nexus codex` run
//! share it. Each verified command is claimed, reserved before its side effect, performed or rejected, then finished.
//! What "performed" means is the runner's own: a [`Performer`].
//!
//! The desktop takes the commands of every synced thread on this computer (`control_sessions_once`). A CLI run takes
//! only its own thread's commands ([`ThreadControl`]): two runs share one device inbox, and neither claims the other's.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::time::Instant;

use super::control::notices::{self, Rejection};
use super::control::{Action, Command, Refused};
use super::{Backend, ContentPolicy, FailureKind, Identity, Target, remote};
use crate::{Result, Workbench};

/// How often a thread's lease is published again. Gateway keeps one for 45 seconds.
const RENEW: Duration = Duration::from_secs(15);
/// How long a content policy read is used again instead of read. Every run on this computer checks the policy each
/// pass; they share one read per pass, and a changed policy still applies at the next pass.
const POLICY_REUSE: Duration = super::CONTROL_INTERVAL;
/// The longest wait before a failed lease, or a failed inbox read, is sent again. The wait doubles from
/// [`super::CONTROL_INTERVAL`] with each failure in a row, so a refusal (a 429, a device Gateway does not trust) is not
/// answered with another request every pass.
const LEASE_RETRY_MAX: Duration = Duration::from_secs(32);
/// At most one notice per thread in this long for commands whose sender did not verify: a hostile Gateway could
/// otherwise fill a session with them.
pub(crate) const UNVERIFIED_NOTICE_EVERY: Duration = Duration::from_secs(10 * 60);
/// How long a failed policy read may use the last policy read. A brief Gateway failure leaves Phone control on; a
/// lasting one turns it off, since the failure may be a policy this computer cannot read.
pub const POLICY_GRACE: Duration = Duration::from_secs(120);

/// The last content policy read: for whom, and when.
pub(crate) type ReadPolicy = (Identity, Instant, ContentPolicy);

/// How many more times a claim whose answer was lost is sent, and the first wait before it (it grows each time).
const CLAIM_RETRIES: u32 = 2;
const CLAIM_RETRY_WAIT: Duration = Duration::from_secs(1);

/// What a runner does with a verified, reserved command.
pub trait Performer: Send + Sync {
    /// Whether this runner can apply commands now. While it cannot, its lease is disabled and no command is read.
    fn ready(&self) -> bool;
    /// Whether this runner's agent ended for good. A CLI run's lease then ends at once
    /// ([`Workbench::control_thread_end`]), and the phone reads the session offline, not "Remote control off".
    fn ended(&self) -> bool {
        false
    }
    /// Runs `action` on `local`, the workbench thread. An error rejects the command. Its words stay out of the log.
    fn perform<'a>(&'a self, local: &'a str, waited: Option<i64>, action: Action) -> BoxFuture<'a, Result<()>>;
}

/// The CLI's stored Phone control switch for `identity` (`nexus devices control`), in the CLI's own store, as the
/// desktop keeps its own. Off until the person turns it on. It is what approvals reads: read [`cli_control_in`].
pub fn cli_control(store: &crate::store::Store, identity: &super::Identity) -> Result<bool> {
    store.control_enabled(identity)
}

/// The CLI's Phone control switch under `trust`, as a CLI run reads it at each pass. Under approvals, the stored
/// switch. Under Gateway's trust, the person's own choice on this computer: off until they turn it on.
pub fn cli_control_in(
    store: &crate::store::Store,
    identity: &super::Identity,
    trust: super::DeviceTrust,
) -> Result<bool> {
    store.control_enabled_in(identity, trust)
}

pub fn set_cli_control(store: &crate::store::Store, identity: &super::Identity, enabled: bool) -> Result<()> {
    store.set_control_enabled(identity, enabled)
}

/// The CLI service's Remote control (`nexus devices serve`): the CLI's switch, scoped to the phones this computer
/// granted. Under approvals only a granted device may control it, as the desktop's pairing preview scopes it. Under
/// Gateway's trust any of the person's trusted devices may, as on the desktop. A device revoked here may not, in either.
pub fn set_granted_control(
    store: &crate::store::Store,
    identity: &super::Identity,
    trust: super::DeviceTrust,
    enabled: bool,
) -> Result<()> {
    store.set_granted_control(identity, trust, enabled)
}

/// The devices this computer granted control, oldest first: the phones a connection code approved
/// (`Api::phone_invitation_approve`).
pub fn device_grants(store: &crate::store::Store, identity: &super::Identity) -> Result<Vec<String>> {
    store.control_grants(identity)
}

/// Takes a device's grant back and revokes it on this computer, in either trust. Answers whether it had a grant.
pub fn revoke_device_grant(store: &crate::store::Store, identity: &super::Identity, device_id: &str) -> Result<bool> {
    store.control_revoke(identity, device_id)
}

/// Grants a device control of this computer again and lifts a revoke here, leaving the switch as it is.
pub fn regrant_device(store: &crate::store::Store, identity: &super::Identity, device_id: &str) -> Result<()> {
    store.control_regrant(identity, device_id)
}

/// The devices revoked on this computer ([`revoke_device_grant`]), oldest first.
pub fn revoked_devices(store: &crate::store::Store, identity: &super::Identity) -> Result<Vec<String>> {
    store.control_revoked(identity)
}

/// One CLI run's thread, and the lease this process last published for it. Only the lease pass writes it, so the
/// command pass can run beside it.
pub struct ThreadControl {
    local: String,
    leased: Mutex<Option<(Instant, bool)>>,
    /// The last lease pass found Phone control on, and Gateway holds an enabled lease. The inbox is read only then.
    open: AtomicBool,
    /// Gateway took the run's last lease ([`Workbench::control_thread_end`]), or no longer has its thread. No lease
    /// follows it.
    ended: AtomicBool,
    /// The failed leases in a row, and when the last one failed. No lease is sent again before [`lease_retry`] passes.
    failed: Mutex<Option<(Instant, u32)>>,
}

/// How long after `failures` failed leases in a row the next one waits.
fn lease_retry(failures: u32) -> Duration {
    (super::CONTROL_INTERVAL * (1 << failures.min(5))).min(LEASE_RETRY_MAX)
}

impl ThreadControl {
    /// `local` is the run's workbench thread (`cli_thread`).
    pub fn new(local: impl Into<String>) -> Self {
        ThreadControl {
            local: local.into(),
            leased: Mutex::new(None),
            open: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            failed: Mutex::new(None),
        }
    }

    /// The run's workbench thread.
    pub fn local(&self) -> &str {
        &self.local
    }

    /// Whether Gateway took the run's last lease.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Whether the last lease this process published was enabled.
    pub fn enabled(&self) -> bool {
        self.leased().is_some_and(|(_, enabled)| enabled)
    }

    fn leased(&self) -> Option<(Instant, bool)> {
        *self.leased.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lease(&self, enabled: bool) {
        *self.leased.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), enabled));
        *self.failed.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Whether a failed lease still waits before it is sent again.
    fn waiting(&self) -> bool {
        self.failed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some_and(|(at, failures)| at.elapsed() < lease_retry(failures))
    }

    /// Counts a failed lease, or ends the run's control when Gateway no longer has its thread.
    fn lease_failed(&self, failure: FailureKind) {
        if failure == FailureKind::ThreadGone {
            self.ended.store(true, Ordering::SeqCst);
            return;
        }
        let mut failed = self.failed.lock().unwrap_or_else(|p| p.into_inner());
        let failures = failed.map_or(0, |(_, failures)| failures.saturating_add(1));
        *failed = Some((Instant::now(), failures));
    }
}

impl Workbench {
    /// Runs one CLI run's phone control until dropped. Leases renew on their own ticker: a phone command can run for
    /// minutes, and a lapsed lease shows the terminal offline on the phone.
    pub async fn run_thread_control(&self, control: &ThreadControl, performer: &dyn Performer) {
        let leases = async {
            let mut ticks = tokio::time::interval(super::CONTROL_INTERVAL);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                // Without the mailbox the run takes its commands over the device link (`run_thread_link`).
                if self.legacy_mailbox() {
                    self.control_thread_lease_once(control, performer).await;
                }
            }
        };
        let wake = std::sync::Arc::new(tokio::sync::Notify::new());
        let commands = async {
            let mut ticks = tokio::time::interval(super::CONTROL_INTERVAL);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last = Instant::now();
            loop {
                // A command queued for this computer wakes the pass at once. The tick stays the backstop, slower while
                // the live stream is open ([`super::LIVE_BACKSTOP`]).
                let ticked = tokio::select! {
                    _ = ticks.tick() => true,
                    () = wake.notified() => false,
                };
                if ticked && self.command_backstop_waits(last) {
                    continue;
                }
                last = Instant::now();
                if self.legacy_mailbox() {
                    self.control_thread_commands_once(control, performer).await;
                }
            }
        };
        tokio::join!(leases, commands, self.control_thread_watch(control, wake.clone()));
    }

    /// Follows the live command stream (`watch_control`) while the run's inbox is open, so a run that reads no commands
    /// opens no stream. The stream wakes on any command for this computer; the pass still reads only this thread's.
    async fn control_thread_watch(&self, control: &ThreadControl, wake: std::sync::Arc<tokio::sync::Notify>) {
        // A flag read: checked often, so the stream opens soon after the lease pass opens the inbox.
        let open = |wanted: bool| async move {
            while control.open.load(Ordering::SeqCst) != wanted {
                tokio::time::sleep(super::INTERVAL).await;
            }
        };
        loop {
            open(true).await;
            tokio::select! {
                () = self.watch_control(super::Wakes { commands: wake.clone(), ..Default::default() }) => {},
                () = open(false) => {},
            }
        }
    }

    /// One pass for one CLI run: publish its thread's lease, deliver its results, then run its own commands.
    pub async fn control_thread_once(&self, control: &ThreadControl, performer: &dyn Performer) {
        self.control_thread_lease_once(control, performer).await;
        self.control_thread_commands_once(control, performer).await;
    }

    /// Publishes the run's lease when it is due. It is enabled only while Phone control is on here, the content policy
    /// allows it and `performer` is ready.
    pub async fn control_thread_lease_once(&self, control: &ThreadControl, performer: &dyn Performer) {
        // An agent that exited does not wait for the run to finish: a disabled lease meanwhile would read as
        // "Remote control off" on the phone.
        if performer.ended() || control.ended() {
            return self.control_thread_end(control).await;
        }
        let Some((backend, target)) = self.control_thread_target(control) else {
            return control.open.store(false, Ordering::SeqCst);
        };
        let backend = backend.as_ref();
        let enabled = performer.ready()
            && self
                .store()
                .control_enabled_in(backend.identity(), backend.device_trust())
                .unwrap_or(false)
            && self.control_policy_allows(backend).await;
        let due = control
            .leased()
            .is_none_or(|(at, was)| was != enabled || at.elapsed() >= RENEW);
        let leased = if !due {
            true
        } else if control.waiting() || !self.sync_current(backend) {
            false
        } else {
            match remote(backend.control_lease(&target.sync_id, enabled)).await {
                Ok(()) => {
                    control.lease(enabled);
                    true
                }
                Err(failure) => {
                    control.lease_failed(failure);
                    false
                }
            }
        };
        // A lease that failed closes the inbox until a pass publishes it.
        control.open.store(enabled && leased, Ordering::SeqCst);
    }

    /// Delivers the run's results, then runs its own commands while the lease pass found Phone control on. Publishes
    /// no lease.
    pub async fn control_thread_commands_once(&self, control: &ThreadControl, performer: &dyn Performer) {
        let Some((backend, target)) = self.control_thread_target(control) else {
            return;
        };
        let enabled = control.open.load(Ordering::SeqCst);
        self.control_commands_once(backend.as_ref(), enabled, Some(&target.sync_id), performer)
            .await;
    }

    /// Ends the run's lease, so its closed terminal reads offline within a moment. The last lease is disabled, so no
    /// command is taken, and it lapses about a second later ([`Backend::control_lease_end`]): a disabled lease that
    /// lasted would read as "Remote control off" on the phone, though the session ended. Once Gateway took it, the run
    /// publishes no other lease. Without this call the last lease lapses in 45 seconds.
    pub async fn control_thread_end(&self, control: &ThreadControl) {
        control.open.store(false, Ordering::SeqCst);
        if control.leased().is_none() || control.ended() || control.waiting() {
            return;
        }
        let Some((backend, target)) = self.control_thread_target(control) else {
            return;
        };
        if !self.sync_current(backend.as_ref()) {
            return;
        }
        match remote(backend.control_lease_end(&target.sync_id)).await {
            Ok(()) => {
                control.lease(false);
                control.ended.store(true, Ordering::SeqCst);
            }
            Err(failure) => control.lease_failed(failure),
        }
    }

    /// Whether the content policy allows Phone control. A policy read within [`POLICY_REUSE`] is used again. A failed read uses
    /// the last policy read for the same person within [`POLICY_GRACE`]. Every error looks the same here, so a lasting
    /// one turns Phone control off.
    pub(crate) async fn control_policy_allows(&self, backend: &dyn Backend) -> bool {
        let recent = self
            .inner
            .control_policy
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|(identity, at, _)| identity == backend.identity() && at.elapsed() < POLICY_REUSE)
            .map(|(_, _, policy)| *policy);
        if let Some(policy) = recent {
            return matches!(policy, ContentPolicy::UserOnly | ContentPolicy::UserAndOrgAdmins);
        }
        let read = self.sync_policy(backend).await;
        let mut last = self.inner.control_policy.lock().unwrap_or_else(|p| p.into_inner());
        let policy = match read {
            Ok(policy) => {
                *last = Some((backend.identity().clone(), Instant::now(), policy));
                Some(policy)
            }
            Err(FailureKind::IdentityChanged) => None,
            Err(_) => last
                .as_ref()
                .filter(|(identity, at, _)| identity == backend.identity() && at.elapsed() < POLICY_GRACE)
                .map(|(_, _, policy)| *policy),
        };
        matches!(policy, Some(ContentPolicy::UserOnly | ContentPolicy::UserAndOrgAdmins))
    }

    /// The run's thread while it is bound to the person signed in now and Gateway has it.
    fn control_thread_target(&self, control: &ThreadControl) -> Option<(std::sync::Arc<dyn Backend>, Target)> {
        let backend = self.inner.host.session_sync()?;
        if !self.persistent() || !backend.supports_control() || !self.sync_current(backend.as_ref()) {
            return None;
        }
        let target = self.store().sync_target(&control.local).ok().flatten()?;
        (target.identity == *backend.identity() && target.confirmed > 0 && !target.deleted).then_some((backend, target))
    }

    /// Delivers waiting results, then, when `enabled`, reads the inbox and runs each command once. With `only`, reads
    /// only that synced thread's commands and results: another run's command is never claimed, and cannot fill the read.
    pub(crate) async fn control_commands_once(
        &self,
        backend: &dyn Backend,
        enabled: bool,
        only: Option<&str>,
        performer: &dyn Performer,
    ) {
        self.control_results(backend, only).await;
        if !enabled || !self.sync_current(backend) {
            return;
        }
        // A failed read waits before the next, as a lease does: it reads the device directory too.
        if self.control_read_waits() {
            return;
        }
        let read = match only {
            Some(thread) => backend.control_thread_inbox(thread),
            None => backend.control_inbox(),
        };
        let Ok(inbox) = remote(read).await else {
            return self.control_read_result(false);
        };
        self.control_read_result(true);
        // Another runner reads this device's inbox too (a CLI's own runs): leave it the threads this store lacks, its
        // refused commands included.
        let own_only = only.is_none() && self.inner.host.shares_device_inbox();
        let theirs =
            |thread: &str| own_only && !matches!(self.store().control_by_sync(backend.identity(), thread), Ok(Some(_)));
        for command in inbox.commands {
            if only.is_some_and(|thread| thread != command.thread_id) || theirs(&command.thread_id) {
                continue;
            }
            // Gateway expires it, and refuses its claim.
            if command.expires_at <= backend.control_now() {
                continue;
            }
            if !self.sync_current(backend) {
                return;
            }
            self.control_one(backend, command, performer).await;
            self.control_results(backend, only).await;
        }
        for refused in inbox.refused {
            if only.is_some_and(|thread| thread != refused.thread_id)
                || theirs(&refused.thread_id)
                || refused.expires_at <= backend.control_now()
            {
                continue;
            }
            if !self.sync_current(backend) {
                return;
            }
            self.control_refused(backend, refused).await;
            self.control_results(backend, only).await;
        }
    }

    /// Whether the last inbox read failed too recently for another ([`lease_retry`]).
    fn control_read_waits(&self) -> bool {
        self.inner
            .control_read_failed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some_and(|(at, failures)| at.elapsed() < lease_retry(failures))
    }

    /// Counts a failed inbox read, or clears the count after one that answered.
    fn control_read_result(&self, answered: bool) {
        let mut failed = self.inner.control_read_failed.lock().unwrap_or_else(|p| p.into_inner());
        *failed = (!answered).then(|| {
            let failures = failed.map_or(0, |(_, failures)| failures.saturating_add(1));
            (Instant::now(), failures)
        });
    }

    /// Rejects a command this computer refused before it opened, so the phone learns at once instead of waiting for
    /// it to expire. It is claimed as any command is, reserved, and finished `rejected`; nothing runs. The session says
    /// why. A claim that fails leaves it to expire.
    async fn control_refused(&self, backend: &dyn Backend, refused: Refused) {
        let identity = backend.identity();
        let target = match self.store().control_by_sync(identity, &refused.thread_id) {
            Ok(target) => target,
            Err(error) => return log(format_args!("the refused command's session could not be read: {error}")),
        };
        {
            let lock = target.as_ref().map(|target| self.session_sync_lock(&target.local));
            let _guard = match &lock {
                Some(lock) => Some(lock.lock().await),
                None => None,
            };
            if !self.control_claim(backend, &refused.thread_id, &refused.id).await {
                return;
            }
            let reserved = self.store().control_reserve(identity, &refused.thread_id, &refused.id);
            match reserved {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    log(format_args!("the refused command could not be reserved: {error}"));
                    if let Err(kind) = remote(backend.control_finish(&refused.thread_id, &refused.id, false)).await {
                        log(format_args!("the rejection was not delivered: {kind:?}"));
                    }
                    return;
                }
            }
        }
        log(format_args!("a command was refused: {:?}", refused.reason));
        if let Some(target) = target {
            self.control_notice(&target.local, Rejection::Refused(refused.reason), refused.verified);
        }
        if let Err(error) = self
            .store()
            .control_complete(identity, &refused.thread_id, &refused.id, false)
        {
            log(format_args!("the command's result was not recorded: {error}"));
        }
    }

    /// Leaves the notice for a rejected command in `local`, as each phone command leaves one. A command whose sender did
    /// not verify may come from Gateway alone, so its notice comes at most once per thread in
    /// [`UNVERIFIED_NOTICE_EVERY`].
    fn control_notice(&self, local: &str, rejection: Rejection, verified: bool) {
        if !verified {
            let mut last = self.inner.control_notices.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            last.retain(|_, at| now.duration_since(*at) < UNVERIFIED_NOTICE_EVERY);
            if last.contains_key(local) {
                return;
            }
            last.insert(local.to_string(), now);
        }
        let text = notices::rejected_notice(rejection).to_string();
        if let Err(error) = self.append(local, crate::event::WbEvent::Notice { text }) {
            log(format_args!("the rejection's notice was not written: {error}"));
        }
    }

    /// Why a verified, reserved command does not run here, or None when it may run.
    fn control_rejection(
        &self,
        backend: &dyn Backend,
        command: &Command,
        performer: &dyn Performer,
        now: i64,
    ) -> Option<Rejection> {
        let store = self.store();
        let (identity, trust) = (backend.identity(), backend.device_trust());
        if !command.action.valid() {
            Some(Rejection::InvalidAction)
        } else if !command.fresh(now) {
            Some(Rejection::Stale)
        } else if !store.control_enabled_in(identity, trust).unwrap_or(false) {
            Some(Rejection::ControlOff)
        } else if !store
            .control_allows_in(identity, trust, &command.sender_device_id)
            .unwrap_or(false)
        {
            Some(Rejection::SenderNotAllowed)
        } else if !performer.ready() {
            Some(Rejection::NotReady)
        } else {
            None
        }
    }

    /// Runs one verified command, or rejects it, and records which. Every command this computer claims gets a result:
    /// rejected when its thread is gone here, Phone control was turned off, its action is invalid, or it failed. A
    /// rejected command's session says why, unless the session is gone from here.
    async fn control_one(&self, backend: &dyn Backend, command: Command, performer: &dyn Performer) {
        let identity = backend.identity();
        let target = match self.store().control_by_sync(identity, &command.thread_id) {
            Ok(target) => target,
            Err(error) => return log(format_args!("the command's session could not be read: {error}")),
        };
        // The thread's sync lock orders the claim, the reservation and the checks against a deletion or a rebinding of
        // the thread. It is released before the action: a send can wait minutes for the worktree's setup script, and
        // the thread's uploads and its deletion wait on this lock. A thread deleted or rebound after the checks fails
        // the action, and the command is rejected, as a local send would fail.
        let run = {
            let lock = target.as_ref().map(|target| self.session_sync_lock(&target.local));
            let _guard = match &lock {
                Some(lock) => Some(lock.lock().await),
                None => None,
            };
            // Not claimed: another runner holds it, or the claim failed.
            if !self.control_claim(backend, &command.thread_id, &command.id).await {
                return;
            }
            // Reserve before the side effect. Even a hostile Gateway replay, or a restart between execution and
            // acknowledgement, cannot run it twice. An interrupted reservation stays uncertain: it is never reported.
            // Bound first: the store's guard is not held across the rejection's request.
            let reserved = self.store().control_reserve(identity, &command.thread_id, &command.id);
            match reserved {
                Ok(true) => {}
                // Reserved before: its own receipt reports it.
                Ok(false) => return,
                Err(error) => {
                    // Nothing ran, and with no receipt nothing can: say so now. Gateway delivers a claimed command
                    // once.
                    log(format_args!(
                        "the command could not be reserved, so it is rejected: {error}"
                    ));
                    if let Err(kind) = remote(backend.control_finish(&command.thread_id, &command.id, false)).await {
                        log(format_args!("the rejection was not delivered: {kind:?}"));
                    }
                    return;
                }
            }
            let now = backend.control_now();
            // A thread gone or rebound here has no session the phone reads: it is rejected without a notice.
            match target.filter(|target| self.control_current(backend, target)) {
                None => Err(None),
                Some(target) => match self.control_rejection(backend, &command, performer, now) {
                    None => Ok(target),
                    Some(rejection) => Err(Some((target.local, rejection))),
                },
            }
        };
        let now = backend.control_now();
        let completed = match run {
            Ok(target) => {
                // Before it runs, so the session names its sender while a long send works. The sender verified.
                self.note_control_use(identity, &command.sender_device_id, Some(&target.local));
                // The error's words can come from the agent: they stay out of the log and the session.
                let done = performer
                    .perform(&target.local, command.waited(now), command.action)
                    .await
                    .is_ok();
                if !done {
                    log("the command could not run, so it is rejected");
                    self.control_notice(&target.local, Rejection::Failed, true);
                }
                done
            }
            Err(rejected) => {
                if let Some((local, rejection)) = rejected {
                    log(format_args!("the command is rejected: {rejection:?}"));
                    self.control_notice(&local, rejection, true);
                }
                false
            }
        };
        if let Err(error) = self
            .store()
            .control_complete(identity, &command.thread_id, &command.id, completed)
        {
            log(format_args!("the command's result was not recorded: {error}"));
        }
    }

    /// Runs a command that came over the device link from `phone`, a verified holder (LINK.md). The same checks as a
    /// mailbox command: the allowlist (`Action::valid`), the "never run twice" reservation by id, the content policy, the
    /// switch and the per-phone grant. Nothing is claimed in Gateway, and no result goes there. `state` gets
    /// `claimed` once the command is reserved, then `completed` or `rejected` with a reason code.
    pub(crate) async fn control_direct(
        &self,
        backend: &dyn Backend,
        phone: &str,
        command: nexus_link::message::Command,
        performer: &dyn Performer,
        state: &(dyn Fn(&str, Option<&str>) + Send + Sync),
    ) {
        let (id, thread) = (command.id.as_str(), command.thread_id.as_str());
        let uuid =
            |value: &str| uuid::Uuid::try_parse(value).is_ok_and(|parsed| parsed.hyphenated().to_string() == value);
        let Ok(action) = serde_json::from_value::<Action>(command.action.clone()) else {
            return state("rejected", Some("invalid_action"));
        };
        if !uuid(id) || !uuid(thread) || !action.valid() {
            return state("rejected", Some("invalid_action"));
        }
        let identity = backend.identity();
        let target = match self.store().control_by_sync(identity, thread) {
            Ok(Some(target)) => target,
            _ => return state("rejected", Some("unknown_thread")),
        };
        let command = Command {
            id: id.to_string(),
            thread_id: thread.to_string(),
            sender_device_id: phone.to_string(),
            expires_at: backend.control_now().saturating_add(60_000),
            sent_at: None,
            action,
        };
        let run = {
            let lock = self.session_sync_lock(&target.local);
            let _guard = lock.lock().await;
            // Bound first: the store's guard is not held while the receipt is read again.
            let reserved = self.store().control_reserve(identity, thread, id);
            match reserved {
                Ok(true) => {}
                // Sent before: say how it ended, and run nothing.
                Ok(false) => {
                    let earlier = self.store().control_receipt(identity, id).ok().flatten().flatten();
                    return match earlier {
                        Some(true) => state("completed", None),
                        Some(false) => state("rejected", Some("duplicate")),
                        None => state("rejected", Some("uncertain")),
                    };
                }
                Err(error) => {
                    log(format_args!(
                        "the command could not be reserved, so it is rejected: {error}"
                    ));
                    return state("rejected", Some("unavailable"));
                }
            }
            state("claimed", None);
            let now = backend.control_now();
            let policy = self.control_policy_allows(backend).await;
            if !self.control_current(backend, &target) {
                Err(None)
            } else if !policy {
                Err(Some(Rejection::ControlOff))
            } else {
                match self.control_rejection(backend, &command, performer, now) {
                    None => Ok(()),
                    Some(rejection) => Err(Some(rejection)),
                }
            }
        };
        let completed = match run {
            Ok(()) => {
                self.note_control_use(identity, phone, Some(&target.local));
                let done = performer.perform(&target.local, None, command.action).await.is_ok();
                if !done {
                    log("the command could not run, so it is rejected");
                    self.control_notice(&target.local, Rejection::Failed, true);
                }
                done
            }
            Err(rejection) => {
                if let Some(rejection) = rejection {
                    log(format_args!("the command is rejected: {rejection:?}"));
                    self.control_notice(&target.local, rejection, true);
                }
                false
            }
        };
        // Its result went over the link: nothing waits to be delivered to Gateway.
        let store = self.store();
        if let Err(error) = store
            .control_complete(identity, thread, id, completed)
            .and_then(|()| store.control_acknowledge(identity, thread, id))
        {
            log(format_args!("the command's result was not recorded: {error}"));
        }
        drop(store);
        if completed {
            state("completed", None);
        } else {
            state("rejected", Some("refused"));
        }
    }

    /// Whether a phone's commands for `local` would run now, and why not: the code a `control` message carries. With
    /// no `phone` (the session server's `control`, for every viewer), the per-phone grant is left to each command.
    pub(crate) async fn control_state(
        &self,
        backend: &dyn Backend,
        phone: Option<&str>,
        local: &str,
        performer: &dyn Performer,
    ) -> (bool, Option<&'static str>) {
        let (identity, trust) = (backend.identity(), backend.device_trust());
        let current = self
            .store()
            .sync_target(local)
            .ok()
            .flatten()
            .is_some_and(|target| target.identity == *identity && !target.deleted);
        let on = self.store().control_enabled_in(identity, trust).unwrap_or(false);
        let allowed = phone.is_none_or(|phone| self.store().control_allows_in(identity, trust, phone).unwrap_or(false));
        if !self.sync_current(backend) || !current {
            (false, Some("unavailable"))
        } else if !on {
            (false, Some("control_off"))
        } else if !allowed {
            (false, Some("not_allowed"))
        } else if !self.control_policy_allows(backend).await {
            (false, Some("policy"))
        } else if performer.ended() {
            (false, Some("ended"))
        } else if !performer.ready() {
            (false, Some("not_ready"))
        } else {
            (true, None)
        }
    }

    /// Claims `command` for this computer. A claim whose answer is lost has usually landed: Gateway then no longer
    /// lists the command, so it is claimed again at once, a few times. Gateway answers this computer's own earlier
    /// claim as held (`claim_control`), so the command still runs once.
    async fn control_claim(&self, backend: &dyn Backend, thread: &str, id: &str) -> bool {
        let mut attempt: u32 = 0;
        loop {
            match remote(backend.control_claim(thread, id)).await {
                Ok(claimed) => return claimed,
                Err(kind) if attempt < CLAIM_RETRIES && self.sync_current(backend) => {
                    attempt += 1;
                    log(format_args!("the command could not be claimed, trying again: {kind:?}"));
                    tokio::time::sleep(CLAIM_RETRY_WAIT * attempt).await;
                }
                Err(kind) => {
                    log(format_args!("the command could not be claimed: {kind:?}"));
                    return false;
                }
            }
        }
    }

    /// Whether `target` is still bound here, to the person signed in now.
    fn control_current(&self, backend: &dyn Backend, target: &Target) -> bool {
        self.sync_current(backend)
            && self
                .store()
                .sync_target(&target.local)
                .ok()
                .flatten()
                .is_some_and(|current| current.identity == *backend.identity() && current.sync_id == target.sync_id)
    }

    async fn control_results(&self, backend: &dyn Backend, only: Option<&str>) {
        let results = match self.store().control_results(backend.identity(), only) {
            Ok(results) => results,
            Err(error) => return log(format_args!("the results could not be read: {error}")),
        };
        for (sync_id, id, completed) in results {
            if !self.sync_current(backend) {
                return;
            }
            // A failed send stays pending and is sent again on the next pass.
            if remote(backend.control_finish(&sync_id, &id, completed)).await.is_ok()
                && let Err(error) = self.store().control_acknowledge(backend.identity(), &sync_id, &id)
            {
                log(format_args!("a delivered result was not recorded: {error}"));
            }
        }
    }
}

/// Says why a phone command was not run or not recorded: in fixed words, with a store's error or a request's
/// [`super::FailureKind`]. Never the command's content.
fn log(what: impl std::fmt::Display) {
    eprintln!("nexus-workbench: phone control: {what}");
}
