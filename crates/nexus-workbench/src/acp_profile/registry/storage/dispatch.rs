use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock, Mutex, RwLock, Weak},
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use super::{ProfileId, RunApproval, current_approval, scope_move};

type ProfileGate = RwLock<()>;
static GATES: LazyLock<Mutex<BTreeMap<ProfileId, Weak<ProfileGate>>>> = LazyLock::new(Mutex::default);

pub(super) fn profile_gate(id: ProfileId) -> Arc<ProfileGate> {
    let mut gates = GATES.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(gate) = gates.get(&id).and_then(Weak::upgrade) {
        return gate;
    }
    gates.retain(|_, gate| gate.strong_count() > 0);
    let gate = Arc::new(RwLock::new(()));
    gates.insert(id, Arc::downgrade(&gate));
    gate
}

impl RunApproval {
    pub(crate) fn while_current<T>(&self, call: impl FnOnce() -> T) -> Option<T> {
        let _dispatch = self.gate.read().ok()?;
        self.current()?;
        let answer = call();
        self.current()?;
        Some(answer)
    }

    pub(crate) fn current(&self) -> Option<()> {
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        db.busy_timeout(Duration::from_millis(100)).ok()?;
        let read = Transaction::new_unchecked(&db, TransactionBehavior::Deferred).ok()?;
        if scope_move::blocked(&read, &self.scope, self.owner).ok()? {
            return None;
        }
        current_approval(&read, &self.scope, self.owner, self.id, self.revision)
            .ok()?
            .then_some(())
    }
}
