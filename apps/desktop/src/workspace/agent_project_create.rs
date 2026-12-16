//! `project.create` for an agent (`WindowCommand::CreateProject`): the window opens New project (`new_project.rs`),
//! fills in the name, the owner and the repositories, and presses Create, as the person would. The person sees the
//! project being made, and the save, its refusals and Local mode's clones are the dialog's own. The answer waits until
//! the project is made: `windows/agent.rs` hands the window a [`Reply`] instead of answering at once.
//!
//! Setup is optional: a made project is ready, so nothing opens Setup after it.
//!
//! - Gateway mode: answered on `ProjectsEvent::Made` with the project's id. A refusal (the name is taken, offline)
//!   closes the dialog and answers why; a project made with a step missing answers with what is missing, and the
//!   dialog stays open on its Retry.
//! - Local mode: "Make it on this computer", into the folder named for the project; answered with the folder once the
//!   window added it. A clone that fails answers which, and the dialog stays open on its Retry.
//!
//! The window opens the dialog and follows it (`Workspace::agent_create_project`, `sidebar_groups.rs`); the steps are
//! [`AgentCreate`]'s.

use gpui_kit::*;
use nexus_workbench::linked::{OrchCode, OrchError};
use serde_json::{Value, json};

use super::new_project::{Load, NewProjectDialog};
use crate::models::local_clone::CloneState;
use crate::models::project_create::{Owner, step_label};
use crate::models::projects_mode::ProjectsMode;

/// What the window answers the agent.
pub(crate) type Answer = Result<Value, OrchError>;

/// Where the window sends its answer, once.
pub(crate) type Reply = Box<dyn FnOnce(Answer)>;

/// An agent's create, while it runs.
pub(super) struct AgentCreate {
    dialog: WeakEntity<NewProjectDialog>,
    mode: Entity<ProjectsMode>,
    name: String,
    /// The repositories asked for, as `owner/name`.
    repos: Vec<String>,
    /// Create, or Make it on this computer, was pressed.
    pressed: bool,
    reply: Reply,
    _subscriptions: Vec<Subscription>,
}

fn failed(message: impl Into<String>) -> OrchError {
    OrchError::new(OrchCode::Failed, message)
}

fn bad(message: impl Into<String>) -> OrchError {
    OrchError::new(OrchCode::BadInput, message)
}

/// Why the window can't take an agent's create now, before New project opens: it is open already (the person's, or
/// another agent's), the Gateway is out of reach, or repositories were asked for with nothing to read them through.
pub(super) fn refusal(busy: bool, offline: bool, repos_unreadable: bool) -> Option<OrchError> {
    if busy {
        return Some(failed(
            "New project is already open in the Nexus window. Ask the person to finish or close it.",
        ));
    }
    if offline {
        return Some(failed("Nexus is offline. New projects wait until it reconnects."));
    }
    repos_unreadable.then(|| failed("Nexus can't read the organization's repositories here. Create it without repos."))
}

impl AgentCreate {
    /// Follow `dialog`, just opened for the agent: its name and owner are filled in at once; the repositories once
    /// listed ([`AgentCreate::step`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        dialog: &Entity<NewProjectDialog>,
        name: String,
        repos: Vec<String>,
        personal: bool,
        reply: Reply,
        subscriptions: Vec<Subscription>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let mode = dialog.update(cx, |dialog, cx| {
            dialog
                .name
                .update(cx, |state, cx| state.set_value(name.clone(), window, cx));
            dialog.set_owner(if personal { Owner::Personal } else { Owner::Company }, cx);
            dialog.mode.clone()
        });
        Self {
            dialog: dialog.downgrade(),
            mode,
            name,
            repos,
            pressed: false,
            reply,
            _subscriptions: subscriptions,
        }
    }

    /// Send the answer and stop following the dialog.
    pub(super) fn answer(self, answer: Answer) {
        (self.reply)(answer);
    }

    /// The answer for a made project: `extra`, with its name and repositories.
    fn made_answer(&self, mut extra: Value) -> Answer {
        extra["name"] = json!(self.name);
        extra["repos"] = json!(self.repos);
        Ok(extra)
    }

    /// Gateway project `id` was made whole (`ProjectsEvent::Made`): the answer, once Create was pressed.
    pub(super) fn made(&self, id: &str) -> Option<Answer> {
        self.pressed.then(|| self.made_answer(json!({ "project_id": id })))
    }

    /// Move on: pick the repositories once listed, press Create, then watch how it ends. `open` is whether the window
    /// still shows the dialog. Some: the call is over, with this answer.
    pub(super) fn step(&mut self, open: bool, window: &mut Window, cx: &mut App) -> Option<Answer> {
        let Some(dialog) = self.dialog.upgrade().filter(|_| open) else {
            return Some(self.gone(cx));
        };
        if self.pressed {
            return self.watch(&dialog, window, cx);
        }
        if let Err(error) = self.pick_repos(&dialog, cx)? {
            return Some(Err(self.refuse(&dialog, error, window, cx)));
        }
        self.pressed = true;
        let local = dialog.read(cx).local(cx);
        if local {
            if !dialog.read(cx).can_make_here(cx) {
                let error = failed("Nexus can't make the project's folder on this computer.");
                return Some(Err(self.refuse(&dialog, error, window, cx)));
            }
            dialog.update(cx, |dialog, cx| dialog.make_here(cx));
        } else {
            if let Some(why) = dialog.read(cx).blocked(cx) {
                let why = if why.is_empty() {
                    "New project can't create it now."
                } else {
                    why
                };
                return Some(Err(self.refuse(&dialog, failed(why), window, cx)));
            }
            dialog.update(cx, |dialog, cx| dialog.submit(window, cx));
        }
        self.watch(&dialog, window, cx)
    }

    /// Pick each repository asked for in the dialog. None while the list is read; Some(Err) for one that can't be
    /// picked.
    fn pick_repos(&self, dialog: &Entity<NewProjectDialog>, cx: &mut App) -> Option<Result<(), OrchError>> {
        if self.repos.is_empty() {
            return Some(Ok(()));
        }
        let linked = match &dialog.read(cx).linked {
            Load::Loading => return None,
            Load::Failed(why) => {
                return Some(Err(failed(format!(
                    "The organization's repositories didn't read: {why}"
                ))));
            }
            Load::Ready(linked) => linked.clone(),
        };
        for asked in &self.repos {
            let Some(repo) = linked.iter().find(|repo| repo.full_name.eq_ignore_ascii_case(asked)) else {
                let names: Vec<&str> = linked.iter().map(|repo| repo.full_name.as_str()).collect();
                return Some(Err(bad(if names.is_empty() {
                    format!("{asked} is not linked to the organization, which links no repositories yet.")
                } else {
                    format!(
                        "{asked} is not linked to the organization. Linked: {}.",
                        names.join(", ")
                    )
                })));
            };
            dialog.update(cx, |dialog, cx| {
                if !dialog.picked_repo(&repo.key) {
                    dialog.toggle_repo(repo.clone(), cx);
                }
            });
            if !dialog.read(cx).picked_repo(&repo.key) {
                return Some(Err(failed(format!("The person's GitHub sign-in can't read {asked}."))));
            }
        }
        Some(Ok(()))
    }

    /// Refuse before anything was made: the dialog closes, as nothing in it is the person's.
    fn refuse(
        &self,
        dialog: &Entity<NewProjectDialog>,
        error: OrchError,
        window: &mut Window,
        cx: &mut App,
    ) -> OrchError {
        dialog.update(cx, |dialog, cx| dialog.close(window, cx));
        error
    }

    /// After Create: a refusal, a project made with a step missing, or a clone that failed ends the call here. A
    /// project made whole ends it on `ProjectsEvent::Made`, and a folder added when the dialog goes.
    fn watch(&self, dialog: &Entity<NewProjectDialog>, window: &mut Window, cx: &mut App) -> Option<Answer> {
        match ending(dialog.read(cx), cx)? {
            // Nothing was made: the dialog closes, as on any refusal before Create.
            Ending::Refused(error) => Some(Err(self.refuse(dialog, error, window, cx))),
            // Something was made, or cloned: the dialog stays on its Retry.
            Ending::Stuck(error) => Some(Err(error)),
            Ending::Partial(result) => Some(self.made_answer(result)),
        }
    }

    /// The dialog went. In Local mode after Make it on this computer, the folder is the project; otherwise the person
    /// closed it before the project was made. (A Gateway project made whole answered on `ProjectsEvent::Made` first.)
    fn gone(&self, cx: &App) -> Answer {
        if self.pressed && !self.mode.read(cx).mode().gateway() {
            let folder = super::new_project::default_project_folder(&self.name)
                .map(|folder| folder.to_string_lossy().into_owned());
            return self.made_answer(json!({ "folder": folder }));
        }
        Err(failed("New project was closed before the project was made."))
    }
}

/// How an agent's create ended after Create, when it ended other than made whole.
enum Ending {
    /// Nothing was made.
    Refused(OrchError),
    /// Local mode: the folder could not be made, or a clone failed. The dialog stays on Retry.
    Stuck(OrchError),
    /// Gateway mode: the project was made with a step missing (`{"project_id", "missing"}`).
    Partial(Value),
}

/// What `dialog` and the projects model say of the agent's create after Create; None while it runs, or once made whole
/// (`ProjectsEvent::Made` answers that).
fn ending(dialog: &NewProjectDialog, cx: &App) -> Option<Ending> {
    if let Some(why) = &dialog.folder_error {
        return Some(Ending::Stuck(failed(why.to_string())));
    }
    if let Some(clones) = dialog
        .clones
        .as_ref()
        .filter(|clones| !clones.busy() && !clones.all_done())
    {
        let failed_repos: Vec<String> = clones
            .repos
            .iter()
            .filter_map(|repo| match &repo.state {
                CloneState::Failed(why) => Some(format!("{} ({why})", repo.full_name)),
                _ => None,
            })
            .collect();
        return Some(Ending::Stuck(failed(format!(
            "These repositories didn't clone: {}. New project is open on Retry.",
            failed_repos.join(", ")
        ))));
    }
    let mode = dialog.mode.read(cx);
    let creating = mode.creating().filter(|creating| !creating.busy())?;
    if let Some((why, _)) = creating.refused.as_ref().filter(|_| creating.project.is_none()) {
        return Some(Ending::Refused(failed(why.clone())));
    }
    let project = creating.project.as_ref()?;
    let missing: Vec<String> = creating.missing().iter().map(|write| step_label(&write.step)).collect();
    (!missing.is_empty()).then(|| Ending::Partial(json!({"project_id": project.id, "missing": missing})))
}
