//! Import local projects (`models/project_import.rs` holds the rules): the sheet's state and its run. The sheet is its
//! own view. Rows run one at a time, top down. A link only writes this computer's link (the person's pick,
//! `project_groups.rs`, sent to the workbench as a manual `project_links` row). A new project is a create, then its
//! repository, each with its own idempotency key; its folder is then linked the same way. A row that failed is tried
//! again alone, with its keys; one refused for its name is tried with the new name and a fresh key. Nothing local is
//! deleted.
//!
//! The sheet is offered once per organization and account while something here can join: a card under "On this
//! computer". Not now remembers that; the head's ⋯ menu opens it any time (`sidebar_groups.rs`).
//!
//! Local mode shows the same offer and sheet with Import off. Which project holds a repository needs the Gateway's
//! project list, so a repository the organization linked reads as a new project and links are not known. Its offer's
//! dismissal is kept apart from Gateway mode's (`ProjectsMode::offer_scope`), so the offer that can import shows once
//! projects are on. Nothing runs.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use serde_json::Value;

use super::new_project::{Load, failed};
use crate::models::gateway_projects::ProjectsGateway;
use crate::models::project_create::{
    LinkedRepo, Owner, Step, create_body, create_error, name_taken, new_key, parse_linked, step_call, step_error,
};
use crate::models::project_import::{Inputs, Outcome, Plan};
use crate::models::project_writes::StepState;
use crate::models::projects_mode::ProjectsMode;

/// Where the sheet is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Review,
    Running,
    Finished,
}

/// One row's run: its keys, the project made for it, and where it is.
#[derive(Clone, Debug)]
pub(super) struct RowRun {
    pub create_key: String,
    pub repo_key: String,
    pub project: Option<(String, String)>,
    pub state: StepState,
    /// The Gateway refused the name: a new one is asked for in the row.
    pub name_refused: bool,
}

impl RowRun {
    fn new() -> Self {
        Self {
            create_key: new_key(),
            repo_key: new_key(),
            project: None,
            state: StepState::Waiting,
            name_refused: false,
        }
    }
}

/// What the sheet asks of the window, which keeps this computer's groups.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ImportEvent {
    /// It closed.
    Closed,
    /// Import started: the offer has done its job for this account.
    Started,
    /// Local project `local` joins Gateway project `project`: this computer's link.
    Linked { local: String, project: String },
    /// The run is over: the links follow, and the list is read again.
    Finished,
}

pub(super) struct ImportSheet {
    pub scope: String,
    pub linked: Load<Vec<LinkedRepo>>,
    pub plan: Plan,
    /// The rows to import, by local id.
    pub checked: HashSet<String>,
    /// A row's picked project, when its repository is in several.
    pub picks: HashMap<String, String>,
    /// A new project's owner, by local id; Company unless set.
    pub owners: HashMap<String, Owner>,
    pub runs: HashMap<String, RowRun>,
    /// A refused name's field, by local id.
    pub names: HashMap<String, Entity<InputState>>,
    pub phase: Phase,
    /// When the sheet opened: its fade-in counts from here (`dialog_reveal`).
    pub opened: std::time::Instant,
    /// What the plan reads, taken when the sheet opened.
    inputs: Inputs,
    pub personal_org: bool,
    pub mode: Entity<ProjectsMode>,
    gateway: Option<Rc<dyn ProjectsGateway>>,
    restore: Option<FocusHandle>,
    task: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<ImportEvent> for ImportSheet {}

impl ImportSheet {
    /// The sheet for account `scope`, planned from `inputs`. It reads the organization's linked repositories first,
    /// unless the offer read them already.
    pub fn new(
        scope: String,
        inputs: Inputs,
        personal_org: bool,
        mode: Entity<ProjectsMode>,
        gateway: Option<Rc<dyn ProjectsGateway>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let known = mode.read(cx).linked_for_offer().flatten().cloned();
        let task = known.is_none().then(|| gateway.clone()).flatten().map(|gateway| {
            let request = gateway.read(nexus_client::projects::LINKED_REPOS);
            cx.spawn_in(window, async move |this, cx| {
                let answer = request.await;
                let _ = this.update_in(cx, |this, window, cx| this.linked_read(answer, window, cx));
            })
        });
        let mut sheet = Self {
            scope,
            linked: Load::Loading,
            plan: Plan::default(),
            checked: HashSet::new(),
            picks: HashMap::new(),
            owners: HashMap::new(),
            runs: HashMap::new(),
            names: HashMap::new(),
            phase: Phase::Review,
            opened: cx.background_executor().now(),
            inputs,
            personal_org,
            _subscription: cx.observe(&mode, |_, _, cx| cx.notify()),
            mode,
            gateway,
            restore: window.focused(cx),
            task,
        };
        if let Some(linked) = known {
            sheet.take_linked(linked, window, cx);
        }
        sheet
    }

    pub fn owner(&self, local: &str) -> Owner {
        self.owners.get(local).copied().unwrap_or(Owner::Company)
    }

    /// The organization's name as the person reads it.
    pub fn org(&self) -> &str {
        &self.inputs.org
    }

    /// Local mode: the sheet shows what could join, and Import is off.
    pub fn local(&self, cx: &App) -> bool {
        !self.mode.read(cx).mode().gateway()
    }

    /// A Link row's project: the pick, else its only choice. A repository in several projects has none until picked.
    pub fn pick(&self, local: &str) -> Option<String> {
        self.picks.get(local).cloned().or_else(|| {
            self.plan
                .rows
                .iter()
                .find(|row| row.local == local)
                .and_then(|row| row.outcome.default_pick().map(str::to_owned))
        })
    }

    /// How many checked Link rows wait for the person to pick a project: Import waits for them.
    pub fn unpicked(&self) -> usize {
        self.plan
            .rows
            .iter()
            .filter(|row| matches!(row.outcome, Outcome::Link { .. }) && self.checked.contains(&row.local))
            .filter(|row| self.pick(&row.local).is_none())
            .count()
    }

    pub fn failed(&self) -> usize {
        self.runs
            .values()
            .filter(|run| matches!(run.state, StepState::Failed(_)))
            .count()
    }

    fn linked_read(&mut self, answer: nexus_client::Result<Value>, window: &mut Window, cx: &mut Context<Self>) {
        self.task = None;
        if self.mode.read(cx).scope() != Some(self.scope.as_str()) {
            return;
        }
        match answer {
            Ok(value) => {
                let linked = parse_linked(&value);
                self.mode
                    .update(cx, |mode, _| mode.set_linked_for_offer(linked.clone()));
                self.take_linked(linked, window, cx);
            }
            Err(error) => self.linked = failed(error, "Couldn't read the organization's repositories."),
        }
        cx.notify();
    }

    /// The plan with the linked repositories: what moves starts checked.
    fn take_linked(&mut self, linked: Vec<LinkedRepo>, window: &mut Window, cx: &mut Context<Self>) {
        self.plan = self.inputs.plan(&linked);
        self.names = name_fields(&self.plan, window, cx);
        self.checked = self
            .plan
            .rows
            .iter()
            .filter(|row| row.outcome.moves())
            .map(|row| row.local.clone())
            .collect();
        self.linked = Load::Ready(linked);
    }

    /// Close, unless it runs.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase == Phase::Running {
            return;
        }
        if let Some(restore) = self.restore.take() {
            restore.focus(window, cx);
        }
        cx.emit(ImportEvent::Closed);
    }

    pub fn toggle_row(&mut self, local: &str, cx: &mut Context<Self>) {
        if self.phase == Phase::Review {
            let movable = self
                .plan
                .rows
                .iter()
                .any(|row| row.local == local && row.outcome.moves());
            if movable && !self.checked.remove(local) {
                self.checked.insert(local.to_string());
            }
        }
        cx.notify();
    }

    pub fn set_owner(&mut self, local: &str, owner: Owner, cx: &mut Context<Self>) {
        if self.phase == Phase::Review {
            self.owners.insert(local.to_string(), owner);
        }
        cx.notify();
    }

    /// A Link row's project: the next of its choices.
    pub fn cycle_pick(&mut self, local: &str, cx: &mut Context<Self>) {
        if self.phase != Phase::Review {
            return;
        }
        let Some(Outcome::Link { choices, .. }) = self
            .plan
            .rows
            .iter()
            .find(|row| row.local == local)
            .map(|row| row.outcome.clone())
        else {
            return;
        };
        // Nothing picked yet: the first choice.
        let now = self.pick(local);
        let next = match choices.iter().position(|(id, _)| Some(id) == now.as_ref()) {
            Some(at) => (at + 1) % choices.len(),
            None => 0,
        };
        if let Some((next, _)) = choices.get(next) {
            self.picks.insert(local.to_string(), next.clone());
        }
        cx.notify();
    }

    /// Import: each checked row, one at a time. Offline, or in Local mode, nothing is sent.
    pub fn run(&mut self, cx: &mut Context<Self>) {
        if self.local(cx) || self.mode.read(cx).offline() {
            return;
        }
        if self.phase == Phase::Running || self.checked.is_empty() {
            return;
        }
        if self.phase == Phase::Review && self.unpicked() > 0 {
            return;
        }
        if self.phase == Phase::Review {
            for local in &self.checked {
                self.runs.insert(local.clone(), RowRun::new());
            }
        }
        // Retry: only the failed rows, each with its keys; a refused name with the new one and a fresh create key.
        for run in self.runs.values_mut() {
            if matches!(run.state, StepState::Failed(_)) {
                run.state = StepState::Waiting;
                if run.name_refused {
                    run.create_key = new_key();
                    run.name_refused = false;
                }
            }
        }
        self.phase = Phase::Running;
        cx.emit(ImportEvent::Started);
        self.next_row(cx);
    }

    fn next_row(&mut self, cx: &mut Context<Self>) {
        let next = self
            .plan
            .rows
            .iter()
            .find(|row| {
                self.runs
                    .get(&row.local)
                    .is_some_and(|run| run.state == StepState::Waiting)
            })
            .cloned();
        let Some(row) = next else {
            self.phase = Phase::Finished;
            cx.emit(ImportEvent::Finished);
            cx.notify();
            return;
        };
        match &row.outcome {
            Outcome::Link { choices, .. } => {
                let pick = self.pick(&row.local);
                let name = choices
                    .iter()
                    .find(|(id, _)| Some(id) == pick.as_ref())
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default();
                let Some(run) = self.runs.get_mut(&row.local) else {
                    return;
                };
                if let Some(pick) = &pick {
                    run.project = Some((pick.clone(), name));
                    run.state = StepState::Done;
                    cx.emit(ImportEvent::Linked {
                        local: row.local.clone(),
                        project: pick.clone(),
                    });
                } else {
                    run.state = StepState::Failed("Its projects are gone. Close and open Import again.".into());
                }
                self.next_row(cx);
            }
            Outcome::New { repo } => {
                let Some(run) = self.runs.get(&row.local).cloned() else {
                    return;
                };
                let owner = self.owner(&row.local);
                let name = self
                    .names
                    .get(&row.local)
                    .map(|input| input.read(cx).value().trim().to_string())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| row.name.clone());
                let (step, key, project) = match &run.project {
                    None => (Step::Create, run.create_key.clone(), None),
                    Some((id, _)) => (Step::Repo(repo.clone()), run.repo_key.clone(), Some(id.clone())),
                };
                // Local mode never sends a project write: the Gateway has projects off.
                if self.local(cx) {
                    return;
                }
                let body = create_body(&name, owner, self.personal_org);
                let Some((verb, path, body)) = step_call(&step, project.as_deref(), Some(body)) else {
                    return;
                };
                let Some(gateway) = &self.gateway else {
                    return;
                };
                let request = gateway.write_keyed(verb, path, body, key);
                let local = row.local.clone();
                if let Some(run) = self.runs.get_mut(&local) {
                    run.state = StepState::Running;
                }
                self.task = Some(cx.spawn(async move |this, cx| {
                    let answer = request.await;
                    let _ = this.update(cx, |this, cx| this.step_answered(&local, &step, owner, answer, cx));
                }));
                cx.notify();
            }
            Outcome::Stay(_) => {
                self.runs.remove(&row.local);
                self.next_row(cx);
            }
        }
    }

    fn step_answered(
        &mut self,
        local: &str,
        step: &Step,
        owner: Owner,
        answer: nexus_client::Result<Value>,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        // An answer for an account or organization left meanwhile changes nothing here.
        if self.mode.read(cx).scope() != Some(self.scope.as_str()) {
            return;
        }
        let org = self.inputs.org.clone();
        let Some(run) = self.runs.get_mut(local) else {
            return;
        };
        let mut made = None;
        let mut link = None;
        match (answer, step) {
            (Ok(value), Step::Create) => match crate::models::project_store::parse_project(&value) {
                Ok(project) => {
                    run.project = Some((project.id.clone(), project.name.clone()));
                    run.state = StepState::Waiting;
                    made = Some(project);
                }
                Err(_) => run.state = StepState::Failed("The Gateway answered something else. Try again.".into()),
            },
            (Ok(_), _) => {
                run.state = StepState::Done;
                link = run.project.clone().map(|(id, _)| id);
            }
            (Err(error), Step::Create) => {
                run.name_refused = name_taken(&error, &org).is_some();
                run.state = StepState::Failed(create_error(&error, owner, &org));
            }
            (Err(error), step) => run.state = StepState::Failed(step_error(&error, step, &org)),
        }
        if let Some(project) = made {
            self.mode.update(cx, |mode, cx| mode.add_made(project, cx));
        }
        // The folder joins its new project: this computer's link.
        if let Some(project) = link {
            cx.emit(ImportEvent::Linked {
                local: local.to_string(),
                project,
            });
        }
        self.next_row(cx);
    }
}

/// Each new project's name field, holding its folder's name: it shows when the Gateway refuses that name.
fn name_fields(plan: &Plan, window: &mut Window, cx: &mut Context<ImportSheet>) -> HashMap<String, Entity<InputState>> {
    plan.rows
        .iter()
        .filter(|row| matches!(row.outcome, Outcome::New { .. }))
        .map(|row| {
            let name = row.name.clone();
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx);
                state.set_value(name, window, cx);
                state
            });
            (row.local.clone(), input)
        })
        .collect()
}
