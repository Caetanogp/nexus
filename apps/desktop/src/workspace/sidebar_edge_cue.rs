//! The cue on the sidebar list's edge that points to a session that needs the person out of the list's sight: below
//! or above its scrolled view, or inside a folded project or section. A session that needs the person keeps its place
//! in the list, so its row can sit below the fold.
//!
//! The cue's view and its rules are the sidebar crate's (`crates/nexus-desktop-sidebar/src/edge_cue.rs`). Here the
//! window works out the cue from its sessions and goes to the session the cue points at, for the sidebar's host
//! (`sidebar_host.rs`).
use std::collections::HashSet;
#[cfg(test)]
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use super::session_drop::Place;
use crate::code::{CodeSession, Status};
#[cfg(test)]
pub(super) use nexus_desktop_sidebar::edge_cue::Edge;
pub(super) use nexus_desktop_sidebar::edge_cue::{
    Cue, EdgeCue, PROJECT_MARK, SECTION_MARK, Snapshot, Spot, Target, offset_to_show, out_of_view, place,
};

#[cfg(test)]
#[path = "sidebar_edge_cue_tests.rs"]
mod tests;

impl Workspace {
    /// The cue for what the list showed at its last prepaint; None when no waiting session is out of sight, or while a
    /// search narrows the list.
    pub(super) fn edge_cue(&self, snapshot: &Snapshot, cx: &App) -> Option<Cue> {
        let list = snapshot.list;
        if snapshot.filtering || list.size.height <= px(0.) {
            return None;
        }
        let targets = self.waiting_targets(&snapshot.marks, cx);
        let spots: Vec<Spot> = targets.iter().map(|target| target.spot).collect();
        let out = out_of_view(&spots, list.top().into(), list.bottom().into())?;
        Some(Cue {
            edge: out.edge,
            count: out.count,
            target: targets[out.nearest].clone(),
            place: place(out.edge, list, snapshot.frame),
        })
    }

    /// The Code sessions that need the person behind the list's waiting marks, in list order: a session's row, or each
    /// waiting session of a folded project, at its head. Other waiting marks (a server's) name no session.
    fn waiting_targets(&self, marks: &[(SharedString, Bounds<Pixels>)], cx: &App) -> Vec<Target> {
        let mut targets = Vec::new();
        let mut taken = HashSet::new();
        let waiting = |session: &CodeSession| self.session_mark(session, cx) == Status::NeedsYou;
        let sidebar = self.sidebar.state(cx);
        for (id, bounds) in marks {
            let folded = id
                .strip_prefix(PROJECT_MARK)
                .filter(|project| sidebar.folded_projects.contains(*project));
            let folded_section = id
                .strip_prefix(SECTION_MARK)
                .filter(|section| sidebar.folded_sections.contains(*section));
            if let Some(project) = folded {
                let name = self.project_name(project);
                for session in self.repo_sessions(project).filter(|session| waiting(session)) {
                    if taken.insert(session.id.clone()) {
                        targets.push(Target {
                            session: session.id.clone(),
                            title: session.title.clone().into(),
                            project: name.clone(),
                            folded: Some(Place::Project(project.to_string())),
                            spot: Spot::of(*bounds, true),
                        });
                    }
                }
            } else if let Some(section) = folded_section {
                let name: SharedString = self
                    .groups
                    .groups
                    .sections()
                    .iter()
                    .find(|one| one.id == section)
                    .map(|one| one.name.clone().into())
                    .unwrap_or_default();
                for session in self.section_sessions_listed(section).filter(|session| waiting(session)) {
                    if taken.insert(session.id.clone()) {
                        targets.push(Target {
                            session: session.id.clone(),
                            title: session.title.clone().into(),
                            project: name.clone(),
                            folded: Some(Place::Section(section.to_string())),
                            spot: Spot::of(*bounds, true),
                        });
                    }
                }
            } else if let Some(session) = self.session_by_id(id).filter(|session| waiting(session))
                && taken.insert(session.id.clone())
            {
                targets.push(Target {
                    session: session.id.clone(),
                    title: session.title.clone().into(),
                    project: self.project_name(&session.project_id),
                    folded: None,
                    spot: Spot::of(*bounds, false),
                });
            }
        }
        targets
    }

    /// The listed sessions of the repository whose sidebar project `lead` leads (`repo_groups.rs`): every copy's.
    fn repo_sessions<'a>(&'a self, lead: &str) -> impl Iterator<Item = &'a CodeSession> + 'a {
        let key = self
            .projects
            .iter()
            .find(|project| project.id == lead)
            .and_then(|project| super::repo_groups::repo_key(&project.remotes));
        let lead = lead.to_string();
        self.projects
            .iter()
            .filter(move |project| {
                project.id == lead
                    || key
                        .as_ref()
                        .is_some_and(|key| super::repo_groups::repo_key(&project.remotes).as_ref() == Some(key))
            })
            .flat_map(|project| project.sessions.iter())
            .filter(|session| !session.archived && !session.settled && session.snoozed_until.is_none())
    }

    /// The listed sessions filed in section `id` (`session_sections.rs`), from any project.
    fn section_sessions_listed<'a>(&'a self, id: &str) -> impl Iterator<Item = &'a CodeSession> + 'a {
        let id = id.to_string();
        self.projects
            .iter()
            .flat_map(|project| project.sessions.iter())
            .filter(|session| !session.archived && !session.settled && session.snoozed_until.is_none())
            .filter(move |session| {
                self.groups
                    .groups
                    .section_of(&session.id)
                    .is_some_and(|section| section.id == id)
            })
    }

    pub(super) fn project_name(&self, id: &str) -> SharedString {
        self.projects
            .iter()
            .find(|project| project.id == id)
            .map(|project| SharedString::from(project.name.clone()))
            .unwrap_or_default()
    }

    /// Bring a waiting session's row into the list's view and open it, as a click on its row does.
    pub(super) fn go_to_waiting(
        &mut self,
        target: &Target,
        list: &ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.folded.is_none() {
            let view = list.bounds();
            let offset = list.offset();
            let y = offset_to_show(
                offset.y.into(),
                list.max_offset().y.into(),
                target.spot,
                view.top().into(),
                view.bottom().into(),
            );
            list.set_offset(point(offset.x, px(y)));
        }
        self.open_code(&target.session, window, cx);
        cx.notify();
    }
}
