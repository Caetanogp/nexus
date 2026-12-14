//! Delete a Gateway project (design `pag_xWzpED6ILZcB`). `DELETE /v1/projects/{id}` archives it for everyone, project
//! admins only, and nothing brings it back, so the window asks first. While the Gateway answers, the dialog shows
//! Deleting…; a refusal stays in the dialog with Try again. Once deleted, the project leaves the list at once, and
//! this computer's folders that were in it go back to "On this computer", tagged.
//!
//! A project can also leave the list from elsewhere: someone else deleted it, or the person left it. A read that no
//! longer lists it records it the same way, so its folders get the tag too, and the window says so once.

use std::rc::Rc;

use gpui_kit::{Context, SharedString, Task};
use serde_json::Value;

use super::gateway_projects::ProjectsGateway;
use super::project_store::{ProjectSummary, Role, offline};
use super::projects_mode::{ProjectsEvent, ProjectsMode};
use nexus_desktop_services::gateway_call::Verb;

/// A project that left the list while this window watched.
#[derive(Clone, Debug, PartialEq)]
pub struct Left {
    pub project: ProjectSummary,
    /// The person deleted it here. Else it left from elsewhere.
    pub by_me: bool,
}

/// Where a delete asked here stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Deleting {
    /// Sent; the Gateway hasn't answered.
    Sending,
    /// The Gateway refused, with why.
    Refused(SharedString),
}

/// The delete asked here, and the projects that left.
#[derive(Default)]
pub struct Gone {
    /// The delete in flight or refused, by project id, with its call.
    deleting: Option<(String, Deleting, Option<Task<()>>)>,
    /// Every project that left the list, newest last.
    left: Vec<Left>,
    /// The ones the window hasn't told the person about yet.
    fresh: Vec<Left>,
}

impl Gone {
    /// Project `project` left the list: `by_me` when the person deleted it here. Said once.
    pub(super) fn left(&mut self, project: ProjectSummary, by_me: bool) {
        if let Some(known) = self.left.iter_mut().find(|left| left.project.id == project.id) {
            // A read dropped it just before the person's own delete answered: it is theirs, and needs no other word.
            if by_me {
                known.by_me = true;
                self.fresh.retain(|left| left.project.id != project.id);
            }
            return;
        }
        let left = Left { project, by_me };
        if !by_me {
            self.fresh.push(left.clone());
        }
        self.left.push(left);
    }
}

/// Why the Gateway refused a delete, as one line for the dialog.
pub fn delete_error(error: &nexus_client::Error) -> String {
    match error {
        nexus_client::Error::Core(core) if core.status == 403 => "Only a project admin can delete it.".to_string(),
        error if offline(error) => "Nexus couldn't reach the Gateway.".to_string(),
        nexus_client::Error::Core(core) if !core.message.is_empty() => {
            let message = core.message.trim().trim_end_matches('.');
            let mut chars = message.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>() + ".")
                .unwrap_or_default()
        }
        _ => "The Gateway didn't delete it. Try again.".to_string(),
    }
}

/// Whether the Gateway's answer means the project is gone: deleted now, or already (404).
fn deleted(answer: &nexus_client::Result<Value>) -> bool {
    match answer {
        Ok(_) => true,
        Err(nexus_client::Error::Core(core)) => core.status == 404,
        Err(_) => false,
    }
}

impl ProjectsMode {
    /// Whether the person may delete listed project `id`: a project admin, online.
    pub fn can_delete(&self, id: &str) -> bool {
        !self.offline()
            && self
                .store
                .listed_project(id)
                .is_some_and(|project| project.role == Role::Admin)
    }

    /// Where the delete of project `id` stands, while one was asked.
    pub fn deleting(&self, id: &str) -> Option<&Deleting> {
        match &self.store.gone.deleting {
            Some((asked, state, _)) if asked == id => Some(state),
            _ => None,
        }
    }

    /// The dialog closed: a refused delete is forgotten. One in flight runs on, and its answer still counts.
    pub fn forget_delete(&mut self, id: &str) {
        if matches!(&self.store.gone.deleting, Some((asked, Deleting::Refused(_), _)) if asked == id) {
            self.store.gone.deleting = None;
        }
    }

    /// The projects that left the list while this window watched, newest last.
    pub fn left_projects(&self) -> &[Left] {
        &self.store.gone.left
    }

    /// The projects that left from elsewhere since the last call, for the window to say once.
    pub fn take_fresh_left(&mut self) -> Vec<Left> {
        std::mem::take(&mut self.store.gone.fresh)
    }

    /// Delete Gateway project `id` through `gateway`. One delete runs at a time; offline, or for a project the list
    /// doesn't hold, nothing is sent. On success the project leaves the list and [`ProjectsEvent::Deleted`] follows.
    pub fn delete(&mut self, id: &str, gateway: Option<Rc<dyn ProjectsGateway>>, cx: &mut Context<Self>) {
        if self.offline()
            || self.store.listed_project(id).is_none()
            || matches!(self.store.gone.deleting, Some((_, Deleting::Sending, _)))
        {
            return;
        }
        let Some(gateway) = gateway else {
            return;
        };
        let request = gateway.write_keyed(
            Verb::Delete,
            nexus_client::projects::one(id),
            None,
            super::project_create::new_key(),
        );
        let scope = self.scope.clone();
        let project = id.to_string();
        let task = cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                this.delete_answered(scope.as_deref(), &project, answer, cx)
            });
        });
        self.store.gone.deleting = Some((id.to_string(), Deleting::Sending, Some(task)));
        cx.notify();
    }

    pub(super) fn delete_answered(
        &mut self,
        scope: Option<&str>,
        id: &str,
        answer: nexus_client::Result<Value>,
        cx: &mut Context<Self>,
    ) {
        // An answer for an account or organization left meanwhile changes nothing here.
        if self.scope.as_deref() != scope {
            return;
        }
        if deleted(&answer) {
            self.store.gone.deleting = None;
            // A read may have dropped it already: it is still the person's delete.
            let project = self.store.remove_listed(id).or_else(|| {
                let gone = &self.store.gone.left;
                gone.iter()
                    .find(|left| left.project.id == id)
                    .map(|left| left.project.clone())
            });
            if let Some(project) = project {
                self.store.gone.left(project, true);
            }
            cx.emit(ProjectsEvent::Deleted(id.to_string()));
        } else if let Err(error) = &answer {
            self.store.gone.deleting = Some((id.to_string(), Deleting::Refused(delete_error(error).into()), None));
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "gateway_project_delete_tests.rs"]
mod tests;
