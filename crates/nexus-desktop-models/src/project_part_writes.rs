//! The project page's writes (`project_parts.rs` holds the reads). Each write carries its own idempotency key, waits
//! for the Gateway's answer and changes nothing on screen before it: no optimistic update. Offline they are off, and
//! nothing is queued. A 403 means the person is no longer an admin of the project: the controls go, and one inline line
//! says why. After a setup or secret change the project's status is read again.

use std::collections::HashMap;

use gpui_kit::{Context, Task};
use serde_json::{Value, json};

use super::project_create::{MemberPick, MemberRole, Step, new_key, step_error};
use super::project_parts::{Page, Which};
use super::project_parts_parse::MemberRow;
use super::project_store::offline;
use super::projects_mode::ProjectsMode;
use nexus_desktop_services::gateway_call::Verb;

/// A pick of the last Add that did not save, with the key it keeps for Retry.
#[derive(Clone, Debug)]
pub struct FailedAdd {
    pub pick: MemberPick,
    pub key: String,
    pub error: String,
}

/// Where the secret dialog's save is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SecretSave {
    #[default]
    Idle,
    Saving,
    Saved,
    /// It did not save: the line. The dialog clears the value.
    Failed(String),
}

/// One project page's writes and the lines they show.
#[derive(Default)]
pub struct PageWrites {
    /// Member rows saving, by [`row_key`].
    saving: HashMap<String, Task<()>>,
    adding: Option<Task<()>>,
    pub failed_adds: Vec<FailedAdd>,
    /// The picks the last Add saved, by name, for the failed line ("platform was added").
    pub added: Vec<String>,
    pub members_line: Option<String>,
    pub secrets_line: Option<String>,
    pub setup_line: Option<String>,
    /// A write came back 403: the person is not an admin here any more.
    pub demoted: bool,
    pub secret_save: SecretSave,
    secret_task: Option<Task<()>>,
    deleting: HashMap<String, Task<()>>,
    setup_task: Option<Task<()>>,
    /// The base branch dialog's save (`project_repo_base.rs`).
    pub base_save: SecretSave,
    pub(super) base_task: Option<Task<()>>,
    /// The bases saved here, by the repository's Gateway key (None: cleared), until the project's answer says them.
    pub bases: HashMap<String, Option<String>>,
    /// The repository being added or removed (`project_repo_edit.rs`), and why the last one did not save.
    pub repo_change: Option<super::project_repo_edit::RepoChange>,
    pub(super) repo_task: Option<Task<()>>,
    pub repos_line: Option<String>,
    /// Why the instructions did not save.
    pub instructions_line: Option<String>,
    instructions_task: Option<Task<()>>,
}

impl PageWrites {
    pub fn saving(&self, row: &MemberRow) -> bool {
        self.saving.contains_key(&row_key(row))
    }

    pub fn adding(&self) -> bool {
        self.adding.is_some()
    }

    pub fn deleting(&self, name: &str) -> bool {
        self.deleting.contains_key(name)
    }

    pub fn setup_busy(&self) -> bool {
        self.setup_task.is_some()
    }

    pub fn instructions_busy(&self) -> bool {
        self.instructions_task.is_some()
    }
}

/// A member row's key: its kind and id.
pub fn row_key(row: &MemberRow) -> String {
    format!("{}:{}", row.subject.path_kind(), row.id)
}

/// Why a write did not save, and whether it was a 403.
pub(super) fn refusal(error: &nexus_client::Error, project: &str) -> (String, bool) {
    if offline(error) {
        return ("Nexus Gateway didn't answer.".into(), false);
    }
    match error {
        nexus_client::Error::Core(core) if core.status == 403 => {
            (format!("You're not an admin of {project} any more."), true)
        }
        nexus_client::Error::Core(core) if !core.message.trim().is_empty() => {
            let message = core.message.trim().trim_end_matches('.');
            let mut chars = message.chars();
            let first = chars
                .next()
                .map(|c| c.to_uppercase().collect::<String>())
                .unwrap_or_default();
            (format!("{first}{}.", chars.as_str()), false)
        }
        _ => ("Try again.".into(), false),
    }
}

impl ProjectsMode {
    /// Whether the page's writes may be sent: Gateway mode, online, with a Gateway.
    pub fn writes_on(&self) -> bool {
        self.mode.gateway() && !self.offline() && self.gateway.is_some() && self.scope.is_some()
    }

    pub(super) fn page_mut(&mut self, id: &str) -> &mut Page {
        self.store.parts.pages.entry(id.to_string()).or_default()
    }

    /// Send one keyed write; `done` takes its answer, for the account and organization it was sent for.
    pub(super) fn send(
        &mut self,
        verb: Verb,
        path: String,
        body: Option<Value>,
        key: String,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, nexus_client::Result<Value>, &mut Context<Self>) + 'static,
    ) -> Option<Task<()>> {
        self.send_with(verb, path, body, key, None, cx, done)
    }

    /// [`Self::send`] with an explicit `If-Match`: the version the person saw.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn send_with(
        &mut self,
        verb: Verb,
        path: String,
        body: Option<Value>,
        key: String,
        if_match: Option<String>,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, nexus_client::Result<Value>, &mut Context<Self>) + 'static,
    ) -> Option<Task<()>> {
        if !self.writes_on() {
            return None;
        }
        let (gateway, scope) = (self.gateway.clone()?, self.scope.clone()?);
        let request = match if_match {
            Some(tag) => gateway.write_matched(verb, path, body, key, tag),
            None => gateway.write_keyed(verb, path, body, key),
        };
        Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                // An answer for an account or organization left meanwhile changes nothing here.
                if this.scope.as_deref() == Some(scope.as_str()) {
                    done(this, answer, cx);
                    cx.notify();
                }
            });
        }))
    }

    /// Add `picks` to project `id`, one call each with its own key. The ones that fail stay for Retry, with their keys.
    pub fn add_members(&mut self, id: &str, project: &str, org: &str, picks: Vec<MemberPick>, cx: &mut Context<Self>) {
        let adds = picks
            .into_iter()
            .map(|pick| FailedAdd {
                pick,
                key: new_key(),
                error: String::new(),
            })
            .collect();
        self.send_adds(id, project, org, adds, cx);
    }

    /// Send the failed picks again, with their first keys.
    pub fn retry_adds(&mut self, id: &str, project: &str, org: &str, cx: &mut Context<Self>) {
        let adds = std::mem::take(&mut self.page_mut(id).writes.failed_adds);
        self.send_adds(id, project, org, adds, cx);
    }

    pub fn dismiss_adds(&mut self, id: &str) {
        let writes = &mut self.page_mut(id).writes;
        writes.failed_adds.clear();
        writes.added.clear();
    }

    fn send_adds(&mut self, id: &str, project: &str, org: &str, adds: Vec<FailedAdd>, cx: &mut Context<Self>) {
        if adds.is_empty() || !self.writes_on() || self.page_mut(id).writes.adding() {
            return;
        }
        let (Some(gateway), Some(scope)) = (self.gateway.clone(), self.scope.clone()) else {
            return;
        };
        let (project_id, project, org) = (id.to_string(), project.to_string(), org.to_string());
        let task = cx.spawn(async move |this, cx| {
            let mut failed = Vec::new();
            let mut added = Vec::new();
            let mut demoted = false;
            // One at a time: the Gateway sees them in the order picked.
            for mut add in adds {
                let path =
                    nexus_client::projects::member(&project_id, add.pick.who.subject.path_kind(), &add.pick.who.id);
                let body = json!({ "role": add.pick.role.as_str() });
                match gateway.write_keyed(Verb::Put, path, Some(body), add.key.clone()).await {
                    Ok(_) => added.push(add.pick.who.name.clone()),
                    Err(error) => {
                        let (line, refused) = refusal(&error, &project);
                        demoted |= refused;
                        add.error = if refused {
                            line
                        } else {
                            step_error(&error, &Step::Member(add.pick.clone()), &org)
                        };
                        failed.push(add);
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                let Some(page) = this.page_for(&scope, &project_id) else {
                    return;
                };
                page.writes.adding = None;
                page.writes.failed_adds = failed;
                page.writes.added = added;
                page.writes.demoted |= demoted;
                this.load_part(&project_id, Which::Members, cx);
                cx.notify();
            });
        });
        let writes = &mut self.page_mut(id).writes;
        writes.members_line = None;
        writes.adding = Some(task);
        cx.notify();
    }

    /// Change member `row`'s role in project `id`, or remove them (`role` None). The row shows the save until the
    /// Gateway answers; then the list is read again. `name` is the row's name, for the line.
    pub fn change_member(
        &mut self,
        id: &str,
        project: &str,
        row: &MemberRow,
        role: Option<MemberRole>,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let key = row_key(row);
        if self.page_mut(id).writes.saving.contains_key(&key) {
            return;
        }
        let path = nexus_client::projects::member(id, row.subject.path_kind(), &row.id);
        let (verb, body) = match role {
            Some(role) => (Verb::Put, Some(json!({ "role": role.as_str() }))),
            None => (Verb::Delete, None),
        };
        let (project_id, project, name, row_id) = (id.to_string(), project.to_string(), name.to_string(), key.clone());
        let task = self.send(verb, path, body, new_key(), cx, move |this, answer, cx| {
            let page = this.page_mut(&project_id);
            page.writes.saving.remove(&row_id);
            match answer {
                Ok(_) => page.writes.members_line = None,
                Err(error) => {
                    let (line, refused) = refusal(&error, &project);
                    page.writes.demoted |= refused;
                    let what = if role.is_some() { "changed" } else { "removed" };
                    page.writes.members_line = Some(format!("{name} wasn't {what}. {line}"));
                }
            }
            this.load_part(&project_id, Which::Members, cx);
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).writes;
            writes.members_line = None;
            writes.saving.insert(key, task);
            cx.notify();
        }
    }

    /// Set secret `name` of project `id` to `value` (add or replace). The value goes into the call and nowhere else.
    pub fn save_secret(&mut self, id: &str, project: &str, name: &str, value: String, cx: &mut Context<Self>) {
        if self.page_mut(id).writes.secret_save == SecretSave::Saving {
            return;
        }
        let path = nexus_client::projects::secret(id, name);
        let (project_id, project, secret) = (id.to_string(), project.to_string(), name.to_string());
        let body = Some(json!({ "value": value }));
        let task = self.send(Verb::Put, path, body, new_key(), cx, move |this, answer, cx| {
            let page = this.page_mut(&project_id);
            page.writes.secret_task = None;
            match answer {
                Ok(_) => {
                    page.writes.secret_save = SecretSave::Saved;
                    this.load_part(&project_id, Which::Secrets, cx);
                    this.read_status(&project_id, cx);
                }
                Err(error) => {
                    let (line, refused) = refusal(&error, &project);
                    page.writes.demoted |= refused;
                    page.writes.secret_save = SecretSave::Failed(format!(
                        "{secret} wasn't saved. {line} Nothing changed, and Nexus didn't keep the value."
                    ));
                }
            }
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).writes;
            writes.secret_save = SecretSave::Saving;
            writes.secret_task = Some(task);
            cx.notify();
        }
    }

    /// The secret dialog closed: its save state goes.
    pub fn clear_secret_save(&mut self, id: &str) {
        let writes = &mut self.page_mut(id).writes;
        if writes.secret_save != SecretSave::Saving {
            writes.secret_save = SecretSave::Idle;
        }
    }

    pub fn delete_secret(&mut self, id: &str, project: &str, name: &str, cx: &mut Context<Self>) {
        if self.page_mut(id).writes.deleting.contains_key(name) {
            return;
        }
        let path = nexus_client::projects::secret(id, name);
        let (project_id, project, secret) = (id.to_string(), project.to_string(), name.to_string());
        let task = self.send(Verb::Delete, path, None, new_key(), cx, move |this, answer, cx| {
            let page = this.page_mut(&project_id);
            page.writes.deleting.remove(&secret);
            match answer {
                Ok(_) => page.writes.secrets_line = None,
                Err(error) => {
                    let (line, refused) = refusal(&error, &project);
                    page.writes.demoted |= refused;
                    page.writes.secrets_line = Some(format!("{secret} wasn't deleted. {line}"));
                }
            }
            this.load_part(&project_id, Which::Secrets, cx);
            this.read_status(&project_id, cx);
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).writes;
            writes.secrets_line = None;
            writes.deleting.insert(name.to_string(), task);
            cx.notify();
        }
    }

    /// Save `script` as project `id`'s next setup version (`Some`), which starts a check; or check the current one
    /// again (`None`).
    pub fn save_setup(&mut self, id: &str, project: &str, script: Option<String>, cx: &mut Context<Self>) {
        if self.page_mut(id).writes.setup_busy() {
            return;
        }
        let (path, body) = match script {
            Some(script) => (
                nexus_client::projects::setup_versions(id),
                Some(json!({ "script": script })),
            ),
            None => (nexus_client::projects::setup_check(id), None),
        };
        let saving = body.is_some();
        let (project_id, project) = (id.to_string(), project.to_string());
        let task = self.send(Verb::Post, path, body, new_key(), cx, move |this, answer, cx| {
            this.page_mut(&project_id).writes.setup_task = None;
            match answer {
                Ok(value) => {
                    this.page_mut(&project_id).writes.setup_line = None;
                    this.take_status(&project_id, &value, cx);
                }
                Err(error) => {
                    let (line, refused) = refusal(&error, &project);
                    let page = this.page_mut(&project_id);
                    page.writes.demoted |= refused;
                    let what = if saving {
                        "The setup wasn't saved."
                    } else {
                        "The check didn't start."
                    };
                    page.writes.setup_line = Some(format!("{what} {line}"));
                }
            }
            this.load_part(&project_id, Which::Setup, cx);
            this.read_status(&project_id, cx);
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).writes;
            writes.setup_line = None;
            writes.setup_task = Some(task);
            cx.notify();
        }
    }

    /// Save `text` as project `id`'s instructions, which every new agent session in it gets. Empty clears them.
    pub fn save_instructions(&mut self, id: &str, project: &str, text: String, cx: &mut Context<Self>) {
        if self.page_mut(id).writes.instructions_busy() {
            return;
        }
        let path = nexus_client::projects::instructions(id);
        let (project_id, project) = (id.to_string(), project.to_string());
        let body = Some(json!({ "text": text }));
        let task = self.send(Verb::Put, path, body, new_key(), cx, move |this, answer, cx| {
            let page = this.page_mut(&project_id);
            page.writes.instructions_task = None;
            match answer {
                Ok(_) => page.writes.instructions_line = None,
                Err(error) => {
                    let (line, refused) = refusal(&error, &project);
                    page.writes.demoted |= refused;
                    page.writes.instructions_line = Some(format!("The instructions weren't saved. {line}"));
                }
            }
            this.load_part(&project_id, Which::Instructions, cx);
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).writes;
            writes.instructions_line = None;
            writes.instructions_task = Some(task);
            cx.notify();
        }
    }
}
