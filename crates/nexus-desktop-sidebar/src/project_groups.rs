//! The person's own projects and where each chat is filed, for the sidebar's one grouping.
//!
//! The sidebar has one kind of group, the project. A Code project is a folder or a repository the Code store knows. A
//! plain project is only a name the person made, for work with no code ("Q4 hiring"). A chat sits in one project, or
//! in Recent when it is in none. A Code session sits in its own Code project, so it is never filed here.
//!
//! This is a per-device file for now: `nexus-desktop-gpui/project-groups.json` in this build's data folder, one entry
//! per organization. Gateway has no project for a chat yet. When it gets one, this file is the import source.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where a chat is filed: a plain project, or a Code project by its Code store id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Home {
    Plain(String),
    Code(String),
}

impl Home {
    fn key(&self) -> String {
        match self {
            Home::Plain(id) => format!("plain:{id}"),
            Home::Code(id) => format!("code:{id}"),
        }
    }

    fn parse(key: &str) -> Option<Home> {
        let (kind, id) = key.split_once(':')?;
        match kind {
            "plain" => Some(Home::Plain(id.to_string())),
            "code" => Some(Home::Code(id.to_string())),
            _ => None,
        }
    }
}

pub use nexus_desktop_models::plain_project::PlainProject;

/// A section the person made in the sidebar (Claude's "New section"): a name, over the projects, that holds the
/// sessions they move in, from any project. It is this person's and this computer's alone: it is kept here with the
/// sessions' order, and never sent to Gateway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub name: String,
}

/// A section as it was before it was deleted, for Undo: where it stood, the sessions it held and their order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedSection {
    pub at: usize,
    pub section: Section,
    pub sessions: Vec<String>,
    pub order: Vec<String>,
}

/// One organization's projects and filed chats.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Groups {
    #[serde(default)]
    pub projects: Vec<PlainProject>,
    /// Chat id to its home's key (`plain:<id>` or `code:<id>`).
    #[serde(default)]
    filed: BTreeMap<String, String>,
    /// A Code project's sessions in the order the person dragged them, top first, by the project's id (a repository's
    /// lead, `repo_groups.rs`). A project with none keeps the store's order (`session_order.rs`).
    /// A section's sessions keep their order here too, under [`section_key`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    session_order: BTreeMap<String, Vec<String>>,
    /// The sections, top first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sections: Vec<Section>,
    /// The section each session is in, by the session's id. A session is in one section at most; one in none is in
    /// its project.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    in_section: BTreeMap<String, String>,
    /// The sidebar's projects in the order the person dragged them, top first, by their keys
    /// (`workspace/project_list.rs`). Empty: pinned first, then the newest added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    project_order: Vec<String>,
    /// In Gateway mode, the Gateway projects' order (`gw:<id>` keys), kept apart so Local mode's stays as it was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gateway_order: Vec<String>,
    /// The new design's one list of sections and projects, in the order the person dragged them, top first, by their
    /// keys ([`section_key`] and the projects' keys). Empty: the sections, then the projects ([`mixed`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mixed_order: Vec<String>,
    /// A Gateway project pinned or unpinned on this computer, by its id. One not here takes the pin of its folders
    /// here, so a pinned folder's project starts pinned.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    gateway_pins: BTreeMap<String, bool>,
    /// Gateway projects hidden on this computer, by id: they wait under "Archived" until shown again.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    gateway_hidden: std::collections::BTreeSet<String>,
    /// A local project the person put in a Gateway project (Import), by the local project's id: it joins that
    /// project's group even when its repository is in two projects.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    gateway_links: BTreeMap<String, String>,
    /// When each pick in `gateway_links` was made, in Unix ms, by the local project's id. A link it sends keeps this
    /// time, so a window that still holds a pick made before an unlink can't bring it back. A pick from an older file
    /// has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    gateway_linked_at: BTreeMap<String, u64>,
    /// Gateway projects whose new sessions the person set to run on this computer (or a server) instead of their
    /// cloud default, by id (`workspace/cloud_default.rs`). Only a pick the person made is kept.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    gateway_run_here: std::collections::BTreeSet<String>,
    /// A cloud machine Gateway started from a project here (`cloud/project_start.rs`), by the machine's id: its
    /// sessions show in that project's group. Gateway's lists do not name the project yet.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    gateway_machines: BTreeMap<String, String>,
    /// The accounts (`projects_mode::scope`) that dismissed the offer to import this computer's projects.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    import_dismissed: std::collections::BTreeSet<String>,
}

impl Groups {
    /// The project a chat is filed in, or None for Recent.
    pub fn home_of(&self, chat: &str) -> Option<Home> {
        let home = Home::parse(self.filed.get(chat)?)?;
        // A chat filed in a plain project that is gone is back in Recent.
        match &home {
            Home::Plain(id) if !self.projects.iter().any(|project| &project.id == id) => None,
            _ => Some(home),
        }
    }

    /// Files a chat in `home`, or back in Recent with None.
    pub fn file(&mut self, chat: &str, home: Option<Home>) {
        match home {
            Some(home) => {
                self.filed.insert(chat.to_string(), home.key());
            }
            None => {
                self.filed.remove(chat);
            }
        }
    }

    /// Adds a plain project and returns its id. A name already taken is reused, so there is never two of one name.
    pub fn add(&mut self, name: &str, now_ms: i64) -> Option<String> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if let Some(project) = self
            .projects
            .iter()
            .find(|project| project.name.eq_ignore_ascii_case(name))
        {
            return Some(project.id.clone());
        }
        let id = format!("p{now_ms:x}");
        self.projects.push(PlainProject {
            id: id.clone(),
            name: name.to_string(),
            created_ms: now_ms,
        });
        Some(id)
    }

    /// The order the person gave the sessions of the Code project `project`, top first; empty when they gave none.
    pub fn session_order(&self, project: &str) -> &[String] {
        self.session_order.get(project).map(Vec::as_slice).unwrap_or_default()
    }

    /// Keeps `order` as the sessions' order in the Code project `project`.
    pub fn set_session_order(&mut self, project: &str, order: Vec<String>) {
        self.session_order.insert(project.to_string(), order);
    }

    /// The sections, top first.
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The section session `session` is in; None when it is in its project (or its section is gone).
    pub fn section_of(&self, session: &str) -> Option<&Section> {
        let id = self.in_section.get(session)?;
        self.sections.iter().find(|section| &section.id == id)
    }
}

/// The default section's id: the section the sessions with no folder (the empty workspace's, and the chats in no
/// project) go to, where Recents listed them. The person can rename it and move it, not delete it.
pub const DEFAULT_SECTION: &str = "default";

// Making, naming, moving and deleting a section: the session menu's Move to section and the section's own menu
// (`sidebar_sections.rs`).
impl Groups {
    /// Adds the default section ([`DEFAULT_SECTION`]) named `name`, under the others, when it is not there yet. True
    /// when it was added.
    pub fn ensure_default_section(&mut self, name: &str) -> bool {
        if self.sections.iter().any(|section| section.id == DEFAULT_SECTION) {
            return false;
        }
        self.sections.push(Section {
            id: DEFAULT_SECTION.to_string(),
            name: name.trim().to_string(),
        });
        true
    }

    /// The default section, when it is there.
    pub fn default_section(&self) -> Option<&Section> {
        self.sections.iter().find(|section| section.id == DEFAULT_SECTION)
    }

    /// Adds a section named `name` at the bottom, and returns its id.
    pub fn add_section(&mut self, name: &str, now_ms: i64) -> String {
        let mut stamp = now_ms;
        while self.sections.iter().any(|section| section.id == format!("s{stamp:x}")) {
            stamp += 1;
        }
        let id = format!("s{stamp:x}");
        self.sections.push(Section {
            id: id.clone(),
            name: name.trim().to_string(),
        });
        id
    }

    /// Keeps the dragged sections' order. Unknown ids are ignored; unlisted sections keep their relative order.
    pub fn set_section_order(&mut self, order: &[String]) {
        self.sections
            .sort_by_key(|section| order.iter().position(|id| *id == section.id).unwrap_or(usize::MAX));
    }

    /// Names section `id` `name`. False when the name is empty or the section is gone.
    pub fn rename_section(&mut self, id: &str, name: &str) -> bool {
        let name = name.trim();
        match self.sections.iter_mut().find(|section| section.id == id) {
            Some(section) if !name.is_empty() => {
                section.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    /// Moves section `id` one place up (`up`) or down. False when it is at that end already.
    pub fn move_section(&mut self, id: &str, up: bool) -> bool {
        let Some(at) = self.sections.iter().position(|section| section.id == id) else {
            return false;
        };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        match to {
            Some(to) if to < self.sections.len() => {
                self.sections.swap(at, to);
                true
            }
            _ => false,
        }
    }

    /// Moves section `id` to just under section `above`. False when either is gone, or when it is there already.
    pub fn move_section_below(&mut self, id: &str, above: &str) -> bool {
        if id == above {
            return false;
        }
        let Some(at) = self.sections.iter().position(|section| section.id == id) else {
            return false;
        };
        let Some(over) = self.sections.iter().position(|section| section.id == above) else {
            return false;
        };
        if at == over + 1 {
            return false;
        }
        let section = self.sections.remove(at);
        let over = if at < over { over - 1 } else { over };
        self.sections.insert(over + 1, section);
        true
    }

    /// Puts session `session` in section `section`, or back in its project with None.
    pub fn file_in_section(&mut self, session: &str, section: Option<&str>) {
        match section {
            Some(section) => {
                self.in_section.insert(session.to_string(), section.to_string());
            }
            None => {
                self.in_section.remove(session);
            }
        }
    }

    /// The sessions in section `id`, in no particular order.
    pub fn section_sessions(&self, id: &str) -> Vec<String> {
        self.in_section
            .iter()
            .filter(|(_, section)| *section == id)
            .map(|(session, _)| session.clone())
            .collect()
    }

    /// Deletes section `id`. Its sessions go back to their projects, at the place they had there: a project's order
    /// keeps the sessions it lent to a section. Answers what Undo needs to put it back. The default section stays.
    pub fn remove_section(&mut self, id: &str) -> Option<RemovedSection> {
        if id == DEFAULT_SECTION {
            return None;
        }
        let at = self.sections.iter().position(|section| section.id == id)?;
        let section = self.sections.remove(at);
        let sessions = self.section_sessions(id);
        self.in_section.retain(|_, section| section != id);
        let order = self.session_order.remove(&section_key(id)).unwrap_or_default();
        Some(RemovedSection {
            at,
            section,
            sessions,
            order,
        })
    }

    /// Puts a deleted section back as it was: in its place, with its sessions and their order.
    pub fn restore_section(&mut self, removed: RemovedSection) {
        let RemovedSection {
            at,
            section,
            sessions,
            order,
        } = removed;
        let id = section.id.clone();
        self.sections.insert(at.min(self.sections.len()), section);
        for session in sessions {
            self.in_section.insert(session, id.clone());
        }
        if !order.is_empty() {
            self.session_order.insert(section_key(&id), order);
        }
    }
}

impl Groups {
    /// The order the person gave the sidebar's projects, by their keys, top first; empty when they gave none.
    pub fn project_order(&self) -> &[String] {
        &self.project_order
    }

    /// Keeps `order` as the sidebar's project order.
    pub fn set_project_order(&mut self, order: Vec<String>) {
        self.project_order = order;
    }

    /// The Gateway projects' order in Gateway mode, by `gw:<id>` keys, top first; empty when the person gave none.
    pub fn gateway_order(&self) -> &[String] {
        &self.gateway_order
    }

    /// Keeps `order` as the Gateway projects' order.
    pub fn set_gateway_order(&mut self, order: Vec<String>) {
        self.gateway_order = order;
    }

    /// The new design's order of sections and projects together, by their keys, top first; empty when the person gave
    /// none ([`mixed`]).
    pub fn mixed_order(&self) -> &[String] {
        &self.mixed_order
    }

    /// Keeps `order` as the new design's order of sections and projects.
    pub fn set_mixed_order(&mut self, order: Vec<String>) {
        self.mixed_order = order;
    }

    /// Whether Gateway project `id` was pinned or unpinned here; None when it never was.
    pub fn gateway_pin(&self, id: &str) -> Option<bool> {
        self.gateway_pins.get(id).copied()
    }

    pub fn set_gateway_pin(&mut self, id: &str, pinned: bool) {
        self.gateway_pins.insert(id.to_string(), pinned);
    }

    /// Whether the person set Gateway project `id`'s new sessions to run here, not in the cloud.
    pub fn runs_here(&self, id: &str) -> bool {
        self.gateway_run_here.contains(id)
    }

    /// The Gateway project cloud machine `machine` was started from here, if any.
    pub fn gateway_machine(&self, machine: &str) -> Option<&str> {
        self.gateway_machines.get(machine).map(String::as_str)
    }

    /// Answers whether it changed.
    pub fn set_gateway_machine(&mut self, machine: &str, project: &str) -> bool {
        self.gateway_machines
            .insert(machine.to_string(), project.to_string())
            .as_deref()
            != Some(project)
    }

    /// Answers whether it changed.
    pub fn set_runs_here(&mut self, id: &str, here: bool) -> bool {
        if here {
            self.gateway_run_here.insert(id.to_string())
        } else {
            self.gateway_run_here.remove(id)
        }
    }

    /// Whether Gateway project `id` is hidden on this computer.
    pub fn gateway_hidden(&self, id: &str) -> bool {
        self.gateway_hidden.contains(id)
    }

    /// Hide Gateway project `id` on this computer, or show it again.
    pub fn set_gateway_hidden(&mut self, id: &str, hidden: bool) {
        if hidden {
            self.gateway_hidden.insert(id.to_string());
        } else {
            self.gateway_hidden.remove(id);
        }
    }

    /// The Gateway project the person put local project `local` in, if any.
    pub fn gateway_link(&self, local: &str) -> Option<&str> {
        self.gateway_links.get(local).map(String::as_str)
    }

    /// When the pick of local project `local` was made, in Unix ms. None with no pick, or one from an older file.
    pub fn gateway_linked_at(&self, local: &str) -> Option<u64> {
        self.gateway_links
            .contains_key(local)
            .then(|| self.gateway_linked_at.get(local).copied())
            .flatten()
    }

    /// Put local project `local` in Gateway project `gateway`, now.
    pub fn set_gateway_link(&mut self, local: &str, gateway: &str) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        self.gateway_links.insert(local.to_string(), gateway.to_string());
        self.gateway_linked_at.insert(local.to_string(), now);
    }

    /// Take local project `local` out of the Gateway project the person put it in. Answers that project, if any.
    pub fn remove_gateway_link(&mut self, local: &str) -> Option<String> {
        self.gateway_linked_at.remove(local);
        self.gateway_links.remove(local)
    }

    /// Make `local` Gateway project `gateway`'s one copy here: any other folder put in it before leaves it.
    pub fn replace_gateway_link(&mut self, local: &str, gateway: &str) {
        self.gateway_links
            .retain(|other, linked| linked != gateway || other == local);
        let links = &self.gateway_links;
        self.gateway_linked_at.retain(|other, _| links.contains_key(other));
        self.set_gateway_link(local, gateway);
    }

    /// Takes the Gateway picks `before` holds into these groups: where each folder was put, and the accounts that
    /// closed the import offer. `before`'s pick of a folder wins. The groups the window had before its organization's
    /// file was read hold only those, as the Gateway projects can draw before that read.
    pub fn keep_picks(&mut self, before: &Groups) {
        for (local, gateway) in &before.gateway_links {
            self.gateway_links.insert(local.clone(), gateway.clone());
        }
        self.import_dismissed.extend(before.import_dismissed.iter().cloned());
    }

    /// Whether account `scope` dismissed the offer to import this computer's projects.
    pub fn import_dismissed(&self, scope: &str) -> bool {
        self.import_dismissed.contains(scope)
    }

    pub fn dismiss_import(&mut self, scope: &str) {
        self.import_dismissed.insert(scope.to_string());
    }

    /// Removes a plain project. Its chats go back to Recent.
    pub fn remove(&mut self, id: &str) {
        self.projects.retain(|project| project.id != id);
        let key = Home::Plain(id.to_string()).key();
        self.filed.retain(|_, home| *home != key);
    }
}

/// The new design's one list: `sections` and `projects` (keys, each in its own order) in the `saved` mixed order. With
/// none saved, the sections come first and then the projects, as the old sidebar drew them. A key saved but gone (a
/// deleted section or project) drops out; one not saved yet (a new one) goes to the end, sections before projects.
pub fn mixed(saved: &[String], sections: &[String], projects: &[String]) -> Vec<String> {
    let all = || sections.iter().chain(projects);
    if saved.is_empty() {
        return all().cloned().collect();
    }
    let here: std::collections::HashSet<&str> = all().map(String::as_str).collect();
    let mut seen = std::collections::HashSet::new();
    let kept = saved
        .iter()
        .filter(|key| here.contains(key.as_str()) && seen.insert(key.as_str()));
    let kept: Vec<String> = kept.cloned().collect();
    let new = all()
        .filter(|key| !seen.contains(key.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    kept.into_iter().chain(new).collect()
}

/// The key a section's sessions keep their order under, beside the projects' (`Groups::session_order`).
pub fn section_key(id: &str) -> String {
    format!("section:{id}")
}

fn file() -> Option<PathBuf> {
    nexus_desktop_services::paths::own_data_dir().map(|dir| dir.join("project-groups.json"))
}

/// Every organization's groups in `file`. No file yet is none; a file that doesn't read or parse is an error, so a save
/// never writes over it with one organization's groups alone.
fn read_all(file: &Path) -> Result<BTreeMap<String, Groups>, String> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.to_string()),
    };
    serde_json::from_slice(&bytes).map_err(|error| {
        // Keep a copy aside, so the projects can be recovered by hand even if the file is replaced later. Only the
        // first: a later, differently broken file must not replace the copy that may hold the person's projects.
        let bad = file.with_extension("json.bad");
        if !bad.exists() {
            let _ = std::fs::copy(file, bad);
        }
        format!("{} doesn't read ({error})", file.display())
    })
}

/// The organization's groups, or none yet. An error leaves the file as it is.
pub fn load(org: &str) -> Result<Groups, String> {
    load_at(&file().ok_or("No data folder")?, org)
}

pub fn load_at(file: &Path, org: &str) -> Result<Groups, String> {
    Ok(read_all(file)?.remove(org).unwrap_or_default())
}

/// Saves the organization's groups. A failure keeps the change on screen until the app closes, and a file that
/// doesn't read stays untouched.
pub fn save(org: &str, groups: &Groups) -> Result<(), String> {
    save_at(&file().ok_or("No data folder")?, org, groups)
}

pub fn save_at(file: &Path, org: &str, groups: &Groups) -> Result<(), String> {
    let mut all = read_all(file)?;
    all.insert(org.to_string(), groups.clone());
    let bytes = serde_json::to_vec_pretty(&all).map_err(|error| error.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    nexus_desktop_core::atomic_file::write_atomic(file, &bytes).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_lives_in_one_place() {
        let mut groups = Groups::default();
        let hiring = groups.add("Q4 hiring", 1).unwrap();
        groups.file("c1", Some(Home::Plain(hiring.clone())));
        groups.file("c1", Some(Home::Code("repo".into())));
        assert_eq!(groups.home_of("c1"), Some(Home::Code("repo".into())));
        groups.file("c1", None);
        assert_eq!(groups.home_of("c1"), None);
    }

    #[test]
    fn a_dragged_order_saves_and_reads_back_and_an_older_file_reads_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("project-groups.json");
        let mut groups = Groups::default();
        assert!(groups.session_order("repo").is_empty());
        groups.set_session_order("repo", vec!["t_2".into(), "t_1".into()]);
        save_at(&file, "org", &groups).unwrap();
        assert_eq!(load_at(&file, "org").unwrap().session_order("repo"), ["t_2", "t_1"]);
        std::fs::write(&file, r#"{"org":{"projects":[],"filed":{}}}"#).unwrap();
        assert!(load_at(&file, "org").unwrap().session_order("repo").is_empty());
    }

    #[test]
    fn a_dragged_project_order_saves_and_reads_back_and_an_older_file_reads_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("project-groups.json");
        let mut groups = Groups::default();
        assert!(groups.project_order().is_empty());
        groups.set_project_order(vec!["plain:p1".into(), "code:repo".into()]);
        save_at(&file, "org", &groups).unwrap();
        assert_eq!(
            load_at(&file, "org").unwrap().project_order(),
            ["plain:p1", "code:repo"]
        );
        std::fs::write(&file, r#"{"org":{"projects":[],"filed":{}}}"#).unwrap();
        assert!(load_at(&file, "org").unwrap().project_order().is_empty());
    }

    fn keys(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    #[test]
    fn with_no_mixed_order_saved_the_sections_come_first_then_the_projects() {
        let sections = keys(&["section:a", "section:b"]);
        let projects = keys(&["plain:p", "code:r"]);
        assert_eq!(
            super::mixed(&[], &sections, &projects),
            ["section:a", "section:b", "plain:p", "code:r"]
        );
    }

    #[test]
    fn a_saved_mixed_order_keeps_and_reads_back_and_an_older_file_reads_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("project-groups.json");
        let mut groups = Groups::default();
        assert!(groups.mixed_order().is_empty());
        groups.set_mixed_order(keys(&["plain:p", "section:a"]));
        save_at(&file, "org", &groups).unwrap();
        assert_eq!(load_at(&file, "org").unwrap().mixed_order(), ["plain:p", "section:a"]);
        let sections = keys(&["section:a"]);
        let projects = keys(&["plain:p"]);
        assert_eq!(
            super::mixed(load_at(&file, "org").unwrap().mixed_order(), &sections, &projects),
            ["plain:p", "section:a"]
        );
        std::fs::write(&file, r#"{"org":{"projects":[],"filed":{}}}"#).unwrap();
        assert!(load_at(&file, "org").unwrap().mixed_order().is_empty());
    }

    #[test]
    fn in_the_mixed_order_new_sections_and_projects_go_to_the_end_and_deleted_ones_drop_out() {
        let saved = keys(&["plain:p", "section:gone", "section:a", "code:gone"]);
        let sections = keys(&["section:a", "section:new"]);
        let projects = keys(&["code:new", "plain:p"]);
        assert_eq!(
            super::mixed(&saved, &sections, &projects),
            ["plain:p", "section:a", "section:new", "code:new"]
        );
    }

    #[test]
    fn a_session_is_in_one_section_at_most_and_saves_with_the_order() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("project-groups.json");
        let mut groups = Groups::default();
        let week = groups.add_section(" Release week ", 1);
        let later = groups.add_section("Later", 1);
        assert_ne!(week, later, "two sections made at once get two ids");
        assert_eq!(groups.sections()[1].name, "Later", "a new section shows at the bottom");
        groups.file_in_section("t_1", Some(&week));
        groups.file_in_section("t_1", Some(&later));
        assert_eq!(groups.section_of("t_1").map(|s| s.id.as_str()), Some(later.as_str()));
        groups.set_session_order(&section_key(&later), vec!["t_1".into()]);
        save_at(&file, "org", &groups).unwrap();
        let read = load_at(&file, "org").unwrap();
        assert_eq!(read, groups);
        assert_eq!(read.section_of("t_1").map(|s| s.name.as_str()), Some("Later"));
        groups.file_in_section("t_1", None);
        assert_eq!(groups.section_of("t_1"), None, "back in its project");
        // An older file has no sections.
        std::fs::write(&file, r#"{"org":{"projects":[],"filed":{}}}"#).unwrap();
        assert!(load_at(&file, "org").unwrap().sections().is_empty());
    }

    #[test]
    fn the_default_section_is_added_once_under_the_others_and_never_deleted() {
        let mut groups = Groups::default();
        let mine = groups.add_section("Mine", 1);
        assert!(groups.ensure_default_section(" General "));
        assert!(!groups.ensure_default_section("Other"), "added once");
        let ids: Vec<_> = groups.sections().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, [mine.as_str(), DEFAULT_SECTION], "under the person's own");
        assert_eq!(groups.default_section().map(|s| s.name.as_str()), Some("General"));
        let later = groups.add_section("Later", 2);
        assert_eq!(
            groups.sections()[2].id,
            later,
            "a new section goes below the default section"
        );
        assert!(groups.rename_section(DEFAULT_SECTION, "Inbox"), "it renames");
        assert!(groups.remove_section(DEFAULT_SECTION).is_none(), "it stays");
        assert!(groups.default_section().is_some());
    }

    #[test]
    fn dragged_sections_keep_their_sessions_and_save_the_order() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("project-groups.json");
        let mut groups = Groups::default();
        let a = groups.add_section("A", 1);
        let b = groups.add_section("B", 2);
        groups.ensure_default_section("General");
        groups.file_in_section("one", Some(&a));
        groups.set_session_order(&section_key(&a), vec!["one".into()]);
        groups.set_section_order(&[DEFAULT_SECTION.into(), a.clone(), b.clone()]);
        save_at(&file, "org", &groups).unwrap();
        let read = load_at(&file, "org").unwrap();
        assert_eq!(read, groups);
        assert_eq!(
            read.sections()
                .iter()
                .map(|section| section.id.as_str())
                .collect::<Vec<_>>(),
            [DEFAULT_SECTION, a.as_str(), b.as_str()]
        );
        assert_eq!(read.section_of("one").unwrap().id, a);
        assert_eq!(read.session_order(&section_key(&a)), ["one"]);
        groups.set_section_order(&["missing".into(), b.clone(), b.clone()]);
        assert_eq!(
            groups
                .sections()
                .iter()
                .map(|section| section.id.as_str())
                .collect::<Vec<_>>(),
            [b.as_str(), DEFAULT_SECTION, a.as_str()]
        );
    }

    #[test]
    fn sections_rename_and_move_up_and_down() {
        let mut groups = Groups::default();
        let a = groups.add_section("A", 1);
        let b = groups.add_section("B", 2);
        assert!(!groups.rename_section(&a, "  "), "an empty name keeps the old one");
        assert!(groups.rename_section(&a, "First"));
        let names = |groups: &Groups| groups.sections().iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&groups), ["First", "B"]);
        assert!(!groups.move_section(&a, true), "the top one goes no higher");
        assert!(groups.move_section(&a, false));
        assert_eq!(names(&groups), ["B", "First"]);
        assert!(!groups.move_section(&a, false), "the last one goes no lower");
        assert!(groups.move_section(&b, false));
        assert_eq!(names(&groups), ["First", "B"]);
    }

    #[test]
    fn a_section_moves_to_just_under_another() {
        let mut groups = Groups::default();
        let a = groups.add_section("A", 1);
        let b = groups.add_section("B", 2);
        let c = groups.add_section("C", 3);
        let names = |groups: &Groups| groups.sections().iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        // From under: the last one goes up to under A.
        assert!(groups.move_section_below(&c, &a));
        assert_eq!(names(&groups), ["A", "C", "B"]);
        assert!(!groups.move_section_below(&c, &a), "it is there already");
        // From over: A goes down to under B.
        assert!(groups.move_section_below(&a, &b));
        assert_eq!(names(&groups), ["C", "B", "A"]);
        assert!(!groups.move_section_below(&a, &a), "not under itself");
        assert!(
            !groups.move_section_below(&a, "gone"),
            "not under a section that is gone"
        );
        assert!(
            !groups.move_section_below("gone", &a),
            "a section that is gone stays gone"
        );
        assert_eq!(names(&groups), ["C", "B", "A"]);
    }

    #[test]
    fn deleting_a_section_gives_its_sessions_back_and_undo_puts_it_back() {
        let mut groups = Groups::default();
        let keep = groups.add_section("Keep", 1);
        let week = groups.add_section("Release week", 2);
        groups.set_session_order("repo", vec!["t_1".into(), "t_2".into(), "t_3".into()]);
        groups.file_in_section("t_2", Some(&week));
        groups.file_in_section("t_3", Some(&keep));
        groups.set_session_order(&section_key(&week), vec!["t_2".into()]);
        let before = groups.clone();
        let removed = groups.remove_section(&week).unwrap();
        assert_eq!(groups.section_of("t_2"), None, "back in its project");
        assert_eq!(
            groups.session_order("repo"),
            ["t_1", "t_2", "t_3"],
            "at the place it had there"
        );
        assert_eq!(groups.section_of("t_3").map(|s| s.id.as_str()), Some(keep.as_str()));
        assert!(groups.session_order(&section_key(&week)).is_empty());
        assert_eq!(groups.remove_section(&week), None, "gone already");
        groups.restore_section(removed);
        assert_eq!(groups, before);
    }

    #[test]
    fn one_name_one_project() {
        let mut groups = Groups::default();
        let first = groups.add("Launch", 1).unwrap();
        assert_eq!(groups.add(" launch ", 2), Some(first));
        assert_eq!(groups.projects.len(), 1);
        assert_eq!(groups.add("  ", 3), None);
    }

    #[test]
    fn removing_a_project_sends_its_chats_to_recent() {
        let mut groups = Groups::default();
        let id = groups.add("Launch", 1).unwrap();
        groups.file("c1", Some(Home::Plain(id.clone())));
        groups.remove(&id);
        assert_eq!(groups.home_of("c1"), None);
        assert!(groups.filed.is_empty());
    }

    #[test]
    fn round_trips_through_json() {
        let mut groups = Groups::default();
        let id = groups.add("Launch", 1).unwrap();
        groups.file("c1", Some(Home::Plain(id)));
        let json = serde_json::to_string(&groups).unwrap();
        assert_eq!(serde_json::from_str::<Groups>(&json).unwrap(), groups);
    }

    #[test]
    fn a_file_that_does_not_read_is_never_written_over() {
        let dir = std::env::temp_dir().join(format!("nexus-project-groups-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-groups.json");
        let _ = std::fs::remove_file(&file);
        let mut groups = Groups::default();
        groups.add("Launch", 1);
        // No file yet: an empty load, and the first save writes it.
        assert_eq!(load_at(&file, "org-a").unwrap(), Groups::default());
        save_at(&file, "org-a", &groups).unwrap();
        save_at(&file, "org-b", &groups).unwrap();
        assert_eq!(load_at(&file, "org-a").unwrap(), groups);
        // A partial write or a newer format: load and save both fail, and the file keeps every organization's bytes.
        std::fs::write(&file, b"{\"org-a\": {\"projects\": [").unwrap();
        assert!(load_at(&file, "org-a").is_err());
        assert!(save_at(&file, "org-b", &Groups::default()).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"{\"org-a\": {\"projects\": [");
        let bad = file.with_extension("json.bad");
        assert_eq!(std::fs::read(&bad).unwrap(), b"{\"org-a\": {\"projects\": [");
        // Broken a second way: the first copy stays, as it may be the one with the projects.
        std::fs::write(&file, b"not json").unwrap();
        assert!(load_at(&file, "org-a").is_err());
        assert_eq!(std::fs::read(&bad).unwrap(), b"{\"org-a\": {\"projects\": [");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
