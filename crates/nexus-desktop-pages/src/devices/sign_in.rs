//! A computer registers itself after a sign-in when Gateway vouches for the person's devices (`trust: gateway`), or,
//! in approvals mode, when it is the person's first device: Gateway lists no trusted or revoked device, so it trusts
//! this one at once, as "Trust this computer" in Settings › Devices does. The person does not need to open Settings ›
//! Devices: the key is made, registered and handed to session sync here. Otherwise approvals change nothing, and the
//! keychain is not read.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::{App, Task};
use nexus_client::e2e::{self, DeviceKey};
use serde_json::json;

use super::gateway_trust::{DeviceTrust, read_device_trust};
use super::{Verb, load_or_create, off_thread, read_devices, this_device};
use crate::gateway::account::AccountGateway;

/// What a sign-in did with this computer's registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Registration {
    /// Gateway wants approvals and lists a trusted or revoked device: nothing changed.
    Approvals,
    /// Gateway wants approvals and lists no trusted or revoked device: this computer registered as the first device.
    FirstDevice,
    /// As `FirstDevice`, but Gateway kept it pending (another device became trusted first): it waits for an approval.
    Waiting,
    /// The organization keeps encrypted session sync off on this computer: nothing changed.
    Managed,
    /// Gateway lists this computer's key already, trusted or revoked: nothing changed.
    Listed,
    /// This computer registered now.
    Registered,
}

/// Every window hears a sign-in. One registration runs at a time, so two windows never make two keys.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// After a sign-in: in gateway mode, or as the person's first device, make this computer's key, register it, and hand it
/// to session sync.
/// `key_changed` is `CodeRunner::device_key_changed`; None without a runner.
#[cfg_attr(test, allow(dead_code))] // The workspace calls it outside tests; tests drive `register`.
pub fn register_this_computer(gateway: AccountGateway, key_changed: Option<Rc<dyn Fn()>>, cx: &mut App) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let url = gateway.url().to_string();
    let local_cache = crate::managed::local_cache(crate::managed::policy());
    let registration = register(gateway, local_cache, move || load_or_create(&url), key_changed, cx);
    cx.spawn(async move |_| {
        if let Err(error) = registration.await {
            eprintln!("nexus-desktop-gpui: this computer did not register for session sync: {error}");
        }
        RUNNING.store(false, Ordering::SeqCst);
    })
    .detach();
}

/// Read the directory, and register this computer when Gateway does not list its key: in gateway mode, or in approvals
/// mode as the person's first device. `load_key` gives the stored key or makes one, and says whether it is new; it runs
/// only when this computer may register.
pub(super) fn register(
    gateway: AccountGateway,
    local_cache: bool,
    load_key: impl FnOnce() -> Result<(DeviceKey, bool), String> + Send + 'static,
    key_changed: Option<Rc<dyn Fn()>>,
    cx: &mut App,
) -> Task<Result<Registration, String>> {
    let directory = gateway.request(Verb::Get, nexus_client::devices::DEVICES.into(), None);
    cx.spawn(async move |_| {
        let directory = directory.await?;
        let devices = read_devices(&directory);
        let trust = read_device_trust(&directory);
        // The first device: no device is trusted or revoked, as when Settings › Devices offers "Trust this computer".
        if trust != DeviceTrust::Gateway && devices.iter().any(|device| device.state != "pending") {
            return Ok(Registration::Approvals);
        }
        if !local_cache {
            return Ok(Registration::Managed);
        }
        let (key, made) = off_thread(load_key).await?;
        let encryption_key = e2e::b64u(&key.encryption_key());
        let signing_key = e2e::b64u(&key.signing_key());
        // In gateway mode a key left pending from approvals registers again: Gateway trusts the same key now. A trusted
        // key needs nothing, and a revoked one waits for the person, who revoked it. In approvals mode Gateway answers a
        // listed key with its row as it is, so a listed key registers nothing.
        let listed = this_device(&devices, &encryption_key, &signing_key);
        if listed.is_some_and(|device| trust != DeviceTrust::Gateway || device.state != "pending") {
            return Ok(Registration::Listed);
        }
        let body = json!({
            "name": crate::computer_name::desktop_label(),
            "encryptionKey": encryption_key,
            "signingKey": signing_key,
        });
        let answer = gateway
            .request(Verb::Post, nexus_client::devices::DEVICES.into(), Some(body))
            .await;
        // Session sync takes up a new key even when Gateway refused it: the keychain holds it now.
        if (made || answer.is_ok())
            && let Some(changed) = &key_changed
        {
            changed();
        }
        let answer = answer?;
        Ok(match trust {
            DeviceTrust::Gateway => Registration::Registered,
            _ if answer.get("state").and_then(serde_json::Value::as_str) == Some("pending") => Registration::Waiting,
            _ => Registration::FirstDevice,
        })
    })
}

#[cfg(test)]
#[path = "sign_in_tests.rs"]
mod tests;
