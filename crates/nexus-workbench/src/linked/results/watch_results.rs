use crate::event::WbEvent;
use crate::store::ThreadRecord;
use crate::{Live, Turn};

use super::{End, Workbench};

impl Workbench {
    /// Store the chain's lower bound so each later watch turn can inherit it.
    pub(crate) fn record_watch_turn(&self, id: &str, live: &Live, turn: Option<&Turn>) -> crate::Result<()> {
        let Some(turn) = turn.filter(|turn| turn.watch_turn && !turn.person) else {
            return Ok(());
        };
        let chain_after = match self.last_end(id)? {
            Some(previous) => self
                .reader()
                .watch_chain_after(id, previous.after, previous.seq)?
                .unwrap_or(previous.after),
            None => 0,
        };
        self.append_from(
            id,
            live,
            WbEvent::WatchTurn {
                turn_id: turn.id.clone(),
                chain_after,
            },
        )?;
        Ok(())
    }

    /// Whether consecutive watch turns lead back to a parent message.
    pub(super) fn watch_reply_owed(&self, record: &ThreadRecord, end: &End) -> crate::Result<bool> {
        let Some(parent) = &record.summary.parent_thread_id else {
            return Ok(false);
        };
        let id = &record.summary.id;
        let reader = self.reader();
        let Some(after) = reader.watch_chain_after(id, end.after, end.seq)? else {
            return Ok(false);
        };
        reader.has_parent_message(id, parent, after, end.seq)
    }

    /// Find an owed watch answer that a later, unrelated turn did not replace.
    pub(super) fn unread_watch_end(
        &self,
        record: &ThreadRecord,
        before: i64,
        after: i64,
    ) -> crate::Result<Option<End>> {
        if record.summary.parent_thread_id.is_none() {
            return Ok(None);
        }
        let id = &record.summary.id;
        for seq in self.reader().unread_watch_ends(id, after, before)? {
            if let Some(end) = self.turn_end_through(id, seq)?.filter(|end| end.seq == seq)
                && self.watch_reply_owed(record, &end)?
            {
                return Ok(Some(end));
            }
        }
        Ok(None)
    }
}
