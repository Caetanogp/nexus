//! The bottom panel's layout, kept per project on this device: whether it shows, whether it is maximized, and its
//! height. Plain data, no UI, so the tests below check every transition directly. The file is
//! `nexus-desktop-gpui/bottom-panel.json` in this build's data folder, as the Library's layout is (`library_layout.rs`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The panel's room is never less than this, and it leaves the session at least this much above it.
pub(super) const LEAST: f32 = 120.;

/// Whether the panel shows, and how.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::workspace) enum Show {
    #[default]
    Hidden,
    Shown,
    /// Over the whole workspace, under its head.
    Maximized,
}

/// One project's layout. The default is what Reset Layout restores.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(in crate::workspace) struct Layout {
    pub show: Show,
    /// The height the person dragged the top edge to; None is a third of the room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
}

impl Layout {
    /// ⌃`: show it, or hide it. Hidden while maximized, it comes back at its own height.
    pub(super) fn toggled(self) -> Layout {
        let show = match self.show {
            Show::Hidden => Show::Shown,
            Show::Shown | Show::Maximized => Show::Hidden,
        };
        Layout { show, ..self }
    }

    /// ⇧⌃`: maximize it, showing it first, or put it back at its own height.
    pub(super) fn maximize_toggled(self) -> Layout {
        let show = match self.show {
            Show::Hidden | Show::Shown => Show::Maximized,
            Show::Maximized => Show::Shown,
        };
        Layout { show, ..self }
    }

    /// The top edge dragged to `height`: it shows at that height.
    pub(super) fn resized(self, height: f32) -> Layout {
        Layout {
            show: Show::Shown,
            height: Some(height),
        }
    }

    pub(super) fn visible(self) -> bool {
        match self.show {
            Show::Hidden => false,
            Show::Shown | Show::Maximized => true,
        }
    }

    pub(super) fn maximized(self) -> bool {
        match self.show {
            Show::Maximized => true,
            Show::Hidden | Show::Shown => false,
        }
    }
}

/// The panel's height in `room` px (the workspace under its head): `preferred`, else a third, kept between
/// [`LEAST`] and what leaves the session [`LEAST`].
pub(super) fn height(room: f32, preferred: Option<f32>) -> f32 {
    let room = room.max(0.);
    let least = LEAST.min(room);
    let most = (room - LEAST).max(least);
    preferred.unwrap_or(room / 3.).clamp(least, most).round()
}

/// Every project's layout, by project id ("" for screens with no project), and the file they are kept in. A project
/// with no entry has the default layout.
#[derive(Default)]
pub(super) struct Layouts {
    saved: BTreeMap<String, Layout>,
    file: Option<PathBuf>,
}

impl Layouts {
    /// The layouts saved on this device.
    pub(super) fn load() -> Layouts {
        let file = crate::paths::own_data_dir().map(|dir| dir.join("bottom-panel.json"));
        Layouts {
            saved: file.as_deref().map(load_at).unwrap_or_default(),
            file,
        }
    }

    pub(super) fn get(&self, project: &str) -> Layout {
        self.saved.get(project).copied().unwrap_or_default()
    }

    /// Keep `layout` for `project`. Whether it changed. A default layout is kept as no entry, as Reset leaves it.
    pub(super) fn set(&mut self, project: &str, layout: Layout) -> bool {
        if self.get(project) == layout {
            return false;
        }
        if layout == Layout::default() {
            self.saved.remove(project);
        } else {
            self.saved.insert(project.to_string(), layout);
        }
        true
    }

    /// View › Reset Layout: the project's layout goes, and the default stands. Whether it had one.
    pub(super) fn reset(&mut self, project: &str) -> bool {
        self.saved.remove(project).is_some()
    }

    /// What to write, and where: None when this device has no data folder.
    pub(super) fn snapshot(&self) -> Option<(PathBuf, BTreeMap<String, Layout>)> {
        Some((self.file.clone()?, self.saved.clone()))
    }
}

fn load_at(file: &Path) -> BTreeMap<String, Layout> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(super) fn save_at(file: &Path, saved: &BTreeMap<String, Layout>) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(saved).map_err(|error| error.to_string())?;
    nexus_desktop_core::atomic_file::write_atomic(file, &bytes).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDDEN: Layout = Layout {
        show: Show::Hidden,
        height: None,
    };

    fn with(show: Show) -> Layout {
        Layout {
            show,
            height: Some(300.),
        }
    }

    #[test]
    fn toggle_shows_a_hidden_panel_and_hides_a_shown_one() {
        assert_eq!(with(Show::Hidden).toggled(), with(Show::Shown));
        assert_eq!(with(Show::Shown).toggled(), with(Show::Hidden));
    }

    #[test]
    fn toggle_while_maximized_hides_and_the_next_show_is_its_own_height() {
        let hidden = with(Show::Maximized).toggled();
        assert_eq!(hidden, with(Show::Hidden));
        assert_eq!(hidden.toggled(), with(Show::Shown));
    }

    #[test]
    fn maximize_shows_a_hidden_panel_maximized() {
        assert_eq!(with(Show::Hidden).maximize_toggled(), with(Show::Maximized));
    }

    #[test]
    fn maximize_toggles_between_its_height_and_the_whole_workspace() {
        assert_eq!(with(Show::Shown).maximize_toggled(), with(Show::Maximized));
        assert_eq!(with(Show::Maximized).maximize_toggled(), with(Show::Shown));
    }

    #[test]
    fn the_top_edge_sets_the_height() {
        assert_eq!(
            HIDDEN.resized(250.),
            Layout {
                show: Show::Shown,
                height: Some(250.)
            }
        );
    }

    #[test]
    fn visible_and_maximized_name_every_state() {
        assert_eq!(
            [Show::Hidden, Show::Shown, Show::Maximized].map(|show| (with(show).visible(), with(show).maximized())),
            [(false, false), (true, false), (true, true)]
        );
    }

    #[test]
    fn height_is_a_third_by_default_and_leaves_the_session_room() {
        assert_eq!(height(900., None), 300.);
        // Dragged past either end: at least 120, and the session keeps 120.
        assert_eq!(height(900., Some(40.)), 120.);
        assert_eq!(height(900., Some(880.)), 780.);
        // A window too short for both: the panel keeps what there is.
        assert_eq!(height(200., None), 120.);
        assert_eq!(height(90., Some(500.)), 90.);
        assert_eq!(height(0., None), 0.);
    }

    #[test]
    fn a_project_with_no_entry_has_the_default_and_reset_returns_to_it() {
        let mut layouts = Layouts::default();
        assert_eq!(layouts.get("p1"), Layout::default());
        assert!(layouts.set("p1", with(Show::Shown)));
        assert!(!layouts.set("p1", with(Show::Shown)), "the same layout is no change");
        assert_eq!(layouts.get("p1"), with(Show::Shown));
        assert_eq!(layouts.get("p2"), Layout::default(), "each project has its own");
        assert!(layouts.reset("p1"));
        assert_eq!(layouts.get("p1"), Layout::default());
        assert!(!layouts.reset("p1"), "nothing left to reset");
        // Setting the default is the same as no entry.
        layouts.set("p2", with(Show::Shown));
        layouts.set("p2", Layout::default());
        assert!(!layouts.reset("p2"));
    }

    #[test]
    fn saved_layouts_read_back_and_a_bad_file_reads_as_none() {
        let dir = std::env::temp_dir().join(format!("bottom-panel-{}", std::process::id()));
        let file = dir.join("nested").join("bottom-panel.json");
        assert!(load_at(&file).is_empty());
        let mut saved = BTreeMap::new();
        saved.insert("p1".to_string(), with(Show::Maximized));
        saved.insert(String::new(), HIDDEN.resized(200.));
        save_at(&file, &saved).unwrap();
        assert_eq!(load_at(&file), saved);
        std::fs::write(&file, "not json").unwrap();
        assert!(load_at(&file).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
