//! The sidebar's folds, kept across restarts (`sidebarFolds` in this build's settings, `paths::sidebar_folds`): the
//! projects, plain projects and sections the person folded, the lists they expanded past five rows ("Show N more"),
//! and the "Snoozed", "Settled" and "Archived" groups they opened. The sidebar reads them when it is made and writes
//! them whenever one changes ([`Sidebar::save_folds`], below). The Team section keeps its own (the app's
//! `team_presence.rs`), and the sidebar's own open or shut is `sidebarOpen` (`paths::sidebar_open`).
use std::collections::BTreeSet;

use nexus_desktop_models::code_sessions::Aside;
use nexus_desktop_ui::folder_motion::Transition;
use serde::{Deserialize, Serialize};

use crate::view::Sidebar;

/// What `sidebarFolds` holds. Fields this version does not know are dropped; a missing one is empty.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Folds {
    /// The folded projects, by the id the sidebar folds them by (a repository's lead, a cloud repository's key).
    pub projects: BTreeSet<String>,
    /// The folded plain projects, by their id.
    pub plain_projects: BTreeSet<String>,
    /// The folded sections, by the section's id.
    pub sections: BTreeSet<String>,
    /// The projects whose list shows all its sessions, not the first five.
    pub project_show_all: BTreeSet<String>,
    /// The sections whose list shows all its sessions, not the first five.
    pub section_show_all: BTreeSet<String>,
    /// The "Snoozed" and "Settled" groups that are open, by their label.
    pub open_aside: BTreeSet<String>,
    /// Whether the "Archived" group is open.
    pub archived_open: bool,
    /// Hides all Board sections together, leaving one navigation row.
    pub board_folded: bool,
}

impl Folds {
    /// The folds as the person last left them; none when nothing was kept or what was kept does not read.
    pub fn load() -> Folds {
        nexus_desktop_services::paths::sidebar_folds()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    }
}

/// The "Snoozed" or "Settled" group `label` names, as `Folds::open_aside` keeps it.
pub fn aside(label: &str) -> Option<Aside> {
    [Aside::Snoozed, Aside::Settled]
        .into_iter()
        .find(|group| group.label() == label)
}

impl Sidebar {
    /// The folds as this sidebar holds them now.
    fn folds(&self) -> Folds {
        Folds {
            projects: self.folded_projects.iter().cloned().collect(),
            plain_projects: self.folded_plain_projects.iter().cloned().collect(),
            sections: self.folded_sections.iter().cloned().collect(),
            project_show_all: self.project_show_all.iter().cloned().collect(),
            section_show_all: self.section_show_all.iter().cloned().collect(),
            open_aside: self.open_aside.iter().map(|group| group.label().to_string()).collect(),
            archived_open: self.archived_open,
            board_folded: self.board_folded,
        }
    }

    /// Put these folds on a sidebar just made, drawn at rest: nothing folds or opens as the app starts.
    pub fn apply_folds(&mut self, folds: &Folds) {
        self.folded_projects = folds.projects.iter().cloned().collect();
        self.folded_plain_projects = folds.plain_projects.iter().cloned().collect();
        self.folded_sections = folds.sections.iter().cloned().collect();
        self.project_show_all = folds.project_show_all.iter().cloned().collect();
        self.section_show_all = folds.section_show_all.iter().cloned().collect();
        self.open_aside = folds.open_aside.iter().filter_map(|label| aside(label)).collect();
        self.archived_open = folds.archived_open;
        self.board_folded = folds.board_folded;
        self.archived_fold_motion = Transition::settled(if folds.archived_open { 1. } else { 0. });
    }
}

impl Sidebar {
    pub fn toggle_board_group(&mut self, cx: &mut gpui_kit::Context<Sidebar>) {
        self.board_folded = !self.board_folded;
        self.save_folds();
        cx.notify();
    }

    /// Keep the folds for the next start, when they changed since they were last kept.
    pub fn save_folds(&mut self) {
        let folds = self.folds();
        if folds == self.saved_folds {
            return;
        }
        match serde_json::to_value(&folds) {
            Ok(value) => nexus_desktop_services::paths::save_sidebar_folds(value),
            Err(error) => log::warn!("sidebar folds: {error}"),
        }
        self.saved_folds = folds;
    }

    /// Projects `ids` left the list (`project_delete.rs`): drop their fold, so the kept folds name no project that is
    /// gone, and their expanded list and motion. A project added again later starts unfolded.
    pub fn forget_projects(&mut self, ids: &[String], cx: &mut gpui_kit::Context<Sidebar>) {
        for id in ids {
            self.set_project_fold(id, false, cx);
            self.project_show_all.remove(id);
            self.project_fold_motion.remove(id);
            self.project_hover_motion.remove(id);
        }
        self.save_folds();
    }
}

#[cfg(test)]
mod tests {
    use super::{Aside, Folds, aside};
    use nexus_desktop_services::paths::{self, IsolatedAppSettings};

    #[test]
    fn nothing_kept_reads_as_nothing_folded() {
        let _settings = IsolatedAppSettings::new();
        assert_eq!(Folds::load(), Folds::default());
    }

    #[test]
    fn board_disclosure_round_trips_independently_of_the_other_groups() {
        let _settings = IsolatedAppSettings::new();
        paths::save_sidebar_folds(serde_json::json!({"projects":["p"]}));
        let mut folds = Folds::load();
        assert!(!folds.board_folded);
        folds.board_folded = true;
        paths::save_sidebar_folds(serde_json::to_value(&folds).expect("folds"));
        assert_eq!(Folds::load(), folds);
        assert!(folds.projects.contains("p"));
    }

    #[test]
    fn a_field_this_version_does_not_know_does_not_lose_the_folds() {
        let _settings = IsolatedAppSettings::new();
        paths::save_sidebar_folds(serde_json::json!({
            "projects": ["p"],
            "openAside": ["Settled", "Later"],
            "unknown": true,
        }));
        let folds = Folds::load();
        assert!(folds.projects.contains("p"));
        assert!(folds.sections.is_empty(), "a missing field is empty");
        // A group this version does not know stays shut.
        assert_eq!(aside("Settled"), Some(Aside::Settled));
        assert_eq!(aside("Later"), None);
    }
}
