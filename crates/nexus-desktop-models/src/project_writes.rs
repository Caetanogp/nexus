//! New project's writes, held by the projects model (`project_create.rs` holds the rules): create, then each
//! repository, then each member, one call at a time, each with its own idempotency key. A step that fails after the
//! project exists leaves it made, with what is missing: Retry sends only those steps, with their first keys. Nothing is
//! queued offline. Another account or organization replaces all of it (`ProjectStore::forget`), so an answer for the
//! old one changes nothing. The list is read again after.
//!
//! Also here: the import offer's read of the organization's linked repositories, the group just made or imported, and
//! the line that says where Import went. The dialog and the sheet are the window's (`workspace/new_project.rs`,
//! `workspace/project_import_run.rs`).

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Task};
use serde_json::Value;

use super::gateway_projects::ProjectsGateway;
use super::project_create::{
    Draft, LinkedRepo, Step, create_body, create_error, name_taken, new_key, parse_linked, step_call, step_error,
    step_label, steps,
};
use super::project_store::{ProjectSummary, parse_project};
use super::projects_mode::{ProjectsEvent, ProjectsMode};

/// How long the line saying where Import went stays after Not now.
pub const IMPORT_HINT: Duration = Duration::from_secs(6);

/// What sets Local mode's offer dismissal apart from Gateway mode's, after the account's scope.
pub const LOCAL_OFFER: &str = "|local";

/// Where one step is.
#[derive(Clone, Debug, PartialEq)]
pub enum StepState {
    Waiting,
    Running,
    Done,
    Failed(String),
}

/// One call of an operation, with the key it keeps across tries.
#[derive(Clone, Debug)]
pub struct Write {
    pub step: Step,
    pub key: String,
    pub state: StepState,
}

impl Write {
    pub fn new(step: Step) -> Self {
        Self {
            step,
            key: new_key(),
            state: StepState::Waiting,
        }
    }
}

/// Who sends a save's steps, and the organization's name for its refusals.
#[derive(Clone)]
struct Sender {
    gateway: Rc<dyn ProjectsGateway>,
    org: String,
}

impl Sender {
    fn send(
        &self,
        write: &Write,
        project: Option<&str>,
        create: Option<Value>,
    ) -> Option<nexus_desktop_services::gateway_call::DetailedRequest> {
        let (verb, path, body) = step_call(&write.step, project, create)?;
        Some(self.gateway.write_keyed(verb, path, body, write.key.clone()))
    }
}

/// A New project being saved, for the account and organization it was started in.
pub struct Creating {
    pub draft: Draft,
    pub personal_org: bool,
    pub writes: Vec<Write>,
    /// The project, once the Gateway made it.
    pub project: Option<ProjectSummary>,
    /// Why it was not made: the first step failed. The flag is set when the name was the reason.
    pub refused: Option<(String, bool)>,
    sender: Sender,
    task: Option<Task<()>>,
}

impl Creating {
    pub fn busy(&self) -> bool {
        self.writes.iter().any(|write| write.state == StepState::Running)
            || (self.refused.is_none() && self.writes.iter().any(|write| write.state == StepState::Waiting))
    }

    /// The steps that did not save after the project was made.
    pub fn missing(&self) -> Vec<&Write> {
        self.writes
            .iter()
            .filter(|write| matches!(write.state, StepState::Failed(_)) && write.step != Step::Create)
            .collect()
    }

    /// What is running now, for the footer: "Adding repositories, 2 of 2".
    pub fn progress(&self) -> Option<String> {
        let running = self.writes.iter().position(|write| write.state == StepState::Running)?;
        let kind = |step: &Step| std::mem::discriminant(step);
        let of_kind: Vec<usize> = (0..self.writes.len())
            .filter(|at| kind(&self.writes[*at].step) == kind(&self.writes[running].step))
            .collect();
        let place = of_kind.iter().position(|at| *at == running).unwrap_or(0) + 1;
        Some(match &self.writes[running].step {
            Step::Create => "Making the project".into(),
            Step::Repo(_) => format!("Adding repositories, {place} of {}", of_kind.len()),
            Step::Member(_) => format!("Adding people and teams, {place} of {}", of_kind.len()),
        })
    }
}

/// A made project's steps that did not save, kept until Retry finishes them (the group's line).
struct Gap {
    writes: Vec<Write>,
    sender: Option<Sender>,
    task: Option<Task<()>>,
}

/// The project store's writes and what they show.
#[derive(Default)]
pub struct Writes {
    creating: Option<Creating>,
    gaps: HashMap<String, Gap>,
    /// The organization's linked repositories, read once per account for the import offer: None not asked, Some(None)
    /// reading.
    linked: Option<Option<Vec<LinkedRepo>>>,
    linked_task: Option<Task<()>>,
    /// The Gateway group just made or imported (`gw:<id>`), picked in the sidebar until the next click there.
    made: Option<String>,
    /// Until when the line saying where Import went shows, after Not now.
    hint_until: Option<Instant>,
    hint_task: Option<Task<()>>,
}

impl ProjectsMode {
    pub fn creating(&self) -> Option<&Creating> {
        self.store.ops.creating.as_ref()
    }

    /// The dialog's fields stay as they are while the save runs and once the project is made.
    pub fn create_locked(&self) -> bool {
        self.creating()
            .is_some_and(|creating| creating.busy() || creating.project.is_some())
    }

    /// Forget a save that is not running: a new dialog, or one closed. False while it runs.
    pub fn drop_create(&mut self) -> bool {
        if self.creating().is_some_and(Creating::busy) {
            return false;
        }
        self.store.ops.creating = None;
        true
    }

    /// A new name, or the other owner: a refusal of the last try goes, as nothing was made.
    pub fn drop_refused_create(&mut self) {
        if self
            .creating()
            .is_some_and(|creating| creating.refused.is_some() && creating.project.is_none())
        {
            self.store.ops.creating = None;
        }
    }

    /// Save `draft` as a new Gateway project through `gateway`. `org` is the organization's name, for the refusals.
    /// Offline, or with a save already running, nothing is sent.
    pub fn start_create(
        &mut self,
        draft: Draft,
        personal_org: bool,
        org: String,
        gateway: Option<Rc<dyn ProjectsGateway>>,
        cx: &mut Context<Self>,
    ) {
        if !self.mode.gateway() || self.offline() || self.creating().is_some_and(Creating::busy) || self.scope.is_none()
        {
            return;
        }
        let Some(gateway) = gateway else {
            return;
        };
        let writes = steps(&draft, personal_org).into_iter().map(Write::new).collect();
        self.store.ops.creating = Some(Creating {
            draft,
            personal_org,
            writes,
            project: None,
            refused: None,
            sender: Sender { gateway, org },
            task: None,
        });
        self.next_create_step(cx);
    }

    /// Send the next waiting step; with none left, the save is over. Local mode never sends a project write.
    fn next_create_step(&mut self, cx: &mut Context<Self>) {
        if !self.mode.gateway() {
            return;
        }
        let Some(creating) = &mut self.store.ops.creating else {
            return;
        };
        let Some(at) = creating
            .writes
            .iter()
            .position(|write| write.state == StepState::Waiting)
        else {
            self.create_finished(cx);
            return;
        };
        let project = creating.project.as_ref().map(|project| project.id.clone());
        let body = create_body(&creating.draft.name, creating.draft.owner, creating.personal_org);
        let Some(request) = creating
            .sender
            .send(&creating.writes[at], project.as_deref(), Some(body))
        else {
            return;
        };
        creating.writes[at].state = StepState::Running;
        let scope = self.scope.clone();
        creating.task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.create_step_answered(scope.as_deref(), at, answer, cx)
            });
        }));
        cx.notify();
    }

    fn create_step_answered(
        &mut self,
        scope: Option<&str>,
        at: usize,
        answer: nexus_client::Result<Value>,
        cx: &mut Context<Self>,
    ) {
        // An answer for an account or organization left meanwhile changes nothing here.
        if self.scope.as_deref() != scope {
            return;
        }
        let Some(creating) = self.store.ops.creating.as_mut() else {
            return;
        };
        let org = creating.sender.org.clone();
        let Some(write) = creating.writes.get_mut(at) else {
            return;
        };
        match (answer, &write.step) {
            (Ok(value), Step::Create) => {
                write.state = StepState::Done;
                creating.project = parse_project(&value).ok();
                if creating.project.is_none() {
                    // A made project the desktop can't read: stop, and let the list's next read show it.
                    creating.refused = Some(("The Gateway answered something else. Try again.".into(), false));
                }
            }
            (Ok(_), _) => write.state = StepState::Done,
            (Err(error), Step::Create) => {
                let name = name_taken(&error, &org).is_some();
                creating.refused = Some((create_error(&error, creating.draft.owner, &org), name));
                write.state = StepState::Waiting;
            }
            (Err(error), step) => {
                let why = step_error(&error, step, &org);
                write.state = StepState::Failed(why);
            }
        }
        creating.task = None;
        if creating.refused.is_some() {
            cx.notify();
            return;
        }
        self.next_create_step(cx);
    }

    /// The save is over: the project shows in the list at once, with its missing steps kept on its group, and the
    /// list is read again. With nothing missing the save is done (`ProjectsEvent::Made`); with a step missing it stays
    /// for the dialog to say what.
    fn create_finished(&mut self, cx: &mut Context<Self>) {
        let Some(creating) = &self.store.ops.creating else {
            return;
        };
        let Some(project) = creating.project.clone() else {
            return;
        };
        let missing: Vec<Write> = creating.missing().into_iter().cloned().collect();
        let complete = missing.is_empty();
        if complete {
            self.store.ops.gaps.remove(&project.id);
            self.store.ops.creating = None;
        } else {
            let sender = Some(creating.sender.clone());
            let gap = Gap {
                writes: missing,
                sender,
                task: None,
            };
            self.store.ops.gaps.insert(project.id.clone(), gap);
        }
        let id = project.id.clone();
        self.store.add_made(project);
        let gateway = self.gateway.clone();
        self.refresh(gateway, cx);
        if complete {
            cx.emit(ProjectsEvent::Made(id));
        }
        cx.notify();
    }

    /// Retry the dialog's missing steps: only those, each with its first key.
    pub fn retry_create(&mut self, cx: &mut Context<Self>) {
        if self.offline() {
            return;
        }
        let Some(creating) = self.store.ops.creating.as_mut() else {
            return;
        };
        if creating.project.is_none() || creating.busy() {
            return;
        }
        for write in &mut creating.writes {
            if matches!(write.state, StepState::Failed(_)) {
                write.state = StepState::Waiting;
            }
        }
        self.next_create_step(cx);
    }

    /// Retry a made project's missing steps from its group's line, one at a time, each with its first key, through
    /// `gateway` (the save's own, when the window has none to give).
    pub fn retry_gap(
        &mut self,
        id: &str,
        org: String,
        gateway: Option<Rc<dyn ProjectsGateway>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(gap) = self.store.ops.gaps.get_mut(id)
            && let Some(gateway) = gateway
        {
            gap.sender = Some(Sender { gateway, org });
        }
        self.next_gap_step(id, cx);
    }

    fn next_gap_step(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.mode.gateway() || self.offline() {
            return;
        }
        let scope = self.scope.clone();
        let Some(gap) = self.store.ops.gaps.get_mut(id) else {
            return;
        };
        if gap.task.is_some() {
            return;
        }
        let Some(at) = gap
            .writes
            .iter()
            .position(|write| matches!(write.state, StepState::Failed(_) | StepState::Waiting))
        else {
            self.store.ops.gaps.remove(id);
            cx.notify();
            return;
        };
        let Some(request) = gap
            .sender
            .as_ref()
            .and_then(|sender| sender.send(&gap.writes[at], Some(id), None))
        else {
            return;
        };
        gap.writes[at].state = StepState::Running;
        let project = id.to_string();
        gap.task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.gap_step_answered(scope.as_deref(), &project, at, answer, cx)
            });
        }));
        cx.notify();
    }

    fn gap_step_answered(
        &mut self,
        scope: Option<&str>,
        id: &str,
        at: usize,
        answer: nexus_client::Result<Value>,
        cx: &mut Context<Self>,
    ) {
        if self.scope.as_deref() != scope {
            return;
        }
        let Some(gap) = self.store.ops.gaps.get_mut(id) else {
            return;
        };
        gap.task = None;
        let org = gap.sender.as_ref().map(|sender| sender.org.clone()).unwrap_or_default();
        let Some(write) = gap.writes.get_mut(at) else {
            return;
        };
        match answer {
            Ok(_) => write.state = StepState::Done,
            Err(error) => {
                write.state = StepState::Failed(step_error(&error, &write.step, &org));
                // One failure ends this Retry: the line says what is still missing.
                gap.writes.retain(|write| write.state != StepState::Done);
                cx.notify();
                return;
            }
        }
        gap.writes.retain(|write| write.state != StepState::Done);
        if gap.writes.is_empty() {
            self.store.ops.gaps.remove(id);
            let gateway = self.gateway.clone();
            self.refresh(gateway, cx);
            cx.notify();
            return;
        }
        for write in &mut gap.writes {
            if matches!(write.state, StepState::Failed(_)) {
                write.state = StepState::Waiting;
            }
        }
        self.next_gap_step(id, cx);
    }

    /// The line under a made project's group: what did not save, and whether Retry runs.
    pub fn gap_line(&self, id: &str) -> Option<(String, bool)> {
        let gap = self.store.ops.gaps.get(id)?;
        let names: Vec<String> = gap.writes.iter().map(|write| step_label(&write.step)).collect();
        let text = match names.as_slice() {
            [] => return None,
            [one] => format!("{one} wasn't added."),
            more => format!("{} weren't added.", more.join(", ")),
        };
        Some((text, gap.task.is_some()))
    }

    /// A project the Gateway just made (Import): it shows at once, before the list is read again.
    pub fn add_made(&mut self, project: ProjectSummary, cx: &mut Context<Self>) {
        self.store.add_made(project);
        cx.notify();
    }

    /// Where the import offer's dismissal is kept: the account's scope in Gateway mode, and apart from it in Local mode
    /// ([`LOCAL_OFFER`]), so the offer that can import shows once projects are on.
    pub fn offer_scope(&self) -> Option<String> {
        let scope = self.scope.as_deref()?;
        Some(if self.mode.gateway() {
            scope.to_string()
        } else {
            format!("{scope}{LOCAL_OFFER}")
        })
    }

    /// The organization's linked repositories for the import offer: None not asked, Some(None) reading.
    pub fn linked_for_offer(&self) -> Option<Option<&Vec<LinkedRepo>>> {
        self.store.ops.linked.as_ref().map(Option::as_ref)
    }

    /// Keep the linked repositories another read got (Import's sheet).
    pub fn set_linked_for_offer(&mut self, linked: Vec<LinkedRepo>) {
        self.store.ops.linked = Some(Some(linked));
    }

    /// Read the organization's linked repositories for the offer through `gateway`, once per account. A failed read
    /// offers nothing this time; the next list read asks again.
    pub fn read_linked_for_offer(&mut self, gateway: Option<Rc<dyn ProjectsGateway>>, cx: &mut Context<Self>) {
        let Some(gateway) = gateway.filter(|_| self.store.ops.linked.is_none()) else {
            return;
        };
        let request = gateway.read(nexus_client::projects::LINKED_REPOS);
        self.store.ops.linked = Some(None);
        let scope = self.scope.clone();
        self.store.ops.linked_task = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                if this.scope != scope {
                    return;
                }
                this.store.ops.linked = answer.ok().map(|value| Some(parse_linked(&value)));
                cx.notify();
            });
        }));
    }

    /// The Gateway group just made or imported (`gw:<id>`), picked in the sidebar.
    pub fn made(&self) -> Option<&str> {
        self.store.ops.made.as_deref()
    }

    /// Pick `lead` as the group just made, or none.
    pub fn set_made(&mut self, lead: Option<String>) {
        self.store.ops.made = lead;
    }

    /// Whether the line saying where Import went shows.
    pub fn import_hint(&self) -> bool {
        self.store.ops.hint_until.is_some_and(|until| Instant::now() < until)
    }

    /// Not now: the line saying where Import went shows for a few seconds.
    pub fn show_import_hint(&mut self, cx: &mut Context<Self>) {
        self.store.ops.hint_until = Some(Instant::now() + IMPORT_HINT);
        let timer = cx.background_executor().timer(IMPORT_HINT);
        self.store.ops.hint_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.store.ops.hint_until = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_create::{LinkedRepo, Owner};

    #[test]
    fn progress_names_the_running_step_and_its_place() {
        let repo = |n: u32| {
            Step::Repo(LinkedRepo {
                key: format!("github:{n}"),
                full_name: format!("acme/r{n}"),
                private: false,
            })
        };
        let mut writes: Vec<Write> = [Step::Create, repo(1), repo(2)].into_iter().map(Write::new).collect();
        writes[0].state = StepState::Done;
        writes[1].state = StepState::Done;
        writes[2].state = StepState::Running;
        let draft = Draft {
            name: "x".into(),
            owner: Owner::Company,
            repos: Vec::new(),
            members: Vec::new(),
        };
        let creating = Creating {
            draft,
            personal_org: false,
            writes,
            project: None,
            refused: None,
            sender: Sender {
                gateway: Rc::new(NoGateway),
                org: "Acme".into(),
            },
            task: None,
        };
        assert_eq!(creating.progress().as_deref(), Some("Adding repositories, 2 of 2"));
        assert!(creating.busy());
    }

    struct NoGateway;

    impl ProjectsGateway for NoGateway {
        fn list(&self) -> nexus_desktop_services::gateway_call::DetailedRequest {
            unreachable!()
        }
        fn rename(&self, _: &str, _: &str) -> nexus_desktop_services::gateway_call::DetailedRequest {
            unreachable!()
        }
        fn saved_list(&self) -> Option<(Value, i64)> {
            None
        }
        fn read(&self, _: &str) -> nexus_desktop_services::gateway_call::DetailedRequest {
            unreachable!()
        }
        fn write_keyed(
            &self,
            _: nexus_desktop_services::gateway_call::Verb,
            _: String,
            _: Option<Value>,
            _: String,
        ) -> nexus_desktop_services::gateway_call::DetailedRequest {
            unreachable!()
        }
        fn write_matched(
            &self,
            _: nexus_desktop_services::gateway_call::Verb,
            _: String,
            _: Option<Value>,
            _: String,
            _: String,
        ) -> nexus_desktop_services::gateway_call::DetailedRequest {
            unreachable!()
        }
    }
}
