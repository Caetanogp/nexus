//! The bots' grants on a project's shared memory, for the General tab's Project memory section, behind
//! `NEXUS_UI_PROJECT_MEMORY`: which bots read or write the project's notes. A project admin lists them, changes a
//! bot's access and removes it (`project_memory_grant_writes.rs`); no one else reads them.
//!
//! Whether the person is a project admin is the Memory read's `access.admin`. The grants are read only when a Memory
//! read answers it true, and again on each later Memory read that does. Memory and the grants share an authorization
//! epoch. A demotion moves it on: a grants read or write answering 403, or a Memory read that says the person is not
//! an admin, refuses them (403) or finds no project memory (404 or 405). It clears the rows and every busy row, and
//! stops the Memory and grants reads, so a fresh Memory read can start at once. Each read and write keeps the epoch
//! it started in, and an answer from an older epoch changes nothing. Each grants read also keeps a generation: a newer
//! read supersedes it.

use std::collections::HashMap;

use gpui_kit::{Context, Task};
use nexus_client::project_memory::{BotGrant, MemoryState, read_grants};
use serde_json::Value;

use super::project_memory_grant_writes::Check;
use super::project_parts::read_error;
use super::projects_mode::ProjectsMode;

/// A bot of the organization: the rows name their bots from these, and Add bot lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantBot {
    pub id: String,
    pub name: String,
}

/// One project's bot grants: the rows, their reads and each row's write.
#[derive(Default)]
pub struct MemoryGrants {
    /// The authorization epoch, shared with the project's Memory read. A demotion moves it on.
    epoch: u64,
    /// The newest grants read's number. A read's answer lands only while it is still the newest.
    generation: u64,
    /// The grants, once read for an admin. None before, while hidden, and after a demotion.
    pub rows: Option<Vec<BotGrant>>,
    /// This Gateway keeps no grants (the route answers 404 or 405): the list stays away.
    pub unavailable: bool,
    /// Why the last grants read failed.
    pub error: Option<String>,
    read: Option<Task<()>>,
    /// The organization's bots (`GET /v1/bots`), once read.
    pub bots: Option<Vec<GrantBot>>,
    bots_read: Option<Task<()>>,
    /// Each row's write on its way, by bot id, with the write's number.
    pub(super) writes: HashMap<String, (u64, Task<()>)>,
    /// The number the next write takes.
    pub(super) next_write: u64,
    /// Why a row's last write did not save, or that it is being checked, by bot id.
    pub lines: HashMap<String, String>,
    /// The writes whose outcome is unknown, by bot id, until a grants read settles them.
    pub(super) checks: HashMap<String, Check>,
}

impl MemoryGrants {
    /// The authorization epoch a Memory or grants read starts in.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// A grants read is on its way.
    pub fn reading(&self) -> bool {
        self.read.is_some()
    }

    /// The organization's bots are being read.
    pub fn bots_reading(&self) -> bool {
        self.bots_read.is_some()
    }

    /// Bot `bot`'s row has a write on its way.
    pub fn busy(&self, bot: &str) -> bool {
        self.writes.contains_key(bot)
    }

    /// Bot `bot`'s name from the organization's bots, else its id.
    pub fn bot_name(&self, bot: &str) -> String {
        self.bots
            .as_deref()
            .and_then(|bots| bots.iter().find(|known| known.id == bot))
            .map_or_else(|| bot.to_string(), |known| known.name.clone())
    }

    /// Add bot may offer bots: the rows are the newest read's, it succeeded, and no grants read is on its way (as after
    /// a write). Otherwise a bot with a grant the rows don't show yet could be offered, and its add would overwrite
    /// that grant.
    pub fn can_add(&self) -> bool {
        self.rows.is_some() && self.read.is_none() && self.error.is_none()
    }

    /// The organization's bots with no grant on the project and no write on its way: what Add bot offers. Nothing
    /// unless [`Self::can_add`].
    pub fn addable(&self) -> Vec<GrantBot> {
        if !self.can_add() {
            return Vec::new();
        }
        let granted = |id: &str| {
            self.rows
                .as_deref()
                .is_some_and(|rows| rows.iter().any(|row| row.bot_id == id))
        };
        self.bots
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|bot| !granted(&bot.id) && !self.busy(&bot.id))
            .cloned()
            .collect()
    }

    /// Whether `epoch` is still the current one.
    pub(super) fn current(&self, epoch: u64) -> bool {
        self.epoch == epoch
    }
}

/// What a Memory read's answer leads to.
enum AfterMemory {
    /// The person is a project admin: read the grants.
    Grants,
    /// The person is no admin here any more, or the project keeps no memory.
    Demote,
    /// A failed read that keeps the last value: nothing changes.
    Nothing,
}

/// The access a grant gives, as a row says it. Write implies read; a grant with neither gives no access.
pub fn access_line(grant: &BotGrant) -> &'static str {
    match (grant.read, grant.write) {
        (_, true) => "Can read and write",
        (true, false) => "Can read",
        (false, false) => "No access",
    }
}

impl ProjectsMode {
    /// Project `id`'s Memory read answered, for `scope`, started in `epoch`. An answer from an older epoch, or for
    /// another account or organization, changes nothing.
    pub(super) fn memory_read(
        &mut self,
        scope: &str,
        id: &str,
        epoch: u64,
        answer: nexus_client::Result<Option<MemoryState>>,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_for(scope, id) else {
            return;
        };
        if !page.grants.current(epoch) {
            return;
        }
        let refused = matches!(&answer, Err(nexus_client::Error::Core(core)) if core.status == 403);
        let failed = answer.is_err();
        page.memory.take(answer);
        let after = if refused {
            AfterMemory::Demote
        } else if failed {
            AfterMemory::Nothing
        } else {
            match &page.memory.value {
                Some(Some(state)) if state.access.admin => AfterMemory::Grants,
                _ => AfterMemory::Demote,
            }
        };
        match after {
            AfterMemory::Grants => self.load_grants(id, cx),
            AfterMemory::Demote => self.demote_memory(id),
            AfterMemory::Nothing => {}
        }
        cx.notify();
    }

    /// Read project `id`'s grants, when its Memory read says the person is a project admin. A read on its way is
    /// superseded: its answer will not land. Gateway mode only.
    pub(super) fn load_grants(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.mode.gateway() {
            return;
        }
        let (Some(gateway), Some(scope)) = (self.gateway.clone(), self.scope.clone()) else {
            return;
        };
        let page = self.page_mut(id);
        let admin = matches!(&page.memory.value, Some(Some(state)) if state.access.admin);
        if !admin {
            return;
        }
        page.grants.generation += 1;
        let (epoch, generation) = (page.grants.epoch, page.grants.generation);
        let request = gateway.read(&nexus_client::project_memory::grants(id));
        let project = id.to_string();
        page.grants.read = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.grants_read(&scope, &project, epoch, generation, answer, cx)
            });
        }));
        if self.page_mut(id).grants.bots.is_none() {
            self.refresh_grant_bots(id, cx);
        }
        cx.notify();
    }

    /// A grants read answered. It lands only in its own epoch and while it is the newest read.
    pub(super) fn grants_read(
        &mut self,
        scope: &str,
        id: &str,
        epoch: u64,
        generation: u64,
        answer: nexus_client::Result<Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_for(scope, id) else {
            return;
        };
        let grants = &mut page.grants;
        if !grants.current(epoch) || grants.generation != generation {
            return;
        }
        grants.read = None;
        match answer {
            Ok(value) => {
                grants.rows = Some(read_grants(&value));
                grants.unavailable = false;
                grants.error = None;
                grants.settle_checks();
            }
            Err(nexus_client::Error::Core(core)) if core.status == 404 || core.status == 405 => {
                grants.rows = None;
                grants.unavailable = true;
                grants.error = None;
                grants.drop_checks();
            }
            Err(nexus_client::Error::Core(core)) if core.status == 403 => self.demote_memory(id),
            Err(error) => {
                grants.error = Some(read_error(&error));
                grants.checks_unread();
            }
        }
        cx.notify();
    }

    /// Read the organization's bots for project `id`'s grants: their names, and what Add bot offers. The first grants
    /// read asks for them, and Add bot asks again each time it opens, so a bot made since shows. While a read is on its
    /// way, no second one starts; the bots read last stay meanwhile. A failed read keeps them too.
    pub fn refresh_grant_bots(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.mode.gateway() {
            return;
        }
        let (Some(gateway), Some(scope)) = (self.gateway.clone(), self.scope.clone()) else {
            return;
        };
        let grants = &mut self.page_mut(id).grants;
        if grants.bots_reading() {
            return;
        }
        let request = gateway.read(nexus_client::bots::BOTS);
        let project = id.to_string();
        grants.bots_read = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                let Some(page) = this.page_for(&scope, &project) else {
                    return;
                };
                page.grants.bots_read = None;
                if let Ok(value) = answer {
                    let bots = nexus_client::bots::read_list(&value)
                        .into_iter()
                        .map(|bot| GrantBot {
                            name: if bot.name.trim().is_empty() {
                                bot.id.clone()
                            } else {
                                bot.name
                            },
                            id: bot.id,
                        })
                        .collect();
                    page.grants.bots = Some(bots);
                }
                cx.notify();
            });
        }));
    }

    /// The person is no admin of project `id` any more, or its memory went: the epoch moves on, the rows and every busy
    /// row go, and the Memory and grants reads stop, so a fresh Memory read can start at once. The memory state shown
    /// loses its admin access until a Memory read gives it back.
    pub(super) fn demote_memory(&mut self, id: &str) {
        let page = self.page_mut(id);
        let grants = &mut page.grants;
        grants.epoch += 1;
        grants.rows = None;
        grants.error = None;
        grants.read = None;
        grants.writes.clear();
        grants.drop_checks();
        grants.lines.clear();
        page.memory.task = None;
        if let Some(Some(state)) = &mut page.memory.value {
            state.access.admin = false;
        }
    }
}

#[cfg(test)]
#[path = "project_memory_grants_tests.rs"]
mod tests;
