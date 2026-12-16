//! Cross-project subsessions: `start_session` with `project` starts a linked subsession in another project open on this
//! computer. The child keeps its parent (`parent_thread_id`), so results, waits, messages, stops, the halt cascade, the
//! loop guard and the depth bound work as for any child. It may start subsessions of its own; depth keeps counting from
//! the tree's root. It can't hand off yet.
//!
//! The target project must be trusted (`claude_trust`), and the person can turn cross-project starts off in Settings.
//! A local start uses the person's saved choice for the target project. The card asks when there is no saved choice.
//! A saved Here also shows the card, since continuing here keeps the session in the parent's project.
//! Each hop is checked again: a child in project B that names project C is checked against C. A child in B that
//! starts one in B is an ordinary child of its parent, with `cross_project` false.

use super::{OrchCode, OrchError, refuse};
use crate::Workbench;
use crate::event::{PermissionMode, Project, ThreadSummary};
use crate::project_lookup::{find_project, github_repo, in_sight, open_project, start_with};

/// Why a cross-project subsession can't hand off.
pub(crate) const NO_HANDOFF: &str =
    "This subsession runs in another project than its parent's, so it can't hand off its work.";

/// Why another project is refused while the person turned the feature off.
pub(super) const OFF: &str = "The person turned off \"Enable cross-project subsessions\", so this session starts subsessions only \
                   in its own project. The person can turn it on in Settings › This computer › Subsessions.";

/// Why a project nobody trusted is refused.
fn untrusted(project: &Project) -> String {
    format!(
        "A subsession needs trust to start in {name}. \
         To trust it, right-click the project in the Nexus sidebar and choose Trust project.",
        name = project.name
    )
}

/// A child that stays in the root's project uses the same rules as an ordinary subsession.
fn stays_in_root(caller_project: &str, project: &Project, root_project: &str) -> bool {
    caller_project == root_project && caller_project == project.id
}

/// Applies the project checks for both start and discovery, in refusal order.
pub(super) fn project_verdict(
    caller_project: &str,
    project: &Project,
    root_project: &str,
    cross_project: bool,
    trusted: bool,
) -> Result<(), OrchError> {
    if stays_in_root(caller_project, project, root_project) {
        return Ok(());
    }
    if !cross_project {
        return refuse(OrchCode::CrossProjectOff, OFF);
    }
    in_sight(project).map_err(|message| project_not_open(message, &[], ""))?;
    if !trusted {
        return refuse(OrchCode::ProjectUntrusted, untrusted(project));
    }
    Ok(())
}

/// Adds a discovery hint only to subsession refusals. The CLI shares the underlying lookup.
fn project_not_open(mut message: String, projects: &[Project], query: &str) -> OrchError {
    message.push_str(" Call list_projects to see the projects you can start in.");
    if !query.is_empty() {
        let query = query.to_lowercase();
        let mut matches: Vec<_> = projects
            .iter()
            .filter(|project| !project.archived)
            .filter(|project| {
                project.name.to_lowercase().contains(&query)
                    || project
                        .remotes
                        .iter()
                        .filter_map(|remote| github_repo(remote))
                        .any(|repo| repo.contains(&query))
            })
            .collect();
        matches.sort_by_key(|project| (&project.name, &project.path));
        let selectors: Vec<_> = matches
            .into_iter()
            .take(3)
            .map(|project| {
                let github = project.remotes.iter().find_map(|remote| github_repo(remote));
                start_with(projects, project, github.as_deref()).to_owned()
            })
            .collect();
        if !selectors.is_empty() {
            message.push_str(&format!(" Close matches: {}.", selectors.join(", ")));
        }
    }
    OrchError::new(OrchCode::ProjectNotOpen, message)
}

/// Where a child runs: its project, whether that is another than its parent's, and the mode the project's defaults
/// allow there (None: no default).
pub(crate) struct ChildProject {
    pub project: Project,
    pub cross: bool,
    pub mode: Option<PermissionMode>,
}

impl Workbench {
    /// The project a child of `parent` runs in: the one `asked` names, else the parent's. The parent's own project
    /// named is an ordinary child. Another project needs the feature on (`cross_project_off`), checked first so the
    /// refusal names no other project's folder; it must be open and in sight (`project_not_open`) and trusted
    /// (`project_untrusted`).
    ///
    /// `root_project` is the project of the tree's root. A parent outside it got there by a cross-project start, so a
    /// child in the parent's own project gets the same three checks: the person may have turned the setting off,
    /// archived the project or stopped trusting it since, and the child's worktree runs that project's setup script.
    pub(crate) fn child_project(
        &self,
        parent: &ThreadSummary,
        asked: Option<&str>,
        approved_project: Option<&str>,
        root_project: &str,
    ) -> Result<ChildProject, OrchError> {
        let own = self
            .store()
            .project(&parent.project_id)?
            .ok_or_else(|| "This session's project is no longer open.".to_string())?;
        let own = ChildProject {
            project: own,
            cross: false,
            mode: None,
        };
        let check = |project: &Project| self.check_hop(&parent.project_id, project, root_project);
        let stay = |own: ChildProject| {
            check(&own.project)?;
            Ok(own)
        };
        let project = if let Some(id) = approved_project {
            if id == parent.project_id {
                return stay(own);
            }
            if !self.config().cross_project_on {
                return refuse(OrchCode::CrossProjectOff, OFF);
            }
            // The approved ID can never fall back to another project's name.
            self.store().project(id)?.ok_or_else(|| {
                project_not_open("The project approved for this start is no longer open.".into(), &[], "")
            })?
        } else {
            let Some(asked) = asked.map(str::trim).filter(|asked| !asked.is_empty()) else {
                return stay(own);
            };
            if !self.config().cross_project_on {
                // Only the parent's own project is looked at.
                return match find_project(std::slice::from_ref(&own.project), asked) {
                    Ok(_) => stay(own),
                    Err(_) => refuse(OrchCode::CrossProjectOff, OFF),
                };
            }
            let projects = self.store().projects()?;
            open_project(&projects, asked)
                .map_err(|message| project_not_open(message, &projects, asked))?
                .clone()
        };
        if project.id == parent.project_id {
            return stay(own);
        }
        check(&project)?;
        let mode = self.project_defaults(&project.id)?.mode;
        Ok(ChildProject {
            project,
            cross: true,
            mode,
        })
    }

    /// Uses [`project_verdict`] to check starts outside the root's project.
    /// It refuses when the setting is off (`cross_project_off`) or the project is archived (`project_not_open`).
    /// Only after those checks pass does it read trust and refuse an untrusted project (`project_untrusted`).
    fn check_hop(&self, caller_project: &str, project: &Project, root_project: &str) -> Result<(), OrchError> {
        let cross_project = self.config().cross_project_on;
        project_verdict(caller_project, project, root_project, cross_project, true)?;
        if stays_in_root(caller_project, project, root_project) {
            return Ok(());
        }
        let trusted = self.store().claude_trust(&project.id)? == Some(true);
        project_verdict(caller_project, project, root_project, cross_project, trusted)
    }

    /// Why child `id` must not start in `project`: the project was removed from Nexus, or the child was archived (a
    /// removal archives its project's sessions). None when it may start. Its setup reads this before it makes a
    /// worktree, so a child admitted just before a removal never works out of sight.
    pub(crate) fn start_gone(&self, id: &str, project: &Project) -> crate::Result<Option<String>> {
        if self.store().project(&project.id)?.is_none() {
            return Ok(Some(format!(
                "The project {} was removed from Nexus, so this subsession did not start.",
                project.name
            )));
        }
        let archived = self.reader().thread(id)?.is_some_and(|record| record.summary.archived);
        Ok(archived.then(|| "This subsession was archived before it started.".to_string()))
    }

    /// Removes the project's row and archives its sessions under the trees' lock, which admits children: a start
    /// that names the project either ends before (its child is archived, then stopped by
    /// [`Workbench::stop_cross_project_children`]) or finds no project.
    pub(crate) fn remove_project_row(&self, project_id: &str) -> crate::Result<()> {
        let _admissions = self.trees();
        self.store().remove_project(project_id)
    }

    /// Stops each active subsession in this organization that a session in another project started in `project_id`,
    /// once the person removed that project. Its parent then gets a stopped result and waits no longer on a session out of sight.
    pub(crate) fn stop_cross_project_children(&self, project_id: &str) {
        let linked = match self.store().linked_threads() {
            Ok(linked) => linked,
            Err(error) => {
                eprintln!("nexus-workbench: {project_id}: {error}");
                return;
            }
        };
        let active = linked
            .into_iter()
            .filter(|record| record.summary.cross_project && record.summary.project_id == project_id)
            // Another organization's sessions are not this workbench's to stop.
            .filter(|record| self.in_scope(&record.scope))
            .filter(|record| self.active(record));
        for record in active {
            if let Err(error) = self.stop(&record.summary.id) {
                eprintln!("nexus-workbench: {}: {error}", record.summary.id);
            }
        }
    }
}

#[cfg(test)]
#[path = "cross_project_tests.rs"]
mod tests;
