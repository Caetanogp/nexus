//! This computer as one of the person's devices, set up by signing in, as the desktop app's
//! `pages/devices/sign_in.rs` does it. When Gateway vouches for the person's devices (`GET /v1/devices` answers
//! `trust: "gateway"`), the CLI makes this computer's key and registers it with no pairing. `nexus auth login` does
//! it, and so does a `nexus claude` or `nexus codex` run that finds no key. Under approvals, `nexus auth login`
//! registers this computer only when it is the person's first device (no trusted or revoked device): Gateway trusts that
//! one at once, as the desktop's "Trust this computer" does. Otherwise nothing is registered here and the keychain is
//! not read: `nexus devices pair` stays the way in.
//!
//! The trust this computer follows is Gateway's, as the key store's pin allows (`KeyStore::settle_trust`), the way the
//! run's engine reads it. Every computer, a new one too, follows Gateway's trust only after the person runs
//! `nexus devices trust gateway`.

use nexus_client::e2e::DeviceKey;
use nexus_workbench::session_sync::approver;
use nexus_workbench::session_sync::{DeviceTrust, KeyStore};
use serde_json::Value;

use crate::Context;
use crate::client::Client;
use crate::error::{CliError, Error, Result};
use crate::json::{a, s};
use crate::style::Style;

/// How long each of a run's calls waits for Gateway, sent once: the reads take at most about three seconds before the
/// agent starts without sync.
const RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

/// What to run when this computer keeps asking for approvals while Gateway trusts every device.
pub const OPT_IN: &str = "Run `nexus devices trust gateway` to follow Gateway's trust.";

/// The signed-in person's id, when the sign-in is a person's. Session sync and Phone control need one: an API key's
/// sign-in has none.
pub fn person_of(whoami: &Value) -> Option<&str> {
    match (s(whoami, "kind"), s(whoami, "userId")) {
        (Some("person"), Some(user)) if !user.is_empty() => Some(user),
        _ => None,
    }
}

/// `approvals` or `gateway`, as `GET /v1/devices` names them.
pub fn trust_name(trust: DeviceTrust) -> &'static str {
    match trust {
        DeviceTrust::Approvals => "approvals",
        DeviceTrust::Gateway => "gateway",
    }
}

/// Gateway's trust, and the trust this computer follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trust {
    /// What `GET /v1/devices` names.
    pub offered: DeviceTrust,
    /// What this computer follows: Gateway's, as the key store's pin allows.
    pub followed: DeviceTrust,
}

impl Trust {
    /// What a failed read gives: approvals, as the engine reads it.
    pub const APPROVALS: Trust = Trust {
        offered: DeviceTrust::Approvals,
        followed: DeviceTrust::Approvals,
    };

    /// Gateway trusts every device the person signs in on, and this computer keeps asking for approvals until the
    /// person opts in.
    pub fn waits_for_opt_in(self) -> bool {
        self.offered == DeviceTrust::Gateway && self.followed == DeviceTrust::Approvals
    }
}

/// The trust this computer follows for `person` on `gateway`, for an answer of `GET /v1/devices`. It is pinned for the
/// next read, as the run's engine pins it at each read of the list.
pub fn settle(ctx: &Context, gateway: &str, person: &str, directory: &Value) -> Result<Trust> {
    let offered = DeviceTrust::of(directory);
    let store = KeyStore::open(&crate::session_log::keys_path(ctx)).map_err(CliError::new)?;
    let followed = store
        .settle_trust(&approver::owner(gateway, person), offered)
        .map_err(CliError::new)?;
    Ok(Trust { offered, followed })
}

/// [`settle`] with the list read now. Any failure reads as approvals.
pub fn read(core: &Client, ctx: &Context, gateway: &str, person: &str) -> Trust {
    core.get("/v1/devices")
        .ok()
        .and_then(|directory| settle(ctx, gateway, person, &directory).ok())
        .unwrap_or(Trust::APPROVALS)
}

/// The person chose, on this computer, to follow Gateway's device trust.
pub fn trust_gateway(ctx: &Context, gateway: &str, person: &str) -> Result<()> {
    let store = KeyStore::open(&crate::session_log::keys_path(ctx)).map_err(CliError::new)?;
    store
        .trust_gateway(&approver::owner(gateway, person))
        .map_err(|error| CliError::new(error).into())
}

/// What a sign-in did with this computer's registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// The sign-in is not a person's (an API key): nothing changed. Session sync and Phone control need a person.
    NotAPerson,
    /// Gateway wants approvals: nothing changed. `nexus devices pair` pairs this computer.
    Approvals,
    /// The organization keeps nothing on this computer (`AllowLocalCache`): nothing changed.
    Managed,
    /// Gateway lists this computer's key as revoked. The person revoked it, so nothing changed.
    Revoked,
    /// Gateway trusts this computer: it listed its key already, or the key registered now.
    Trusted { registered: bool, trust: Trust },
    /// Under approvals, with no trusted or revoked device, this computer registered as the person's first device.
    FirstDevice,
    /// Under approvals this computer registered as the first device, and Gateway keeps it pending: another device
    /// became trusted first. It waits for an approval, as `nexus devices pair` shows.
    Waiting,
}

impl Registration {
    /// Its name in `--json`.
    pub fn name(self) -> &'static str {
        match self {
            Registration::NotAPerson => "not_a_person",
            Registration::Approvals => "approvals",
            Registration::Managed => "managed",
            Registration::Revoked => "revoked",
            Registration::Trusted { trust, .. } if trust.waits_for_opt_in() => "waits_for_trust",
            Registration::Trusted { .. } => "trusted",
            Registration::FirstDevice => "first_device",
            Registration::Waiting => "waiting",
        }
    }
}

/// Whether a directory under approvals lists no trusted or revoked device, so a new registration is the person's first
/// device, as the desktop's "Trust this computer" reads it. Pending rows do not count: nothing approved them.
pub fn is_first_device(directory: &Value) -> bool {
    DeviceTrust::of(directory) == DeviceTrust::Approvals
        && a(directory, "devices")
            .iter()
            .all(|device| s(device, "state") == Some("pending"))
}

/// What [`register`] found, and this computer's key when Gateway trusts it.
pub struct Registered {
    pub registration: Registration,
    pub key: Option<DeviceKey>,
}

/// After a person signs in: in gateway mode, make this computer's key and register it when Gateway does not list it.
/// A key left pending from approvals registers again: Gateway trusts the same key now. A trusted key needs nothing,
/// and a revoked one waits for the person, who revoked it. `local_cache` is the managed `AllowLocalCache`.
/// `first_device`: under approvals, register this computer when it would be the person's first device
/// ([`pair_first_device`]); otherwise approvals change nothing.
pub fn register(
    core: &Client,
    ctx: &Context,
    gateway: &str,
    name: &str,
    local_cache: bool,
    first_device: bool,
) -> Result<Registered> {
    let nothing = |registration| {
        Ok(Registered {
            registration,
            key: None,
        })
    };
    let whoami = core.get("/v1/auth/whoami")?;
    let Some(person) = person_of(&whoami) else {
        return nothing(Registration::NotAPerson);
    };
    let directory = core.get("/v1/devices")?;
    if DeviceTrust::of(&directory) != DeviceTrust::Gateway {
        if first_device && local_cache && is_first_device(&directory) {
            return pair_first_device(core, ctx, gateway, name, &directory);
        }
        return nothing(Registration::Approvals);
    }
    if !local_cache {
        return nothing(Registration::Managed);
    }
    let (key, _) = crate::device_key::load_or_create(ctx, gateway)?;
    let listed = a(&directory, "devices")
        .iter()
        .find(|device| crate::devices::is_mine(device, &key))
        .map(crate::devices::status);
    let registered = match listed.as_deref() {
        Some("trusted") => false,
        Some("revoked") => return nothing(Registration::Revoked),
        _ => {
            crate::devices::register_key(core, name, &key)?;
            true
        }
    };
    let trust = settle(ctx, gateway, person, &directory)?;
    Ok(Registered {
        registration: Registration::Trusted { registered, trust },
        key: Some(key),
    })
}

/// Under approvals, with no trusted or revoked device ([`is_first_device`]): register this computer's key, as
/// `nexus devices pair` does. Gateway trusts a person's first device at once, so nobody approves it and it has no
/// approver to confirm. Gateway decides: a computer it keeps pending waits for an approval.
pub fn pair_first_device(
    core: &Client,
    ctx: &Context,
    gateway: &str,
    name: &str,
    directory: &Value,
) -> Result<Registered> {
    let (key, _) = crate::device_key::load_or_create(ctx, gateway)?;
    let listed = a(directory, "devices")
        .iter()
        .find(|device| crate::devices::is_mine(device, &key))
        .map(crate::devices::status);
    if listed.as_deref() != Some("pending") {
        crate::devices::register_key(core, name, &key)?;
    }
    let now = core.get("/v1/devices")?;
    let trusted = a(&now, "devices")
        .iter()
        .find(|device| crate::devices::is_mine(device, &key))
        .is_some_and(|device| crate::devices::status(device) == "trusted");
    Ok(if trusted {
        Registered {
            registration: Registration::FirstDevice,
            key: Some(key),
        }
    } else {
        Registered {
            registration: Registration::Waiting,
            key: None,
        }
    })
}

/// An error as one line, for a step that does not stop the command.
fn describe(error: &Error) -> String {
    match error {
        Error::Core(core) => core.message.clone(),
        Error::Cli(cli) => cli.message.clone(),
        Error::Transport(transport) => format!("{transport:?}"),
    }
}

/// The line `nexus auth login` prints for what it did with this computer, if any. `has_key`: this computer kept a
/// key before, so under approvals it is paired already and needs no hint.
pub fn sign_in_line(style: &Style, outcome: &Result<Registered>, has_key: bool) -> Option<String> {
    let registration = match outcome {
        Ok(registered) => registered.registration,
        Err(error) => {
            return Some(format!(
                "{} This computer did not register for session sync ({}). Run {} to try again.",
                style.warn,
                describe(error).trim_end_matches('.'),
                style.cyan("nexus devices pair")
            ));
        }
    };
    Some(match registration {
        Registration::NotAPerson => return None,
        Registration::Approvals if has_key => return None,
        Registration::Approvals => format!(
            "{} Your organization approves new devices. Run {} to sync this computer's sessions.",
            style.info,
            style.cyan("nexus devices pair")
        ),
        Registration::Managed => format!(
            "{} Session sync is off on this computer: your organization keeps nothing here (AllowLocalCache).",
            style.info
        ),
        Registration::Revoked => format!(
            "{} This computer's device key is revoked. Run {} to register a new one.",
            style.warn,
            style.cyan("nexus devices pair")
        ),
        Registration::Trusted { trust, .. } if trust.waits_for_opt_in() => format!(
            "{} This computer keeps asking for approvals, and Gateway trusts every device you sign in on. {OPT_IN}",
            style.warn
        ),
        Registration::Trusted { .. } => format!(
            "{} This computer is a trusted device. Its `nexus claude` and `nexus codex` sessions sync, and your phone can reach them.",
            style.ok
        ),
        Registration::FirstDevice => format!(
            "{} This computer is your first trusted device, so nobody needs to approve it. It approves your other devices.",
            style.ok
        ),
        Registration::Waiting => format!(
            "{} This computer waits for approval from a trusted device. Run {} to see its code.",
            style.info,
            style.cyan("nexus devices pair")
        ),
    })
}

/// Where the last answer that left this computer without a key is kept, per Gateway: for which sign-in (a hash of its
/// token), what it was and when. A run that finds it asks Gateway nothing.
const OUTCOMES_FILE: &str = "device-registration.json";
/// How long such an answer holds before a run asks Gateway again.
const RECHECK: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

fn outcomes_path(ctx: &Context) -> std::path::PathBuf {
    crate::session_log::dir(ctx).join(OUTCOMES_FILE)
}

fn read_outcomes(ctx: &Context) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(outcomes_path(ctx))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn write_outcomes(ctx: &Context, outcomes: &serde_json::Map<String, Value>) {
    let text = serde_json::to_string_pretty(outcomes).unwrap_or_default();
    // A cache: when it cannot be written, the next run asks Gateway again.
    let _ = crate::config::write_private(&outcomes_path(ctx), format!("{text}\n").as_bytes());
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The outcome a run remembers for this Gateway, while it holds. It belongs to the sign-in saved now: every new
/// sign-in goes through `nexus auth login`, which forgets it ([`forget`]), so nothing is derived from the token.
fn remembered(ctx: &Context, gateway: &str) -> Option<String> {
    let entry = read_outcomes(ctx).get(gateway).cloned()?;
    let at = entry.get("at").and_then(Value::as_u64)?;
    (now_secs().saturating_sub(at) < RECHECK.as_secs())
        .then(|| s(&entry, "outcome").map(String::from))
        .flatten()
}

/// Keeps what Gateway answered for this sign-in when it left this computer without a key, and forgets it otherwise.
/// Returns the outcome it replaced, so a run says a line only when the outcome is new.
pub fn note(ctx: &Context, gateway: &str, outcome: &Result<Registered>) -> Option<String> {
    let mut outcomes = read_outcomes(ctx);
    let before = outcomes
        .remove(gateway)
        .and_then(|entry| s(&entry, "outcome").map(String::from));
    // Trusted needs no memory: the key is stored. A failure is asked again next time.
    if let Ok(Registered {
        registration:
            registration @ (Registration::NotAPerson
            | Registration::Approvals
            | Registration::Managed
            | Registration::Revoked),
        ..
    }) = outcome
    {
        outcomes.insert(
            gateway.to_string(),
            serde_json::json!({
                "outcome": registration.name(),
                "at": now_secs(),
            }),
        );
    }
    write_outcomes(ctx, &outcomes);
    before
}

/// Forgets what Gateway answered for this computer, so the next run asks again: after a sign-in, a pairing or a
/// change of device trust.
pub fn forget(ctx: &Context, gateway: &str) {
    let mut outcomes = read_outcomes(ctx);
    if outcomes.remove(gateway).is_some() {
        write_outcomes(ctx, &outcomes);
    }
}

/// The run's client: one try per call, each at most [`RUN_TIMEOUT`], so the agent never waits long.
fn run_client(gateway: &str, api_key: &str) -> Client {
    Client::new(crate::client::ClientOptions {
        api_key: Some(api_key.to_string()),
        headers: vec![(
            crate::client::CLI_VERSION_HEADER.to_string(),
            crate::VERSION.to_string(),
        )],
        idempotency: true,
        retry: false,
        client: Some(format!("cli/{}", crate::VERSION)),
        timeout: RUN_TIMEOUT,
        ..crate::client::ClientOptions::new(gateway)
    })
}

/// A run found no key: in gateway mode, register this computer now, as a sign-in does. None when the run cannot sync.
/// An answer that leaves this computer without a key is remembered ([`note`]), so later runs ask Gateway nothing and
/// say nothing until it changes or [`RECHECK`] passes. Only an interactive run says a line. The caller checked
/// `AllowLocalCache` already.
pub fn for_run(ctx: &Context, gateway: &str, api_key: &str, say: &dyn Fn(&str)) -> Option<DeviceKey> {
    if remembered(ctx, gateway).is_some() {
        return None;
    }
    let say = |line: &str| {
        if ctx.interactive {
            say(line);
        }
    };
    let outcome = register(
        &run_client(gateway, api_key),
        ctx,
        gateway,
        &crate::devices::device_name(ctx),
        true,
        false,
    );
    let before = note(ctx, gateway, &outcome);
    let registered = match outcome {
        Ok(registered) => registered,
        Err(Error::Transport(_)) => {
            say("Session sync: Nexus Gateway did not answer, so this run does not sync.");
            return None;
        }
        Err(error) => {
            say(&format!(
                "Session sync: this computer did not register ({}). Run `nexus devices pair` to try again.",
                describe(&error).trim_end_matches('.')
            ));
            return None;
        }
    };
    let new = before.as_deref() != Some(registered.registration.name());
    let line = match registered.registration {
        Registration::Trusted {
            registered: made,
            trust,
        } => {
            if trust.waits_for_opt_in() {
                say(&format!(
                    "Session sync: this computer keeps asking for approvals, and Gateway trusts every device you sign in on. {OPT_IN}"
                ));
            } else if made {
                say("Session sync: this computer registered as a trusted device.");
            }
            return registered.key;
        }
        Registration::FirstDevice => return registered.key,
        Registration::Approvals | Registration::Waiting => {
            "Session sync: this computer is not paired yet. Run `nexus devices pair` to sync your sessions."
        }
        Registration::NotAPerson => {
            "Session sync: off. It needs a person's sign-in (`nexus auth login`), not an API key."
        }
        Registration::Managed => {
            "Session sync: off here, because your organization keeps nothing on this computer (AllowLocalCache)."
        }
        Registration::Revoked => {
            "Session sync: this computer's device key is revoked. Run `nexus devices pair` to register a new one."
        }
    };
    if new {
        say(line);
    }
    None
}
