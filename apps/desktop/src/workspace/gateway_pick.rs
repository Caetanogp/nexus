//! The sidebar's Gateway projects in New session's project menu: each is a row, with a copy on this computer or not. A
//! pick opens the copy here, else one on a server that answers, else the project on Cloud, and a project with no copy
//! here says so before the pick.

use gpui_kit::App;
use nexus_desktop_new_session::place::RunPlace;
use nexus_desktop_ui::i18n::tr;
use nexus_remote::machine::Status;

use super::Workspace;
use super::gateway_groups::GatewayGroups;
use super::repo_groups::{RepoGroup, repo_key};
use super::run_place::on_cloud_machine;
use crate::code::CodeProject;

/// Where a pick of the project opens.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Opens {
    /// This copy, on this computer or a server.
    Copy { project: String, place: RunPlace },
    /// A cloud machine of its own.
    Cloud,
    /// Nowhere yet: no copy and no repository. Its set-up dialog opens.
    SetUp,
}

/// A Gateway project's row.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GatewayPick {
    pub id: String,
    pub name: String,
    /// Its repositories' paths, which the search finds it by too.
    pub repos: Vec<String>,
    pub copy_here: bool,
    pub opens: Opens,
}

impl GatewayPick {
    /// "15 repositories".
    pub fn repositories(&self) -> Option<String> {
        match self.repos.len() {
            0 => None,
            1 => Some(tr("1 repository").to_string()),
            count => Some(tr("{count} repositories").replace("{count}", &count.to_string())),
        }
    }

    /// The place a project with no copy here opens on, and the line that says so.
    pub fn note(&self) -> Option<(RunPlace, String)> {
        let place = match &self.opens {
            _ if self.copy_here => return None,
            Opens::Copy { place, .. } => place.clone(),
            Opens::Cloud => RunPlace::Cloud,
            Opens::SetUp => return None,
        };
        let line = tr("No copy here · opens on {place}").replace("{place}", &place.name());
        Some((place, line))
    }
}

/// Whether `project` is a copy of Gateway project `id`: one of its own, or a checkout of one of its repositories.
fn is_copy(view: &GatewayGroups, id: &str, keys: &[String], project: &CodeProject) -> bool {
    !project.empty_workspace
        && (view.owner(project).as_deref() == Some(id)
            || repo_key(&project.remotes).is_some_and(|key| keys.contains(&key.to_lowercase())))
}

/// The shown Gateway projects, in the sidebar's order.
pub(super) fn rows(workspace: &Workspace, cx: &App) -> Vec<GatewayPick> {
    let Some(view) = workspace.gateway_view(cx) else {
        return Vec::new();
    };
    let connected = |machine: &str| {
        workspace
            .servers
            .iter()
            .find(|server| server.id == machine && matches!(server.status, Status::Connected { .. }))
    };
    view.leads()
        .into_iter()
        .filter_map(|lead| {
            let id = super::gateway_groups::gateway_id(&lead.id)?.to_string();
            let project = view.in_project(None, Some(&id))?;
            let copies = || {
                workspace
                    .projects
                    .iter()
                    .filter(|copy| is_copy(&view, &id, &project.keys, copy) && !on_cloud_machine(workspace, copy))
            };
            // The project's own folder before another checkout of its repository.
            let here = copies()
                .filter(|copy| copy.machine.is_none())
                .max_by_key(|copy| (view.own_copy(copy, &id), std::cmp::Reverse(position(workspace, copy))));
            let there = || {
                copies().find_map(|copy| {
                    let server = connected(copy.machine.as_deref()?)?;
                    let place = RunPlace::Server {
                        id: server.id.clone(),
                        name: server.name.clone(),
                    };
                    Some((copy.id.clone(), place))
                })
            };
            let on_cloud = workspace.cloud_ui.on && !workspace.code_form.plain && project.repo.is_some();
            let opens = match here {
                _ if on_cloud => Opens::Cloud,
                Some(copy) => Opens::Copy {
                    project: copy.id.clone(),
                    place: RunPlace::ThisComputer,
                },
                None => match there() {
                    Some((project, place)) => Opens::Copy { project, place },
                    None if project.repo.is_some() => Opens::Cloud,
                    None => Opens::SetUp,
                },
            };
            Some(GatewayPick {
                name: project.name.clone(),
                repos: project.keys.iter().map(|key| path(key).to_string()).collect(),
                copy_here: here.is_some(),
                opens,
                id,
            })
        })
        .collect()
}

fn position(workspace: &Workspace, project: &CodeProject) -> usize {
    workspace
        .projects
        .iter()
        .position(|listed| listed.id == project.id)
        .unwrap_or(usize::MAX)
}

fn path(key: &str) -> &str {
    key.strip_prefix("github.com/").unwrap_or(key)
}

/// The Gateway project whose row stands for repository group `group`, which then has no row of its own: every copy in
/// it is that project's, and either the project has no other repository or no copy is the person's (they are all on
/// cloud machines).
pub(super) fn stands_for<L>(workspace: &Workspace, group: &RepoGroup<'_, L>, cx: &App) -> Option<String> {
    let view = workspace.gateway_view(cx)?;
    let owner = view.owner(group.members.first()?)?;
    let all = group
        .members
        .iter()
        .all(|member| view.owner(member).as_deref() == Some(owner.as_str()));
    let single = || {
        view.in_project(None, Some(&owner))
            .is_some_and(|project| project.keys.len() <= 1)
    };
    let others = || group.members.iter().all(|member| on_cloud_machine(workspace, member));
    (all && (single() || others())).then_some(owner)
}

/// Whether a project is already named `name`, so "New project" would make a second one.
pub(super) fn name_taken<'a>(name: &str, mut names: impl Iterator<Item = &'a str>) -> bool {
    let name = name.trim().to_lowercase();
    names.any(|taken| taken.trim().to_lowercase() == name)
}

/// Whether the whole note fits beside a row's name and detail in a menu `width` wide; else it shrinks to the place's
/// icon and name. An estimate from the average glyph at the row's two text sizes: the row truncates if it is short.
pub(super) fn note_fits(width: f32, name: &str, detail: &str, note: &str) -> bool {
    const NAME: f32 = 7.2;
    const SMALL: f32 = 6.2;
    // The row's padding, icon, gaps and check.
    const FRAME: f32 = 101.;
    let wide = |text: &str, glyph: f32| text.chars().count() as f32 * glyph;
    wide(name, NAME) + wide(detail, SMALL) + wide(note, SMALL) + FRAME <= width
}

#[cfg(test)]
mod tests {
    use super::{name_taken, note_fits};

    #[test]
    fn a_long_name_or_a_narrow_menu_shrinks_the_note() {
        let (detail, note) = ("15 repositories", "No copy here · opens on build-box");
        assert!(note_fits(480., "nexus-xyz", detail, note));
        assert!(!note_fits(360., "nexus-xyz", detail, note));
        assert!(!note_fits(480., "customer-onboarding-portal", detail, note));
    }

    #[test]
    fn a_name_is_taken_whatever_its_case() {
        assert!(name_taken("Nexus-XYZ ", ["notes", "nexus-xyz"].into_iter()));
        assert!(!name_taken("nexus", ["nexus-xyz"].into_iter()));
    }
}
