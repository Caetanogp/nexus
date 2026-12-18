//! One computer per machine: a CLI run's device, vouched for on the desktop app's computer, hosts the link under that
//! computer while the desktop app does not run.
//!
//! The vouch needs both devices on the machine at once, so it happens when a run attaches to the desktop app's host
//! (`nexus_link::local`, `vouchOffer`): the run signs `nexus_link::auth::same_machine_proof` with its device ([`proof`]),
//! the desktop signs it as the computer's runner device and sends both to Gateway ([`vouch`]). The run keeps the
//! desktop's computer in the CLI computer store's `link_settings`, for the account it was vouched as ([`keep`]). When
//! Gateway later refuses the run that computer, the run forgets it ([`forget`]) and hosts its own computer again.

use std::path::Path;

use nexus_link::local::{Offer, Vouch};

use super::host::State;
use crate::session_sync::{Backend, Identity, MachineProof};
use crate::store::Store;

/// The desktop's computer this machine's CLI device may host the link under: the [`Offer`] as JSON, for the account
/// it was vouched as ([`super::serve::tagged`]).
const MACHINE_KEY: &str = "desktop_computer";

/// The computer kept in `value` for `identity`'s account. None for another account's, for nothing, or for a value that
/// does not read.
pub(super) fn parse(identity: &Identity, value: &str) -> Option<Offer> {
    let json = super::serve::untagged(identity, value)?;
    serde_json::from_str::<Offer>(json).ok().filter(Offer::valid)
}

/// The desktop's computer that `identity`'s device may host the link under, from the CLI computer store at `store`.
pub(super) fn kept(store: &Path, identity: &Identity) -> Option<Offer> {
    kept_in(&Store::open(store).ok()?, identity)
}

/// [`kept`], from a store open already.
pub(super) fn kept_in(store: &Store, identity: &Identity) -> Option<Offer> {
    parse(identity, &store.link_setting(MACHINE_KEY).ok().flatten()?)
}

/// Keeps that `identity`'s device may host the link under `offer`'s computer.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn keep(store: &Path, identity: &Identity, offer: &Offer) {
    let Ok(json) = serde_json::to_string(offer) else { return };
    if let Ok(store) = Store::open(store) {
        let _ = store.set_link_setting(MACHINE_KEY, &super::serve::tagged(identity, &json));
    }
}

/// The desktop's computer as a host that is not its runner device names it: not available or on for requests here.
pub(super) fn info(offer: &Offer) -> crate::computer::Info {
    crate::computer::Info {
        available: false,
        computer_id: offer.computer_id.clone(),
        name: offer.name.clone(),
        enabled: false,
        scope: None,
        runner_device_id: Some(offer.runner_device_id.clone()),
        generation: offer.generation,
    }
}

/// Forgets `computer_id` for `identity`: Gateway refused the vouch, or refuses this device that computer now.
pub(super) fn forget(store: &Path, identity: &Identity, computer_id: &str) {
    if kept(store, identity).is_some_and(|offer| offer.computer_id == computer_id)
        && let Ok(store) = Store::open(store)
    {
        let _ = store.set_link_setting(MACHINE_KEY, "");
    }
}

/// What a run does with the desktop's offer.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) enum Answer {
    /// The run's device is the computer's runner device: it may host the computer with no vouch.
    Runner,
    /// The run's device's half of the vouch.
    Proof(Vouch),
}

/// The run's answer to `offer`. None while it is signed out or cannot sign.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) async fn proof(backend: &dyn Backend, offer: &Offer) -> Option<Answer> {
    let access = backend.link_access()?;
    let device = backend.link_device().await.ok()?;
    if device == offer.runner_device_id {
        return Some(Answer::Runner);
    }
    let issued_at = nexus_link::auth::rfc3339(backend.control_now());
    let text = nexus_link::auth::same_machine_proof(
        &nexus_link::auth::origin(&access.gateway),
        &access.tenant_id,
        &access.person_id,
        &offer.computer_id,
        &offer.runner_device_id,
        &device,
        &issued_at,
    );
    let signature = backend.link_sign(text.as_bytes())?;
    Some(Answer::Proof(Vouch {
        device_id: device,
        issued_at,
        device_signature: nexus_link::auth::b64(&signature),
    }))
}

/// The desktop's half: signs `proof`'s text as the runner device of the computer `state` names, and sends both halves
/// to Gateway. The error is Gateway's error code.
pub(super) async fn vouch(state: &State, proof: &Vouch) -> Result<(), String> {
    let text = nexus_link::auth::same_machine_proof(
        &nexus_link::auth::origin(&state.access.gateway),
        &state.access.tenant_id,
        &state.access.person_id,
        &state.info.computer_id,
        &state.device,
        &proof.device_id,
        &proof.issued_at,
    );
    let runner = state
        .backend
        .link_sign(text.as_bytes())
        .ok_or_else(|| "this device cannot sign".to_string())?;
    let body = MachineProof {
        issued_at: proof.issued_at.clone(),
        runner_signature: nexus_link::auth::b64(&runner),
        device_signature: proof.device_signature.clone(),
    };
    state
        .backend
        .vouch_machine_device(&state.info.computer_id, &proof.device_id, &body)
        .await
}

#[cfg(test)]
#[path = "machine_tests.rs"]
mod tests;
