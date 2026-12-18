//! Where a session moved to another plan account, for the transcript's line "Now on ana@personal.dev · from this turn".
//!
//! Each agent process reports the account it runs on (`WbEvent::Connection`). A turn that starts on another account
//! than the process before it moved, whatever started it: a pick while the agent ran, a pick while its machine slept,
//! or a fork. The workbench also writes a line of its own for a pick while the agent runs. That line names no account
//! on a cloud machine, which has no emails, so the move takes its place.

use nexus_workbench::event::{NoticeKind, SessionConnection, Via};

use super::{Block, Nest, Slot};

#[derive(Default)]
pub(super) struct AccountMoves {
    /// The plan account of the last process; None before the first.
    on: Option<Option<String>>,
    /// The workbench's line for a pick, until the process it announces reports.
    picked: Option<(Slot, Option<String>)>,
    /// The workbench already said the move with its reason (a limit, a sign-out).
    told: bool,
}

impl AccountMoves {
    /// The workbench's notice of kind `kind` was placed at `slot`.
    pub(super) fn notice(&mut self, kind: Option<&NoticeKind>, slot: Slot) {
        match kind {
            Some(NoticeKind::AccountPicked { email }) => self.picked = Some((slot, email.clone())),
            Some(NoticeKind::AccountMoved) => self.told = true,
            _ => {}
        }
    }

    /// Another agent took the session: its accounts are not the last one's.
    pub(super) fn agent_switched(&mut self) {
        *self = Self::default();
    }

    /// A process reported `connection` at event `seq`.
    pub(super) fn connected(&mut self, connection: &SessionConnection, seq: i64, blocks: &mut Nest<(i64, Block)>) {
        if connection.via != Some(Via::Subscription) {
            return;
        }
        let account = connection.selected_account.clone();
        let before = self.on.replace(account.clone());
        if before.is_none_or(|before| before == account) {
            return;
        }
        let told = std::mem::take(&mut self.told);
        let picked = self.picked.take();
        if told {
            return;
        }
        let name = picked.and_then(|(slot, name)| {
            blocks.remove(slot);
            name
        });
        blocks.place((seq, Block::AccountMove { account, name }), None);
    }
}

#[cfg(test)]
#[path = "account_moves_tests.rs"]
mod tests;
