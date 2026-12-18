//! Track exact steer receipts for one Codex process.

use std::collections::HashMap;

use uuid::Uuid;

use crate::driver::InputOrigin;

pub(super) const MAX_STEERS: usize = 4096;

#[derive(Default)]
pub(super) struct SteerEchoes {
    pending: HashMap<Uuid, Echo>,
}

struct Echo {
    origin: InputOrigin,
    state: EchoState,
}

enum EchoState {
    AwaitingReply(u64),
    Accepted(u64),
    Carried(u64),
}

pub(super) struct Confirmation {
    pub(super) origin: InputOrigin,
    /// A same-turn echo can settle the RPC before its reply arrives.
    pub(super) pending_request: Option<u64>,
}

impl SteerEchoes {
    pub(super) fn reserve(&mut self) -> bool {
        if self.pending.len() < MAX_STEERS {
            return true;
        }
        // Keep current-turn receipts. Request IDs order the carried entries by send time.
        let oldest = self
            .pending
            .iter()
            .filter_map(|(tag, echo)| match echo.state {
                EchoState::Carried(request_id) => Some((request_id, *tag)),
                EchoState::AwaitingReply(_) | EchoState::Accepted(_) => None,
            })
            .min_by_key(|(request_id, _)| *request_id);
        if let Some((_, tag)) = oldest {
            self.pending.remove(&tag);
        }
        oldest.is_some()
    }

    pub(super) fn sent(&mut self, client_id: Uuid, request_id: u64, origin: InputOrigin) {
        self.pending.insert(
            client_id,
            Echo {
                origin,
                state: EchoState::AwaitingReply(request_id),
            },
        );
    }

    pub(super) fn accepted(&mut self, client_id: Uuid) {
        if let Some(echo) = self.pending.get_mut(&client_id)
            && let EchoState::AwaitingReply(request_id) = echo.state
        {
            echo.state = EchoState::Accepted(request_id);
        }
    }

    // The caller has checked that the echo names the current turn on our thread.
    pub(super) fn tagged(&mut self, client_id: Uuid) -> Option<Confirmation> {
        let echo = self.pending.remove(&client_id)?;
        let pending_request = match echo.state {
            EchoState::AwaitingReply(request_id) => Some(request_id),
            EchoState::Accepted(_) | EchoState::Carried(_) => None,
        };
        Some(Confirmation {
            origin: echo.origin,
            pending_request,
        })
    }

    pub(super) fn rejected(&mut self, client_id: Uuid) {
        self.pending.remove(&client_id);
    }

    pub(super) fn text_receipt(&mut self, seqs: &[i64]) {
        self.pending
            .retain(|_, echo| !matches!(echo.origin, InputOrigin::Message(seq) if seqs.contains(&seq)));
    }

    pub(super) fn turn_ended(&mut self) {
        // A carried receipt stays until its echo arrives or a new steer needs its slot.
        self.pending.retain(|_, echo| match echo.state {
            EchoState::AwaitingReply(_) => false,
            EchoState::Accepted(request_id) | EchoState::Carried(request_id) => {
                echo.state = EchoState::Carried(request_id);
                true
            }
        });
    }
}
