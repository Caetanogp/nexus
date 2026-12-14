//! Which list of the sidebar a session's row is in, with no UI: a section the person made (`project_groups::Section`),
//! or its project. A session in a section shows there and nowhere else, so its project neither lists nor counts it. A
//! linked session goes where the session that started it goes, so a family is never cut in two.

use std::collections::{HashMap, HashSet};

use crate::project_groups::{Groups, Section};
use nexus_desktop_sessions::code::{CodeProject, CodeSession};

/// A section and the sessions filed in it, in the store's order (`session_order::arrange` orders them).
pub struct Filed<'a> {
    pub section: &'a Section,
    pub sessions: Vec<&'a CodeSession>,
}

/// The projects' sessions as the sidebar lists them, by project.
pub type Listed<'a> = Vec<(&'a CodeProject, Vec<&'a CodeSession>)>;

/// Takes the sessions in a section out of `listed`: every section, top first (an empty one too), with its sessions,
/// and the projects with the rest. The empty workspace (`CodeProject::empty_workspace`) is no project: its sessions
/// the person put in no section go to the default one (`project_groups::DEFAULT_SECTION`), and it is not in the rest.
pub fn split<'a>(groups: &'a Groups, listed: Listed<'a>) -> (Vec<Filed<'a>>, Listed<'a>) {
    let default = groups.default_section().map(|section| section.id.as_str());
    let (filed, rest) = split_filed(groups, listed);
    let Some(default) = default else {
        return (filed, rest);
    };
    let mut filed = filed;
    let mut projects = Vec::with_capacity(rest.len());
    for (project, sessions) in rest {
        if !project.empty_workspace {
            projects.push((project, sessions));
        } else if let Some(at) = filed.iter().position(|filed| filed.section.id == default) {
            filed[at].sessions.extend(sessions);
        }
    }
    (filed, projects)
}

fn split_filed<'a>(groups: &'a Groups, listed: Listed<'a>) -> (Vec<Filed<'a>>, Listed<'a>) {
    let mut filed: Vec<Filed<'a>> = groups
        .sections()
        .iter()
        .map(|section| Filed {
            section,
            sessions: Vec::new(),
        })
        .collect();
    if filed.is_empty() {
        return (filed, listed);
    }
    // Each listed session's parent, if it is listed too.
    let ids: HashSet<&str> = listed
        .iter()
        .flat_map(|(_, sessions)| sessions)
        .map(|session| session.id.as_str())
        .collect();
    let parents: HashMap<&str, &str> = listed
        .iter()
        .flat_map(|(_, sessions)| sessions)
        .filter_map(|session| Some((session.id.as_str(), crate::session_tree::listed_parent(session)?)))
        .filter(|(_, parent)| ids.contains(parent))
        .collect();
    let rest = listed
        .into_iter()
        .map(|(project, sessions)| {
            let (into, stay): (Vec<_>, Vec<_>) = sessions
                .into_iter()
                .map(|session| (section_of(groups, &parents, &session.id), session))
                .partition(|(section, _)| section.is_some());
            for (section, session) in into {
                if let Some(at) = section.and_then(|id| filed.iter().position(|filed| filed.section.id == id)) {
                    filed[at].sessions.push(session);
                }
            }
            (project, stay.into_iter().map(|(_, session)| session).collect())
        })
        .collect();
    (filed, rest)
}

/// The section `id`'s row is drawn in: its family's top's (its own when it has no listed parent). A parent not listed
/// (put aside, archived) leaves its child to its own. `parents` holds only listed parents.
fn section_of<'a>(groups: &'a Groups, parents: &HashMap<&str, &str>, id: &str) -> Option<&'a str> {
    let mut at = id;
    // A family is a few levels deep; the bound stops a loop in a broken list.
    for _ in 0..=parents.len() {
        match parents.get(at) {
            Some(parent) => at = parent,
            None => break,
        }
    }
    groups.section_of(at).map(|section| section.id.as_str())
}

#[cfg(test)]
#[path = "session_sections_tests.rs"]
mod tests;
