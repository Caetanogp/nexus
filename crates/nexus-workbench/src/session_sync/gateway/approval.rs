//! The keys an approval carries (README, Keys at approval): this device's own threads' keys, sealed for the device it
//! approves and recorded as given to it before the approval goes, as `publish` records.

use super::*;
use crate::session_sync::{APPROVAL_KEYS, SealedApproval};

impl GatewayBackend {
    /// One copy of an approval's `keys`: `key` locked for `recipient` and signed by this device.
    pub(super) fn approval_copy(
        &self,
        thread: &str,
        key: &e2e::ContentKey,
        recipient: &Holder,
    ) -> std::result::Result<Value, &'static str> {
        let locked = key
            .lock_for(thread, &recipient.id, &recipient.keys.encryption)
            .map_err(|_| CRYPTO)?;
        let message = e2e::thread_key_message(thread, key.epoch(), &recipient.id, &locked).map_err(|_| CRYPTO)?;
        Ok(json!({
            "threadId": thread,
            "keyVersion": e2e::key_version(key.epoch()).map_err(|_| CRYPTO)?,
            "lockedKey": e2e::b64u(&locked),
            "signature": e2e::b64u(&self.device.sign(&message)),
        }))
    }

    /// The contract's `approval_keys`: every version of `order`'s threads in this device's key store, a whole thread at
    /// a time, at most [`APPROVAL_KEYS`] copies, each recorded as given to `recipient` before the approval goes. Then,
    /// while forwarding is on, the copies [`GatewayBackend::forwarded_approval`] adds.
    pub(super) async fn seal_approval(
        &self,
        recipient: &Holder,
        trusted: &Trusted,
        order: &[String],
    ) -> std::result::Result<SealedApproval, String> {
        let revoked = self.keys.memory(&self.owner)?.revoked;
        let mut sealed = SealedApproval::default();
        if revoked.contains(&recipient.id) || recipient.id == trusted.me.id {
            return Ok(sealed);
        }
        for thread in order {
            if thread_path(thread).is_err() {
                continue;
            }
            let stored = self.keys.all(thread)?;
            if stored.is_empty() {
                continue;
            }
            if sealed.keys.len() + stored.len() > APPROVAL_KEYS {
                break;
            }
            let mut copies = Vec::with_capacity(stored.len());
            for key in &stored {
                copies.push(self.approval_copy(thread, &self.open(thread, key)?, recipient)?);
            }
            for key in &stored {
                self.keys
                    .record_recipients(thread, key.epoch, &[Recipient::personal(recipient)])?;
                sealed.sent.push((thread.clone(), key.epoch));
            }
            sealed.keys.extend(copies);
        }
        // This device's own keys stay in the approval when forwarding fails: forwarding sends the rest later.
        if self.forwards
            && sealed.keys.len() < APPROVAL_KEYS
            && let Err(error) = self.forwarded_approval(recipient, trusted, &mut sealed).await
        {
            eprintln!(
                "nexus-workbench: the approval of {} goes without forwarded keys ({error}); forwarding sends them later",
                recipient.id
            );
        }
        Ok(sealed)
    }

    /// Gateway took an approval that carried `sent`: `device` holds those versions, so the backfill skips them, and the
    /// next directory read gives `device` the rest ([`Backend::holders_gained`]).
    pub(super) fn approval_stood(&self, device: &str, sent: &[(String, u64)]) {
        let holder = BTreeSet::from([device.to_string()]);
        for (thread, epoch) in sent {
            let _ = self.keys.add_holders(thread, *epoch, &holder);
        }
        self.directory_changed();
    }
}
