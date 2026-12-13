//! The sidebar's folds, kept across restarts (`sidebarFolds` in this build's settings, `paths::sidebar_folds`): the
//! projects, plain projects and sections the person folded, the lists they expanded past five rows ("Show N more"),
//! and the "Snoozed", "Settled" and "Archived" groups they opened. The sidebar reads them when it is made and writes
//! them whenever one changes ([`Sidebar::save_folds`]). The Team section keeps its own (`team_presence.rs`), and the
//! sidebar's own open or shut is `sidebarOpen` (`paths::sidebar_open`). What is kept, and its reading, is the sidebar
//! crate's (`crates/nexus-desktop-sidebar/src/folds.rs`).

use super::folder_motion::Transition;
use super::sidebar::Sidebar;
pub(super) use nexus_desktop_sidebar::folds::Folds;
use nexus_desktop_sidebar::folds::aside;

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
        }
    }

    /// Put these folds on a sidebar just made, drawn at rest: nothing folds or opens as the app starts.
    pub(super) fn apply_folds(&mut self, folds: &Folds) {
        self.folded_projects = folds.projects.iter().cloned().collect();
        self.folded_plain_projects = folds.plain_projects.iter().cloned().collect();
        self.folded_sections = folds.sections.iter().cloned().collect();
        self.project_show_all = folds.project_show_all.iter().cloned().collect();
        self.section_show_all = folds.section_show_all.iter().cloned().collect();
        self.open_aside = folds.open_aside.iter().filter_map(|label| aside(label)).collect();
        self.archived_open = folds.archived_open;
        self.archived_fold_motion = Transition::settled(if folds.archived_open { 1. } else { 0. });
    }
}

impl Sidebar {
    /// Keep the folds for the next start, when they changed since they were last kept.
    pub(super) fn save_folds(&mut self) {
        let folds = self.folds();
        if folds == self.saved_folds {
            return;
        }
        match serde_json::to_value(&folds) {
            Ok(value) => crate::paths::save_sidebar_folds(value),
            Err(error) => log::warn!("sidebar folds: {error}"),
        }
        self.saved_folds = folds;
    }

    /// Projects `ids` left the list (`project_delete.rs`): drop their fold, so the kept folds name no project that is
    /// gone, and their expanded list and motion. A project added again later starts unfolded.
    pub(super) fn forget_projects(&mut self, ids: &[String], cx: &mut gpui_kit::Context<Sidebar>) {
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
#[path = "sidebar_folds_tests.rs"]
mod tests;
