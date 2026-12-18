//! Track tagged steer receipts until Codex records them or the turn ends.

use std::collections::HashMap;

use uuid::Uuid;

use crate::driver::InputOrigin;

pub(super) const MAX_STEERS: usize = 4096;

#[derive(Default)]
pub(super) struct SteerEchoes {
    pending: HashMap<Uuid, Echo>,
}

pub(super) struct Echo {
    pub(super) origin: InputOrigin,
    /// The RPC reply is still pending. A tagged echo can settle it first.
    pub(super) request_id: Option<u64>,
}

impl SteerEchoes {
    pub(super) fn is_full(&self) -> bool {
        self.pending.len() >= MAX_STEERS
    }

    pub(super) fn sent(&mut self, client_id: Uuid, request_id: u64, origin: InputOrigin) {
        self.pending.insert(
            client_id,
            Echo {
                origin,
                request_id: Some(request_id),
            },
        );
    }

    pub(super) fn accepted(&mut self, client_id: Uuid) {
        if let Some(echo) = self.pending.get_mut(&client_id) {
            echo.request_id = None;
        }
    }

    pub(super) fn tagged(&mut self, client_id: Uuid) -> Option<Echo> {
        self.pending.remove(&client_id)
    }

    pub(super) fn rejected(&mut self, client_id: Uuid) {
        self.pending.remove(&client_id);
    }

    pub(super) fn clear(&mut self) {
        self.pending.clear();
    }
}
