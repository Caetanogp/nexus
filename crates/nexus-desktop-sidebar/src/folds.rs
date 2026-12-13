//! The sidebar's folds, kept across restarts (`sidebarFolds` in this build's settings, `paths::sidebar_folds`): the
//! projects, plain projects and sections the person folded, the lists they expanded past five rows ("Show N more"),
//! and the "Snoozed", "Settled" and "Archived" groups they opened. The sidebar reads them when it is made and writes
//! them whenever one changes (`Sidebar::save_folds`, the app's
//! `sidebar_folds.rs`). The Team section keeps its own (`team_presence.rs`), and the
//! sidebar's own open or shut is `sidebarOpen` (`paths::sidebar_open`).
use std::collections::BTreeSet;

use nexus_desktop_models::code_sessions::Aside;
use serde::{Deserialize, Serialize};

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
