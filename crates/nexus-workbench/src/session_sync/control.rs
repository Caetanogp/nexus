//! Owner-device commands for synced Code sessions. The computer opts in locally; Gateway cannot enable it. Under
//! approvals and under Gateway's device trust (`DeviceTrust::Gateway`) alike, it is off until the person turns it on.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use futures::future::BoxFuture;

use super::control_loop::Performer;
use super::{FailureKind, remote};
use crate::event::{Decision, WbEvent};
use crate::{Result, Workbench};

mod answer;

/// The notices each phone command leaves in the session, in the same words on every runner (the CLI's too).
pub mod notices {
    pub use super::answer::{
        Rejection, SENT, STOPPED, approval_notice, model_notice, next_model_notice, rejected_notice,
    };
}

pub const MAX_COMMAND_BYTES: usize = 64 * 1024;
/// The longest model id a phone may name.
const MAX_MODEL_BYTES: usize = 256;
/// The longest a phone's message may wait for this computer while it sleeps.
pub const WAIT_MS: i64 = 24 * 60 * 60 * 1000;
/// The normal life of a phone command: Stop and approval answers older than this never run, even when they waited.
const SHORT_MS: i64 = 60_000;
/// How far the phone's clock may differ from this computer's.
pub(crate) const SKEW_MS: i64 = 30_000;
const UNAVAILABLE: &str = "Phone control needs encrypted session sync and a paired, trusted computer.";

/// Why this computer refused a command addressed to it. The command is claimed and rejected, and nothing runs. Gateway
/// only learns `rejected`; the session says why ([`notices::rejected_notice`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The sender is not one of the person's devices that this computer trusts.
    UnknownSender,
    /// The signature does not verify with the sender's key.
    BadSignature,
    /// The command does not open, or is too large.
    Unreadable,
    /// It expired before this computer read it.
    Expired,
    /// Its expiry is further ahead than a phone may sign: the two clocks are too far apart.
    ClockOff,
    /// The action is not one this computer runs, or its fields are invalid.
    InvalidAction,
    /// Its version does not match the way it was sent.
    WrongVersion,
}

/// A command this computer can name but refuses. `verified`: the sender's signature verified, so the person sent it.
#[derive(Debug, Clone)]
pub struct Refused {
    pub id: String,
    pub thread_id: String,
    pub expires_at: i64,
    pub reason: Refusal,
    pub verified: bool,
}

/// One read of this computer's inbox: the commands that opened, and the ones it refuses.
#[derive(Default)]
pub struct Inbox {
    pub commands: Vec<Command>,
    pub refused: Vec<Refused>,
}

/// Why Remote control cannot work on this computer now, as the backend saw it at its last directory read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hindrance {
    /// Gateway lists no device with this computer's keys.
    NotRegistered,
    /// This computer is listed, but it is not trusted yet, or its approval chain does not verify.
    NotTrusted,
    /// The person has not confirmed this computer's approver by its code.
    ApproverUnconfirmed,
}

/// A command opened and authenticated by the backend, never an arbitrary workbench call.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub thread_id: String,
    #[serde(skip)]
    pub sender_device_id: String,
    pub expires_at: i64,
    /// When the phone sent a command that may wait for this computer, by the phone's clock. None for a
    /// command sent to a computer that was online.
    #[serde(default)]
    pub sent_at: Option<i64>,
    pub action: Action,
}

impl Command {
    /// Whether the command may still run at `now`. A waiting message runs within a day of its sending. A late Stop or
    /// approval answer is wrong, so a waiting one runs only within the normal minute.
    pub(crate) fn fresh(&self, now: i64) -> bool {
        if self.expires_at <= now {
            return false;
        }
        let Some(sent_at) = self.sent_at else {
            return true;
        };
        let longest = match self.action {
            Action::Send { .. } => WAIT_MS,
            Action::Stop | Action::Approve { .. } | Action::Model { .. } => SHORT_MS,
        };
        sent_at <= now.saturating_add(SKEW_MS) && now <= sent_at.saturating_add(longest + SKEW_MS)
    }

    /// A message that waited longer than the normal minute: it arrived while this computer was asleep.
    pub(crate) fn waited(&self, now: i64) -> Option<i64> {
        self.sent_at.filter(|sent_at| now.saturating_sub(*sent_at) > SHORT_MS)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    Send {
        text: String,
    },
    Stop,
    Approve {
        #[serde(rename = "requestId")]
        request_id: String,
        decision: Decision,
        message: Option<String>,
        answers: Option<Map<String, Value>>,
    },
    /// The model the session's next turns run on: an id from the computer's offers for the session's agent. A runner
    /// that predates it refuses it as an unknown action.
    Model {
        model: String,
    },
}

impl Action {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Action::Send { text } => !text.trim().is_empty() && text.len() <= MAX_COMMAND_BYTES,
            Action::Stop => true,
            Action::Model { model } => {
                // A model id is one word: a runner may type it into a terminal after `/model`.
                !model.is_empty()
                    && model.len() <= MAX_MODEL_BYTES
                    && !model.chars().any(|c| c.is_control() || c.is_whitespace())
            }
            Action::Approve {
                request_id,
                decision,
                answers,
                ..
            } => {
                !request_id.is_empty()
                    && request_id.len() <= 1024
                    && *decision != Decision::Expired
                    && answers.as_ref().is_none_or(|answers| {
                        answers.values().all(|answer| {
                            answer.is_string()
                                || answer
                                    .as_array()
                                    .is_some_and(|items| items.iter().all(Value::is_string))
                        })
                    })
            }
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub available: bool,
    pub enabled: bool,
    /// Why Remote control is unavailable, or can't take commands now. None when nothing stands in its way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Why the person's phone can't see this computer, or sees it with Remote control off, by the last presence it
    /// published. None while the phone sees it on, and before it publishes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence: Option<String>,
    /// Why this computer couldn't send its last decision on a phone's pairing to that phone. It retries; None once a
    /// send goes out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing: Option<String>,
    /// The person's other trusted devices whose commands this computer opens, as its last directory read named them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controllers: Vec<Controller>,
    /// The devices that asked to control this computer and wait for the person's answer, the newest first. Empty while
    /// Remote control is off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<ControlAsk>,
    /// Where this computer's device link host stands (LINK.md, Reliability). None for a store in memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<crate::device_link::LinkState>,
    /// The person's answer to "Enable Remote control on this computer?" here. None: not asked yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent: Option<bool>,
    /// Where the session server's socket stands, after a yes: `up`, `connecting`, `store_full`, `refused:<code>` or
    /// `down:<reason>` (`device_link/serve.rs`). None before a yes, or while it is not wanted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// Whether the organization keeps end-to-end encrypted sessions, as Gateway said (`GET /v1/computers/consent`).
    /// None until it answered. Such an organization stays on sealed sync, and the question is not asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_to_end: Option<bool>,
    /// Whether phones on this computer's network may reach it straight, without the relay: the direct listener runs
    /// only while this and Remote control are on (LINK.md section 3). Off unless the person turned it on.
    #[serde(default)]
    pub same_network: bool,
}

/// One of the person's other trusted devices that can send this computer commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Controller {
    pub device_id: String,
    /// Approved through this computer's own connection code.
    #[serde(default)]
    pub connected_here: bool,
    /// Whether it can control this computer now: Remote control is on and lets it, and nothing stands in the way.
    #[serde(default)]
    pub allowed: bool,
    /// When this computer last ran something it sent (a command, or a request such as starting a session), in Unix
    /// milliseconds by this computer's clock. None: never, as far as this computer kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<i64>,
    /// When it was last linked here over the device link, in Unix milliseconds by this computer's clock: its "last
    /// seen", now that a linked phone sends Gateway no presence. None: never, as far as this computer kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_linked: Option<i64>,
    /// It said it is a web browser.
    #[serde(default)]
    pub browser: bool,
}

/// A device that asked to control this computer and waits for the person's Allow or Don't allow
/// ([`super::control_ask`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlAsk {
    pub device_id: String,
    /// Its name in Gateway's device list at the last verified directory read. None when the read named none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// It said it is a web browser.
    #[serde(default)]
    pub browser: bool,
    /// When it last asked, in Unix milliseconds by this computer's clock.
    pub asked_at: i64,
}

impl ControlAsk {
    /// "Allow Chrome on macOS to control this computer?"
    pub fn title(&self) -> String {
        let fallback = if self.browser { "a browser" } else { "a device" };
        format!(
            "Allow {} to control this computer?",
            self.name.as_deref().unwrap_or(fallback)
        )
    }
}

/// What a yes allows, as every place that asks it says.
pub const CONTROL_ASK_DETAIL: &str = "It can start sessions here, send messages, answer approvals and stop turns. \
                                      Allow it only if you just signed in on it. You can remove it in Settings › Devices.";

/// How long after a device's command ran here its session says it was controlled from that device.
pub const CONTROLLED_RECENTLY_MS: i64 = 10 * 60 * 1000;

/// The device whose command this computer last ran in a session, while that was recent ([`CONTROLLED_RECENTLY_MS`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlledFrom {
    pub device_id: String,
    /// Its name in Gateway's device list, as the last directory read gave it. None when the read named none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// When the command ran, in Unix milliseconds by this computer's clock.
    pub at: i64,
}

impl ControlledFrom {
    /// "Controlled from iPhone · 2 min ago" at `now`, or None once it is no longer recent.
    pub fn line(&self, now: i64) -> Option<String> {
        if now.saturating_sub(self.at) >= CONTROLLED_RECENTLY_MS {
            return None;
        }
        let name = self.name.as_deref().unwrap_or("another device");
        Some(format!("Controlled from {name} · {}", ago(self.at, now)))
    }
}

/// "just now", "2 min ago", "3 h ago", "4 days ago": how long before `now` a moment `at` was, rounded down.
pub fn ago(at: i64, now: i64) -> String {
    let minutes = now.saturating_sub(at).max(0) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        1440..2880 => "1 day ago".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}

/// The last presence this computer published, for whom: whether it said Remote control is on, or why it failed.
pub(crate) type Presence = (super::Identity, std::result::Result<bool, String>);

/// A decision on a phone's pairing this computer failed to send, for whom: why, and whether it cancelled the pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PairingFailure {
    pub identity: super::Identity,
    pub error: String,
    pub cancelled: bool,
}

impl PairingFailure {
    /// The line on the Devices page, beside the presence's.
    fn line(&self) -> String {
        let reason = if self.error == super::gateway::UNREACHABLE || self.error == crate::computer::TIMED_OUT {
            "Nexus Gateway can't be reached".to_string()
        } else {
            let plain = super::explain(&self.error);
            plain.trim_end_matches('.').to_string()
        };
        let decision = if self.cancelled { "cancellation" } else { "approval" };
        format!("Couldn't send the {decision} to your phone: {reason}. It will retry.")
    }
}

/// The log line for a pass's sends of pairing decisions, from the failure kept `before` to this pass's: only a change
/// says something.
pub(crate) fn pairing_send_change(before: Option<&PairingFailure>, now: Option<&PairingFailure>) -> Option<String> {
    match (before, now) {
        (Some(old), Some(new)) if old.error == new.error => None,
        (_, Some(new)) => Some(format!("a phone pairing decision was not sent: {}", new.error)),
        (Some(_), None) => Some("no phone pairing decision waits to be sent now".into()),
        (None, None) => None,
    }
}

/// The words for each reason, on the Devices page beside the Remote control switch.
const SYNC_OFF: &str = "Remote control needs session sync, which is off on this computer.";
const NOT_REGISTERED: &str = "This computer isn't one of your devices yet. Pair it first.";
const NOT_TRUSTED: &str = "This computer isn't a trusted device yet. Approve it from a device you trust.";
const APPROVER_UNCONFIRMED: &str = "Confirm this computer's approver by its code first.";
const CONTENT_STAYS: &str = "Your organization keeps session content on this computer, so your phone can't control it.";
/// The words for the last presence, under the Remote control switch.
const UNSEEN: &str = "Your phone can't see this computer.";
const SEEN_OFF: &str =
    "Your phone sees this computer with Remote control off. Turn it on to start sessions from your phone.";
const GATEWAY_UNREACHABLE: &str = "Nexus Gateway can't be reached. Nexus tries again every 15 seconds.";
const AGAIN: &str = "Nexus tries again every 15 seconds.";

fn hindrance_text(hindrance: Hindrance) -> &'static str {
    match hindrance {
        Hindrance::NotRegistered => NOT_REGISTERED,
        Hindrance::NotTrusted => NOT_TRUSTED,
        Hindrance::ApproverUnconfirmed => APPROVER_UNCONFIRMED,
    }
}

/// Why a presence failed, in the person's words. `hindrance`: what the directory read it made found, if it refused
/// this computer. Errors are the backend's fixed texts; only Gateway's status and code slug are repeated.
fn presence_failure(error: &str, hindrance: Option<Hindrance>) -> String {
    let why = if error == super::gateway::UNREACHABLE || error == crate::computer::TIMED_OUT {
        GATEWAY_UNREACHABLE.to_string()
    } else if error == super::trust::APPROVER_UNCONFIRMED {
        APPROVER_UNCONFIRMED.to_string()
    } else if let Some(hindrance) = hindrance {
        hindrance_text(hindrance).to_string()
    } else if let Some(call) = error.strip_prefix("session sync: Gateway refused the call ") {
        format!("Nexus Gateway refused it {call}. {AGAIN}")
    } else {
        AGAIN.to_string()
    };
    format!("{UNSEEN} {why}")
}

/// The note for a clock `skew_ms` away from Gateway's. Commands still work: this computer follows Gateway's clock.
fn clock_note(skew_ms: i64) -> String {
    let seconds = skew_ms.unsigned_abs() / 1000;
    let off = if seconds < 120 {
        format!("{seconds} seconds")
    } else if seconds < 2 * 60 * 60 {
        format!("{} minutes", seconds / 60)
    } else {
        format!("{} hours", seconds / 3600)
    };
    format!("This computer's clock is {off} off. Set it to update automatically.")
}

impl Workbench {
    pub fn code_control(&self) -> Result<Settings> {
        let backend = self.inner.host.session_sync();
        let current = backend.filter(|backend| self.sync_current(backend.as_ref()) && backend.supports_control());
        let available = self.persistent() && current.is_some();
        let reason = match &current {
            _ if !available => Some(SYNC_OFF.to_string()),
            Some(backend) => self.control_hindrance(backend.as_ref()),
            None => None,
        };
        let enabled = current.as_ref().is_some_and(|backend| {
            self.store()
                .control_enabled_in(backend.identity(), backend.device_trust())
                .unwrap_or(false)
        });
        let presence = current
            .as_ref()
            .and_then(|backend| self.presence_note(backend.as_ref(), enabled));
        let pairing = current
            .as_ref()
            .and_then(|backend| self.pairing_note(backend.identity()));
        let controllers = current
            .as_ref()
            .map(|backend| self.controllers(backend.as_ref(), enabled))
            .unwrap_or_default();
        let consent = current
            .as_ref()
            .and_then(|backend| self.remote_control_consent(backend.as_ref()));
        let asks = current
            .as_ref()
            .filter(|_| enabled)
            .map(|backend| self.control_ask_list(backend.as_ref()))
            .unwrap_or_default();
        Ok(Settings {
            available,
            enabled,
            reason,
            presence,
            pairing,
            controllers,
            asks,
            link: self.link_dir().map(|_| self.link_state()),
            server: current
                .as_ref()
                .filter(|_| consent == Some(true))
                .and_then(|backend| self.session_server_state(backend.identity())),
            end_to_end: current
                .as_ref()
                .and_then(|backend| self.end_to_end_org(backend.identity())),
            consent,
            same_network: self.same_network(),
        })
    }

    /// The other trusted devices that can send this computer commands, and whether each can now.
    fn controllers(&self, backend: &dyn super::Backend, enabled: bool) -> Vec<Controller> {
        let identity = backend.identity();
        let trust = backend.device_trust();
        // nosemgrep: rust-permissive-default -- an unreadable store lists no grants, so it grants nothing
        let granted = self.store().control_grants(identity).unwrap_or_default();
        let used = self.control_last_used(identity);
        let linked = self.store().link_phones(identity).unwrap_or_default();
        // Commands wait while this device's trust does not verify, or content stays on the computer.
        let open = enabled
            && backend.control_hindrance().is_none()
            && self.read_policy(backend) != Some(super::ContentPolicy::NeverLeaves);
        backend
            .controllers()
            .into_iter()
            .map(|device_id| Controller {
                connected_here: granted.contains(&device_id),
                allowed: open
                    && self
                        .store()
                        .control_allows_in(identity, trust, &device_id)
                        .unwrap_or(false),
                last_used: used.get(&device_id).copied(),
                last_linked: linked.get(&device_id).copied(),
                browser: self
                    .store()
                    .control_client(identity, &device_id)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(crate::store::control_asks::BROWSER),
                device_id,
            })
            .collect()
    }

    /// When each device last had something run on this computer for `identity`: the latest across this store and the
    /// other runners' records ([`crate::Config::control_records`]), which are read only.
    fn control_last_used(&self, identity: &super::Identity) -> HashMap<String, i64> {
        // nosemgrep: rust-permissive-default -- display only: when each device last ran something
        let mut used = self.store().control_last_used(identity).unwrap_or_default();
        let others = self
            .inner
            .config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .control_records
            .clone();
        super::control_records::latest(&mut used, super::control_records::last_used(&others, Some(identity)));
        used
    }

    /// Keeps that `device_id`, a sender this computer verified, had something run here now: a command in `local` (a
    /// workbench thread), or with none a request to this computer. A failure is logged and changes nothing else.
    pub(crate) fn note_control_use(&self, identity: &super::Identity, device_id: &str, local: Option<&str>) {
        if let Err(error) = self.store().control_used(identity, device_id, local, crate::now_ms()) {
            eprintln!("nexus-workbench: phone control: who sent a command was not recorded: {error}");
        }
    }

    /// The device whose command this computer last ran in `local`, a workbench thread, while that was recent, for the
    /// account signed in now. None for a thread no device controlled lately.
    pub fn controlled_from(&self, local: &str) -> Option<ControlledFrom> {
        let backend = self.control_backend()?;
        let (device_id, at) = self
            .store()
            .control_thread_sender(backend.identity(), local)
            .ok()
            .flatten()?;
        if crate::now_ms().saturating_sub(at) >= CONTROLLED_RECENTLY_MS {
            return None;
        }
        Some(ControlledFrom {
            name: backend.device_name(&device_id),
            device_id,
            at,
        })
    }

    /// The content policy Phone control last read for `backend`'s account.
    pub(crate) fn read_policy(&self, backend: &dyn super::Backend) -> Option<super::ContentPolicy> {
        self.inner
            .control_policy
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|(identity, _, _)| identity == backend.identity())
            .map(|(_, _, policy)| *policy)
    }

    /// Keeps the outcome of the presence this computer just published for `identity`: whether it said Remote control is
    /// on, or why it failed. A change is logged; the words are the backend's fixed texts, with no content.
    pub(crate) fn note_presence(&self, identity: &super::Identity, outcome: std::result::Result<bool, String>) {
        let mut last = self.inner.computer_presence.lock().unwrap_or_else(|p| p.into_inner());
        let before = last
            .as_ref()
            .filter(|(who, _)| who == identity)
            .map(|(_, outcome)| outcome.clone());
        match (&before, &outcome) {
            (Some(Err(old)), Err(new)) if old == new => {}
            (_, Err(error)) => eprintln!("nexus-workbench: this computer's presence was not published: {error}"),
            (Some(Err(_)), Ok(_)) => eprintln!("nexus-workbench: this computer's presence is published again"),
            _ => {}
        }
        *last = Some((identity.clone(), outcome));
    }

    /// Keeps the outcome of this pass's sends of the decisions on phones' pairing for `identity`: the first failure, or
    /// none when every send went out. The pass runs every 2 s, so only a change is logged; the words are the backend's
    /// fixed texts, with no content.
    pub(crate) fn note_pairing_send(&self, identity: &super::Identity, failure: Option<PairingFailure>) {
        let mut last = self.inner.pairing_send.lock().unwrap_or_else(|p| p.into_inner());
        let before = last.as_ref().filter(|old| &old.identity == identity).cloned();
        if let Some(line) = pairing_send_change(before.as_ref(), failure.as_ref()) {
            eprintln!("nexus-workbench: {line}");
        }
        match failure {
            Some(failure) => *last = Some(failure),
            // A pass for another account leaves that account's failure alone.
            None if before.is_some() => *last = None,
            None => {}
        }
    }

    /// Why the last decision on a phone's pairing for `identity` did not reach the phone, while it retries.
    fn pairing_note(&self, identity: &super::Identity) -> Option<String> {
        self.inner
            .pairing_send
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|failure| &failure.identity == identity)
            .map(PairingFailure::line)
    }

    /// What the last presence means for the person's phone. Nothing while the phone sees this computer on.
    fn presence_note(&self, backend: &dyn super::Backend, enabled: bool) -> Option<String> {
        let last = self
            .inner
            .computer_presence
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .filter(|(who, _)| who == backend.identity())?;
        match last.1 {
            Ok(true) => None,
            Ok(false) if !enabled => Some(SEEN_OFF.to_string()),
            // On here, published off: the reason beside the switch says why (a policy, or another Nexus app answers).
            Ok(false) => None,
            Err(error) => Some(presence_failure(&error, backend.control_hindrance())),
        }
    }

    /// What stands in the way of Remote control for the current account: device trust first, then the content
    /// policy last read, then a clock too far from Gateway's.
    fn control_hindrance(&self, backend: &dyn super::Backend) -> Option<String> {
        if let Some(hindrance) = backend.control_hindrance() {
            return Some(hindrance_text(hindrance).to_string());
        }
        if self.read_policy(backend) == Some(super::ContentPolicy::NeverLeaves) {
            return Some(CONTENT_STAYS.to_string());
        }
        backend
            .control_skew()
            .filter(|skew| skew.abs() > SKEW_MS)
            .map(clock_note)
    }

    /// Stored beside the sessions, so the app and the background service share one local choice.
    pub fn set_code_control(&self, enabled: bool) -> Result<Settings> {
        let backend = self.inner.host.session_sync().ok_or(UNAVAILABLE)?;
        if !self.persistent() || !backend.supports_control() || !self.sync_current(backend.as_ref()) {
            return Err(UNAVAILABLE.to_string());
        }
        self.store().set_control_enabled(backend.identity(), enabled)?;
        if !enabled {
            // Turning Remote control off takes back a yes to the session server, here and in Gateway.
            self.withdraw_remote_control(&backend)?;
        }
        self.code_control()
    }

    /// Drains the device inbox once, as the link host does at start, on wake and on each host connection. The leases
    /// that are due go first: Gateway lists a command, and lets this computer claim it, only while its lease is on.
    pub async fn control_sessions_once(&self) {
        self.control_leases_once().await;
        self.control_desktop_commands_once().await;
    }

    /// Publishes the leases that are due, before the drain reads the inbox.
    pub(crate) async fn control_leases_once(&self) {
        let Some(backend) = self.control_backend() else {
            return;
        };
        let Ok(targets) = self.store().control_targets(backend.identity()) else {
            return;
        };
        // New bindings are registered a few at a time. Renewing any bound thread refreshes this device's shared
        // lease, so old sessions remain reachable without renewing the entire history.
        // nosemgrep: rust-permissive-default -- renewal checks `control_on` first
        let mut renew = self.store().control_heartbeat_due(backend.identity()).unwrap_or(true);
        // Asked only when a lease is due, so this pass adds no policy request between renewals.
        let mut enabled = None;
        for target in targets {
            if !self.sync_current(backend.as_ref()) {
                return;
            }
            let _ = self.store().control_touch(&target);
            // nosemgrep: rust-permissive-default -- binding checks `control_on` first
            if !renew && !self.store().control_unbound(&target).unwrap_or(true) {
                continue;
            }
            let on = match enabled {
                Some(on) => on,
                None => *enabled.insert(self.control_on(backend.as_ref()).await),
            };
            if !self.sync_current(backend.as_ref()) {
                return;
            }
            match remote(backend.control_lease(&target.sync_id, on)).await {
                Ok(()) => {}
                // Deleted on another device: a lease for it is refused every time, so none is sent again.
                Err(FailureKind::ThreadGone) => {
                    let _ = self.store().control_gone(&target);
                    continue;
                }
                Err(_) => continue,
            }
            let _ = self.store().control_leased(&target);
            renew = false;
        }
    }

    /// Delivers results, then runs the inbox's commands while Phone control is on.
    pub(crate) async fn control_desktop_commands_once(&self) {
        let Some(backend) = self.control_backend() else {
            return;
        };
        let enabled = self.control_on(backend.as_ref()).await;
        if !self.sync_current(backend.as_ref()) {
            return;
        }
        self.control_commands_once(backend.as_ref(), enabled, None, &Desktop(self))
            .await;
    }

    /// The current account's backend, when this computer can take phone commands at all.
    fn control_backend(&self) -> Option<std::sync::Arc<dyn super::Backend>> {
        let backend = self.inner.host.session_sync()?;
        (self.persistent() && backend.supports_control() && self.sync_current(backend.as_ref())).then_some(backend)
    }

    /// Whether this computer takes phone commands now: the person turned it on, and the content policy allows it. A
    /// brief policy read failure keeps the last policy read (`control_policy_allows`).
    async fn control_on(&self, backend: &dyn super::Backend) -> bool {
        self.store()
            .control_enabled_in(backend.identity(), backend.device_trust())
            .unwrap_or(false)
            && self.control_policy_allows(backend).await
    }

    /// Each action leaves a notice that names it, then runs as the person's own on this computer would. `waited`: when
    /// the phone sent a message that waited for this computer to wake.
    async fn perform_control(&self, local: &str, waited: Option<i64>, action: Action) -> Result<()> {
        let notice = |text: String| self.append(local, WbEvent::notice(text)).map(|_| ());
        match action {
            Action::Send { text } => {
                notice(waited.map_or_else(|| answer::SENT.into(), answer::waited_notice))?;
                self.send(local, &text).await
            }
            // The desktop's Stop: the turn ends, and the agent keeps the conversation. Nothing to stop is no error.
            Action::Stop => {
                notice(answer::STOPPED.into())?;
                self.interrupt(local)
            }
            Action::Approve {
                request_id,
                decision,
                message,
                answers,
            } => {
                let tool = self
                    .live(local)
                    .and_then(|live| live.state().pending.get(&request_id).map(|asked| asked.tool.clone()))
                    .ok_or("That request was already answered, or the agent withdrew it.")?;
                let remember = match decision {
                    Decision::AllowSession => answer::session_rule(&self.approval_suggestions(local, &request_id)?),
                    _ => None,
                };
                // With no rule to keep, the call is allowed once, and the session says so.
                let decision = match (decision, &remember) {
                    (Decision::AllowSession, None) => Decision::Allow,
                    (decision, _) => decision,
                };
                notice(answer::approval_notice(&tool, decision, remember.is_some()))?;
                self.queue_denial_reason(local, &request_id, decision, message.as_deref())
                    .await?;
                self.answer_approval(local, &request_id, decision, message, remember, answers)
            }
            // As the desktop's model picker: a running agent takes it, or the next turn starts on it.
            Action::Model { model } => {
                self.update(
                    local,
                    crate::ThreadPatch {
                        model: Some(Some(model.clone())),
                        ..crate::ThreadPatch::default()
                    },
                )?;
                notice(answer::model_notice(&model))
            }
        }
    }
}

/// The desktop's runner: every command runs as the person's own on this computer would.
struct Desktop<'a>(&'a Workbench);

impl Performer for Desktop<'_> {
    fn ready(&self) -> bool {
        true
    }
    fn perform<'a>(&'a self, local: &'a str, waited: Option<i64>, action: Action) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.0.perform_control(local, waited, action))
    }
}

/// The desktop's runner, owned, for the device link's tasks.
pub(crate) struct OwnedDesktop(pub(crate) Workbench);

impl Performer for OwnedDesktop {
    fn ready(&self) -> bool {
        true
    }
    fn perform<'a>(&'a self, local: &'a str, waited: Option<i64>, action: Action) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.0.perform_control(local, waited, action))
    }
}

#[cfg(test)]
mod tests {
    use super::{CONTROLLED_RECENTLY_MS, ControlledFrom, ago};

    #[test]
    fn says_how_long_ago_in_minutes_hours_then_days() {
        let now = 10 * 24 * 60 * 60 * 1000;
        assert_eq!(ago(now - 5_000, now), "just now");
        assert_eq!(ago(now + 5_000, now), "just now", "a moment ahead of this clock");
        assert_eq!(ago(now - 150_000, now), "2 min ago");
        assert_eq!(ago(now - 3 * 60 * 60_000 - 1, now), "3 h ago");
        assert_eq!(ago(now - 30 * 60 * 60_000, now), "1 day ago");
        assert_eq!(ago(now - 4 * 24 * 60 * 60_000, now), "4 days ago");
    }

    #[test]
    fn a_session_says_who_controlled_it_only_while_that_is_recent() {
        let from = |name: Option<&str>| ControlledFrom {
            device_id: "dev_phone".into(),
            name: name.map(String::from),
            at: 1_000_000,
        };
        let phone = from(Some("iPhone"));
        assert_eq!(
            phone.line(1_000_000).as_deref(),
            Some("Controlled from iPhone · just now")
        );
        assert_eq!(
            phone.line(1_000_000 + 2 * 60_000 + 1).as_deref(),
            Some("Controlled from iPhone · 2 min ago")
        );
        assert_eq!(
            phone.line(1_000_000 + CONTROLLED_RECENTLY_MS),
            None,
            "ten minutes on it says nothing"
        );
        assert_eq!(
            from(None).line(1_000_000).as_deref(),
            Some("Controlled from another device · just now"),
            "a device the directory named no name for"
        );
    }
}
