//! The writes of a project's bot grants (`project_memory_grants.rs` holds the reads and the authorization epoch). A
//! project admin gives a bot read, or read and write, access to the project's notes, and removes it. Each write is a
//! `PUT` or `DELETE` of `/v1/projects/{id}/memory/grants/{botId}` with its own idempotency key and no `If-Match`:
//! grants have no version. The row is busy until the Gateway answers, and nothing on screen changes before it. A
//! write that saved reads the grants again. A definite refusal (a 4xx) leaves the row usable with one line on why. When
//! the outcome is unknown (no answer, a timeout, a 5xx), the row says it is checking and the grants are read again:
//! the line goes if the rows show the change, and says it failed if they don't. A 403 demotes: the list goes. A
//! write's answer from an older epoch changes nothing. Add bot (`add_grant`) sends only for a bot with no grant in a
//! current grants list ([`MemoryGrants::can_add`]); changing access (`set_grant`) only for a bot with a row.

use gpui_kit::Context;
use nexus_client::project_memory::{SetGrantRequest, grant};
use serde_json::Value;

use super::project_create::new_key;
use super::project_memory_grants::MemoryGrants;
use super::project_memory_settings::memory_refusal;
use super::project_store::offline;
use super::projects_mode::ProjectsMode;
use nexus_desktop_services::gateway_call::Verb;

/// Why a grant write did not save, and whether it was a 403 (the person is no admin of the project any more).
pub fn grant_refusal(error: &nexus_client::Error) -> (String, bool) {
    if offline(error) {
        return ("Nexus Gateway didn't answer.".into(), false);
    }
    let line = match error {
        nexus_client::Error::Core(core) if core.status == 403 => return (memory_refusal(error), true),
        nexus_client::Error::Core(core) => match core.code.as_deref() {
            Some("bot_not_found") => "This bot is gone. It was deleted, or it belongs to another organization.",
            Some("project_not_found") => "This project is gone, or you can't see it any more.",
            Some("project_archived") => "This project is archived. Unarchive it to change bot access.",
            _ => "Try again.",
        },
        _ => "Try again.",
    };
    (line.into(), false)
}

/// What a write asks a bot's grant to become: read access with write access or not, or gone (`None`).
pub type Want = Option<bool>;

/// The row's line while a write whose outcome is unknown waits for the grants read that settles it.
pub const CHECKING: &str = "Checking whether the change was saved…";

/// A write whose outcome is unknown, waiting for a grants read: what it asked for, and the line to show if the rows
/// don't have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub want: Want,
    pub failed: String,
}

impl MemoryGrants {
    /// Whether the rows already give bot `bot` what `want` asks: a row with that write access (read implied), or, for
    /// a remove, no row at all. A remove deletes the row, so a row with no access still there means it did not land.
    pub fn holds(&self, bot: &str, want: Want) -> bool {
        let row = self
            .rows
            .as_deref()
            .and_then(|rows| rows.iter().find(|row| row.bot_id == bot));
        match (want, row) {
            (Some(write), Some(row)) => row.write == write && (row.read || row.write),
            (Some(_), None) => false,
            (None, row) => row.is_none(),
        }
    }

    /// A grants read landed: each write it settles loses its checking line if the rows show what it asked, and shows
    /// its failure line if they don't.
    pub(super) fn settle_checks(&mut self) {
        let checks: Vec<(String, Check)> = self.checks.drain().collect();
        for (bot, check) in checks {
            if self.holds(&bot, check.want) {
                self.lines.remove(&bot);
            } else {
                self.lines.insert(bot, check.failed);
            }
        }
    }

    /// A grants read failed: the checking lines go (the section's error and Retry say why), and the writes stay
    /// unsettled until a read lands.
    pub(super) fn checks_unread(&mut self) {
        for bot in self.checks.keys() {
            self.lines.remove(bot);
        }
    }

    /// The writes being checked will never be settled (the grants went, or the person was demoted): they go, and so
    /// do their checking lines, so no line is left that no read will clear.
    pub(super) fn drop_checks(&mut self) {
        for (bot, _) in self.checks.drain() {
            self.lines.remove(&bot);
        }
    }
}

impl ProjectsMode {
    /// Change the access of bot `bot`, which has a grant on project `id`: read, or read and write (`write`, which
    /// implies read). A bot with no row is left alone: Add bot uses [`Self::add_grant`].
    pub fn set_grant(&mut self, id: &str, bot: &str, write: bool, cx: &mut Context<Self>) {
        let granted = self
            .page(id)
            .and_then(|page| page.grants.rows.as_deref())
            .is_some_and(|rows| rows.iter().any(|row| row.bot_id == bot));
        if granted {
            self.grant_write(id, bot, Some(write), "Access wasn't changed.", cx);
        }
    }

    /// Add bot's pick: give bot `bot` read access to project `id`'s notes. It sends only while the grants list is
    /// current ([`MemoryGrants::can_add`]) and shows no grant for the bot, so a pick from a picker drawn before a
    /// refresh can never overwrite a grant the refresh revealed.
    pub fn add_grant(&mut self, id: &str, bot: &str, cx: &mut Context<Self>) {
        let Some(grants) = self.page(id).map(|page| &page.grants) else {
            return;
        };
        let granted = grants
            .rows
            .as_deref()
            .is_some_and(|rows| rows.iter().any(|row| row.bot_id == bot));
        if grants.can_add() && !granted {
            self.grant_write(id, bot, Some(false), "The bot wasn't added.", cx);
        }
    }

    /// Take bot `bot`'s access to project `id`'s notes away. No confirmation: it is added back as easily.
    pub fn remove_grant(&mut self, id: &str, bot: &str, cx: &mut Context<Self>) {
        self.grant_write(id, bot, None, "Access wasn't removed.", cx);
    }

    /// Send one grant write for bot `bot`'s row, unless the row is busy or the person is not a project admin: a `PUT`
    /// of `want`'s access, or a `DELETE` for `None`.
    fn grant_write(&mut self, id: &str, bot: &str, want: Want, failed: &'static str, cx: &mut Context<Self>) {
        let page = self.page_mut(id);
        let admin = matches!(&page.memory.value, Some(Some(state)) if state.access.admin);
        if !admin || page.grants.busy(bot) {
            return;
        }
        let (verb, body) = match want {
            Some(write) => (
                Verb::Put,
                serde_json::to_value(SetGrantRequest { read: true, write }).ok(),
            ),
            None => (Verb::Delete, None),
        };
        let epoch = page.grants.epoch();
        page.grants.next_write += 1;
        let write = page.grants.next_write;
        let (project, bot_id) = (id.to_string(), bot.to_string());
        let path = grant(id, bot);
        let task = self.send(verb, path, body, new_key(), cx, move |this, answer, cx| {
            this.grant_written(&project, &bot_id, epoch, write, want, failed, answer, cx)
        });
        if let Some(task) = task {
            let grants = &mut self.page_mut(id).grants;
            grants.lines.remove(bot);
            grants.checks.remove(bot);
            grants.writes.insert(bot.to_string(), (write, task));
            cx.notify();
        }
    }

    /// Write number `write` on bot `bot`'s row of project `id`, asking for `want`, answered. It changes nothing unless
    /// its epoch is still the current one and the row's write is still this one.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn grant_written(
        &mut self,
        id: &str,
        bot: &str,
        epoch: u64,
        write: u64,
        want: Want,
        failed: &'static str,
        answer: nexus_client::Result<Value>,
        cx: &mut Context<Self>,
    ) {
        let grants = &mut self.page_mut(id).grants;
        let own = grants.writes.get(bot).map(|(number, _)| *number) == Some(write);
        if !grants.current(epoch) || !own {
            return;
        }
        grants.writes.remove(bot);
        let error = match answer {
            Ok(_) => {
                grants.lines.remove(bot);
                self.load_grants(id, cx);
                return;
            }
            Err(error) => error,
        };
        let (line, demoted) = grant_refusal(&error);
        if demoted {
            self.demote_memory(id);
            // The list goes with the demotion: the section's own line says why.
            self.page_mut(id).memory_writes.line = Some(format!("{failed} {line}"));
            return;
        }
        if definite_refusal(&error) {
            grants.lines.insert(bot.to_string(), format!("{failed} {line}"));
            return;
        }
        // No definite refusal (no answer, a timeout, a 5xx): the write may have landed. The list is read again, and
        // its answer settles the row's line.
        grants.lines.insert(bot.to_string(), CHECKING.into());
        let failed = format!("{failed} {line}");
        grants.checks.insert(bot.to_string(), Check { want, failed });
        self.load_grants(id, cx);
    }
}

/// Whether a write's failure says for sure that nothing changed: a 4xx answer. Anything else (no answer, a timeout, a
/// 5xx) leaves the outcome unknown.
pub fn definite_refusal(error: &nexus_client::Error) -> bool {
    matches!(error, nexus_client::Error::Core(core) if (400..500).contains(&core.status))
}
