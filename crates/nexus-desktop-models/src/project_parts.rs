//! The project page's parts, held by the projects store (`gateway_projects.rs`): each project's members, secrets and
//! setup, and each project's setup status for the sidebar's chip. Each part loads when its tab first opens, with its
//! own loading, error and empty state. An answer for another account or organization is dropped: the scope is checked
//! on each answer, and `ProjectStore::forget` drops every read on the way. Local mode reads no project route; it
//! reads only the organization's people and teams, which New project reads too. The writes are
//! `project_part_writes.rs`; the shapes are `project_parts_parse.rs`.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{Context, Task};
use serde_json::Value;

use super::project_create::{Candidate, parse_people, parse_teams};
use super::project_part_writes::PageWrites;
use super::project_parts_parse::{
    MemberRow, SecretRow, Setup, Version, count_secrets, parse_members, parse_secrets, parse_setup, parse_versions,
};
use super::project_store::{SetupStatus, offline};
use super::projects_mode::ProjectsMode;

/// A check that is running is read again this often while the window shows.
pub const VERIFY_POLL: Duration = Duration::from_secs(15);

/// One read part: what the last good read gave and when, and why the last read failed.
pub struct Part<T> {
    pub value: Option<T>,
    pub read_at_ms: i64,
    /// The last read failed: the line the tab shows.
    pub error: Option<String>,
    /// The last read could not reach the Gateway.
    pub offline: bool,
    /// The read on its way. Dropping it stops the read: its answer never lands.
    pub(super) task: Option<Task<()>>,
}

impl<T> Default for Part<T> {
    fn default() -> Self {
        Self {
            value: None,
            read_at_ms: 0,
            error: None,
            offline: false,
            task: None,
        }
    }
}

impl<T> Part<T> {
    /// The first read is on its way: the tab draws skeleton rows.
    pub fn loading(&self) -> bool {
        self.value.is_none() && self.error.is_none()
    }

    pub fn reading(&self) -> bool {
        self.task.is_some()
    }

    /// Take a read's answer: a good one replaces the value, a failure keeps it and says why.
    pub(super) fn take(&mut self, answer: nexus_client::Result<T>) {
        self.task = None;
        match answer {
            Ok(value) => {
                self.value = Some(value);
                self.read_at_ms = nexus_desktop_services::clock::now_ms();
                self.error = None;
                self.offline = false;
            }
            Err(error) => {
                self.offline = offline(&error);
                self.error = Some(read_error(&error));
            }
        }
    }
}

/// Why a read failed, as a tab says it.
pub(super) fn read_error(error: &nexus_client::Error) -> String {
    if offline(error) {
        "Nexus Gateway didn't answer.".into()
    } else {
        match error {
            nexus_client::Error::Core(core) if core.status == 403 => "You can't see this part of the project.".into(),
            _ => "Nexus Gateway couldn't send it. Try again.".into(),
        }
    }
}

/// A project's instructions from its read. A Gateway without them answers as for a path it has no route for (404, or
/// 405 where another route's pattern matches): `None`, so the tab says they are not on rather than failing.
fn instructions_of(answer: nexus_client::Result<Value>) -> nexus_client::Result<Option<String>> {
    match answer {
        Ok(value) => Ok(Some(
            value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        )),
        Err(nexus_client::Error::Core(core)) if core.status == 404 || core.status == 405 => Ok(None),
        Err(error) => Err(error),
    }
}

/// A project's setup and its versions, read together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupRead {
    pub setup: Setup,
    pub versions: Vec<Version>,
}

/// One project's page: its three parts and the writes they show.
#[derive(Default)]
pub struct Page {
    pub members: Part<Vec<MemberRow>>,
    pub secrets: Part<Vec<SecretRow>>,
    pub setup: Part<SetupRead>,
    /// The project's instructions: what every agent session in it reads (`CLAUDE.md`, `AGENTS.md`). `None` when the
    /// Gateway keeps none for any project: the routes are not on there.
    pub instructions: Part<Option<String>>,
    /// The project's shared memory settings (`project_memory_settings.rs`), read only with `NEXUS_UI_PROJECT_MEMORY`.
    pub memory: super::project_memory_settings::MemoryPart,
    pub memory_writes: super::project_memory_settings::MemoryWrites,
    /// The bots' grants on the project's memory (`project_memory_grants.rs`), read only for a project admin.
    pub grants: super::project_memory_grants::MemoryGrants,
    pub writes: PageWrites,
}

/// Every project page's parts, the chips' statuses, and the organization's lists the pages name people from.
#[derive(Default)]
pub struct Parts {
    pub(super) pages: HashMap<String, Page>,
    /// Each project's last setup answer, for its chip.
    statuses: HashMap<String, Setup>,
    status_reads: HashMap<String, Task<()>>,
    people: Part<Vec<Candidate>>,
    teams: Part<Vec<Candidate>>,
    org_secrets: Part<usize>,
    poll: Option<Task<()>>,
}

/// Which part a read fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Members,
    Secrets,
    Setup,
    Instructions,
    Memory,
    /// The bots' grants on the project's memory. Read only once a Memory read says the person is a project admin
    /// (`project_memory_grants.rs`).
    Grants,
}

impl ProjectsMode {
    /// Project `id`'s page, once a tab of it opened.
    /// The person the projects are read for: the scope's middle part (`projects_mode::scope`), the person's id, else
    /// the API key's user. None before an account is read.
    pub fn person(&self) -> Option<String> {
        let mut parts = self.scope()?.rsplitn(3, '|');
        let _org = parts.next()?;
        parts.next().filter(|person| !person.is_empty()).map(String::from)
    }

    pub fn page(&self, id: &str) -> Option<&Page> {
        self.store.parts.pages.get(id)
    }

    /// The setup status a project's chip shows, once read. Gateway mode only.
    #[cfg(any(test, feature = "test-support"))]
    pub fn setup_status(&self, id: &str) -> Option<SetupStatus> {
        self.setup_of(id).and_then(|setup| setup.status)
    }

    /// Project `id`'s last setup answer: the chip's tooltip names its version and failed step. Gateway mode only.
    pub fn setup_of(&self, id: &str) -> Option<&Setup> {
        self.mode.gateway().then(|| self.store.parts.statuses.get(id)).flatten()
    }

    fn keep_status(&mut self, id: &str, setup: Setup, cx: &mut Context<Self>) {
        if setup.status.is_some() {
            self.store.parts.statuses.insert(id.to_string(), setup);
            self.schedule_poll(cx);
        }
    }

    fn verifying(&self) -> impl Iterator<Item = &String> {
        self.store
            .parts
            .statuses
            .iter()
            .filter(|(_, setup)| setup.status == Some(SetupStatus::Verifying))
            .map(|(id, _)| id)
    }

    /// The organization's people and teams, once read.
    pub fn org_people(&self) -> &Part<Vec<Candidate>> {
        &self.store.parts.people
    }

    pub fn org_teams(&self) -> &Part<Vec<Candidate>> {
        &self.store.parts.teams
    }

    /// How many shared secrets the organization has; None while unknown or not readable.
    pub fn org_secret_count(&self) -> Option<usize> {
        self.store.parts.org_secrets.value
    }

    /// Read `which` part of project `id`, unless a read of it is on its way. Gateway mode only: Local mode reads no
    /// project route.
    pub fn load_part(&mut self, id: &str, which: Which, cx: &mut Context<Self>) {
        if !self.mode.gateway() {
            return;
        }
        // The grants have their own rule: read only for an admin, each read superseding the last.
        if which == Which::Grants {
            self.load_grants(id, cx);
            return;
        }
        let (Some(gateway), Some(scope)) = (self.gateway.clone(), self.scope.clone()) else {
            return;
        };
        let page = self.store.parts.pages.entry(id.to_string()).or_default();
        let busy = match which {
            Which::Members => page.members.reading(),
            Which::Secrets => page.secrets.reading(),
            Which::Setup => page.setup.reading(),
            Which::Instructions => page.instructions.reading(),
            Which::Memory => page.memory.reading(),
            // Read above, by `load_grants`.
            Which::Grants => true,
        };
        if busy {
            return;
        }
        // The authorization epoch the Memory read starts in: an answer from an older one is dropped.
        let epoch = page.grants.epoch();
        let project = id.to_string();
        let task = match which {
            Which::Members => {
                let request = gateway.read(&nexus_client::projects::members(id));
                cx.spawn(async move |this, cx| {
                    let answer = request.await.map(|value| parse_members(&value));
                    let _ = this.update(cx, |this, cx| {
                        if let Some(page) = this.page_for(&scope, &project) {
                            page.members.take(answer);
                            cx.notify();
                        }
                    });
                })
            }
            Which::Secrets => {
                let request = gateway.read(&nexus_client::projects::secrets(id));
                cx.spawn(async move |this, cx| {
                    let answer = request.await.map(|value| parse_secrets(&value));
                    let _ = this.update(cx, |this, cx| {
                        if let Some(page) = this.page_for(&scope, &project) {
                            page.secrets.take(answer);
                            cx.notify();
                        }
                    });
                })
            }
            Which::Setup => {
                let setup = gateway.read(&nexus_client::projects::setup(id));
                let versions = gateway.read(&nexus_client::projects::setup_versions(id));
                cx.spawn(async move |this, cx| {
                    let (setup, versions) = futures::future::join(setup, versions).await;
                    // The versions are a side list: without them the setup still shows.
                    let answer = setup.map(|value| SetupRead {
                        setup: parse_setup(&value),
                        versions: versions.map(|value| parse_versions(&value)).unwrap_or_default(),
                    });
                    let _ = this.update(cx, |this, cx| this.setup_read(&scope, &project, answer, cx));
                })
            }
            Which::Instructions => {
                let request = gateway.read(&nexus_client::projects::instructions(id));
                cx.spawn(async move |this, cx| {
                    let answer = instructions_of(request.await);
                    let _ = this.update(cx, |this, cx| {
                        if let Some(page) = this.page_for(&scope, &project) {
                            page.instructions.take(answer);
                            cx.notify();
                        }
                    });
                })
            }
            Which::Memory => {
                let request = gateway.read(&nexus_client::project_memory::memory(id));
                cx.spawn(async move |this, cx| {
                    let answer = super::project_memory_settings::memory_of(request.await);
                    let _ = this.update(cx, |this, cx| this.memory_read(&scope, &project, epoch, answer, cx));
                })
            }
            Which::Grants => return,
        };
        let page = self.store.parts.pages.entry(id.to_string()).or_default();
        match which {
            Which::Members => page.members.task = Some(task),
            Which::Secrets => page.secrets.task = Some(task),
            Which::Setup => page.setup.task = Some(task),
            Which::Instructions => page.instructions.task = Some(task),
            Which::Memory => page.memory.task = Some(task),
            Which::Grants => {}
        }
        cx.notify();
    }

    /// The page an answer for `scope` fills; None when the account or organization changed meanwhile.
    pub(super) fn page_for(&mut self, scope: &str, id: &str) -> Option<&mut Page> {
        if self.scope.as_deref() != Some(scope) {
            return None;
        }
        self.store.parts.pages.get_mut(id)
    }

    fn setup_read(&mut self, scope: &str, id: &str, answer: nexus_client::Result<SetupRead>, cx: &mut Context<Self>) {
        let setup = answer.as_ref().ok().map(|read| read.setup.clone());
        let Some(page) = self.page_for(scope, id) else {
            return;
        };
        page.setup.take(answer);
        if let Some(setup) = setup {
            self.keep_status(id, setup, cx);
        }
        cx.notify();
    }

    /// Read the organization's people and teams, to name members (and, in Local mode, to list them). Each is read once
    /// per account; a failed read is tried again on the next call.
    pub fn load_people(&mut self, cx: &mut Context<Self>) {
        let (Some(gateway), Some(scope)) = (self.gateway.clone(), self.scope.clone()) else {
            return;
        };
        let parts = &mut self.store.parts;
        if parts.people.value.is_none() && !parts.people.reading() {
            let request = gateway.read(nexus_client::projects::ORG_MEMBERS);
            let scope = scope.clone();
            parts.people.task = Some(cx.spawn(async move |this, cx| {
                let answer = request.await.map(|value| parse_people(&value));
                let _ = this.update(cx, |this, cx| {
                    if this.scope.as_deref() == Some(scope.as_str()) {
                        this.store.parts.people.take(answer);
                        cx.notify();
                    }
                });
            }));
        }
        if parts.teams.value.is_none() && !parts.teams.reading() {
            let request = gateway.read(nexus_client::projects::TEAMS);
            parts.teams.task = Some(cx.spawn(async move |this, cx| {
                let answer = request.await.map(|value| parse_teams(&value));
                let _ = this.update(cx, |this, cx| {
                    if this.scope.as_deref() == Some(scope.as_str()) {
                        this.store.parts.teams.take(answer);
                        cx.notify();
                    }
                });
            }));
        }
    }

    /// Read how many shared secrets the organization has, once per account. Gateway mode only.
    pub fn load_org_secrets(&mut self, cx: &mut Context<Self>) {
        if !self.mode.gateway() {
            return;
        }
        let (Some(gateway), Some(scope)) = (self.gateway.clone(), self.scope.clone()) else {
            return;
        };
        let part = &mut self.store.parts.org_secrets;
        if part.value.is_some() || part.reading() {
            return;
        }
        let request = gateway.read(nexus_client::projects::ORG_SECRETS);
        part.task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await.map(|value| count_secrets(&value));
            let _ = this.update(cx, |this, cx| {
                if this.scope.as_deref() == Some(scope.as_str()) {
                    this.store.parts.org_secrets.take(answer);
                    cx.notify();
                }
            });
        }));
    }

    /// Read each listed project's setup status for its chip (the list carries none). Gateway mode only.
    pub(super) fn read_statuses(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .gateway_projects()
            .map(|listed| listed.projects.iter().map(|project| project.id.clone()).collect())
            .unwrap_or_default();
        for id in ids {
            self.read_status(&id, cx);
        }
    }

    /// Read project `id`'s setup status again: after a setup or secret change, and while a check runs.
    pub fn read_status(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.mode.gateway() || self.store.parts.status_reads.contains_key(id) {
            return;
        }
        let (Some(gateway), Some(scope)) = (self.gateway.clone(), self.scope.clone()) else {
            return;
        };
        let request = gateway.read(&nexus_client::projects::setup(id));
        let project = id.to_string();
        let task = cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                if this.scope.as_deref() != Some(scope.as_str()) {
                    return;
                }
                this.store.parts.status_reads.remove(&project);
                let Ok(value) = answer else {
                    // A failed read keeps the last status: a check still running is read again at the next poll.
                    // Returning without the poll left the chip on Verifying until the app restarted.
                    this.schedule_poll(cx);
                    return;
                };
                let setup = parse_setup(&value);
                // An open Setup tab shows the same answer.
                if let Some(page) = this.store.parts.pages.get_mut(&project)
                    && let Some(read) = &mut page.setup.value
                {
                    read.setup = setup.clone();
                }
                this.keep_status(&project, setup, cx);
                this.schedule_poll(cx);
                cx.notify();
            });
        });
        self.store.parts.status_reads.insert(id.to_string(), task);
    }

    /// While a check runs, read its project's status again later: the Gateway reports a check only when it ends.
    fn schedule_poll(&mut self, cx: &mut Context<Self>) {
        if self.verifying().next().is_none() {
            self.store.parts.poll = None;
            return;
        }
        if self.store.parts.poll.is_some() {
            return;
        }
        self.store.parts.poll = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(nexus_desktop_services::wakeups::pace(VERIFY_POLL, cx))
                .await;
            let _ = this.update(cx, |this, cx| this.poll_now(cx));
        }));
    }

    /// The poll's turn: read each running check's status again. Each answer schedules the next turn.
    fn poll_now(&mut self, cx: &mut Context<Self>) {
        self.store.parts.poll = None;
        let running: Vec<String> = self.verifying().cloned().collect();
        for id in running {
            self.read_status(&id, cx);
        }
    }

    /// The setup status a write's answer gives (`POST .../setup/versions` and `.../check` answer the setup).
    pub(super) fn take_status(&mut self, id: &str, value: &Value, cx: &mut Context<Self>) {
        self.keep_status(id, parse_setup(value), cx);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl ProjectsMode {
    /// A chip's status without a read, for the view tests.
    pub fn set_setup_for_test(&mut self, id: &str, setup: Setup) {
        self.store.parts.statuses.insert(id.to_string(), setup);
    }

    /// Run the poll's turn now, as its timer does.
    pub fn poll_now_for_test(&mut self, cx: &mut Context<Self>) {
        self.poll_now(cx);
    }

    /// Whether a later poll turn is scheduled.
    pub fn polling_for_test(&self) -> bool {
        self.store.parts.poll.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::instructions_of;
    use serde_json::json;

    fn refused(status: u16) -> nexus_client::Error {
        nexus_client::Error::Core(Box::new(nexus_client::CoreError {
            status,
            code: None,
            message: "no".into(),
            interval: None,
            details: None,
        }))
    }

    #[test]
    fn a_gateway_without_project_instructions_is_not_a_failure() {
        assert_eq!(
            instructions_of(Ok(json!({ "text": "Use pnpm." }))).ok(),
            Some(Some("Use pnpm.".to_string()))
        );
        assert_eq!(instructions_of(Ok(json!({}))).ok(), Some(Some(String::new())));
        assert_eq!(instructions_of(Err(refused(404))).ok(), Some(None));
        assert_eq!(instructions_of(Err(refused(405))).ok(), Some(None));
        assert!(instructions_of(Err(refused(403))).is_err());
        assert!(instructions_of(Err(refused(500))).is_err());
    }
}
