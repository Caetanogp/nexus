//! The keys an approval carries (README, Keys at approval).

use std::sync::Arc;
use std::time::Duration;

use super::{ApprovalDevice, Backend, Identity};
use crate::Workbench;

/// Sealing an approval's copies may take this long.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The copies [`Workbench::approval_keys`] sealed for an approval: send `keys` as the approval's `keys`, then call
/// [`ApprovalKeys::approved`] once Gateway took it.
pub struct ApprovalKeys {
    pub keys: Vec<serde_json::Value>,
    sent: Vec<(String, u64)>,
    device: String,
    backend: Arc<dyn Backend>,
    workbench: Workbench,
}

impl ApprovalKeys {
    /// Gateway took the approval: the device holds the versions sent, and the rest go through the backfill now.
    pub fn approved(self) {
        self.backend.approved(&self.device, &self.sent);
        self.workbench.inner.session_sync_wake.notify_one();
    }
}

impl Workbench {
    /// The copies to send with the approval of `device`: this computer's synced threads' keys, the running ones first,
    /// then the most recently updated ([`Backend::approval_keys`]). None without session sync here.
    pub async fn approval_keys(&self, device: ApprovalDevice) -> Option<ApprovalKeys> {
        let backend = self.inner.host.session_sync()?;
        if !self.persistent() || !self.sync_current(backend.as_ref()) {
            return None;
        }
        let order = self.approval_order(backend.identity());
        let sealed = tokio::time::timeout(TIMEOUT, backend.approval_keys(&device, &order))
            .await
            .ok()?
            .ok()?;
        Some(ApprovalKeys {
            keys: sealed.keys,
            sent: sealed.sent,
            device: device.id,
            backend,
            workbench: self.clone(),
        })
    }

    /// The synced threads with keys (ids), the running ones first, then the most recently updated.
    pub(crate) fn approval_order(&self, identity: &Identity) -> Vec<String> {
        let Ok(keyed) = self.store().sync_keyed_targets(identity) else {
            return Vec::new();
        };
        let (running, idle): (Vec<_>, Vec<_>) = keyed.into_iter().partition(|target| self.mid_turn(&target.local));
        running.into_iter().chain(idle).map(|target| target.sync_id).collect()
    }
}
