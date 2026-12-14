//! The sidebar's folds, kept across restarts (`sidebarFolds` in this build's settings, `paths::sidebar_folds`): the
//! projects, plain projects and sections the person folded, the lists they expanded past five rows ("Show N more"),
//! and the "Snoozed", "Settled" and "Archived" groups they opened. The sidebar reads them when it is made and writes
//! them whenever one changes (`Sidebar::save_folds`). The Team section keeps its own (`team_presence.rs`), and the
//! sidebar's own open or shut is `sidebarOpen` (`paths::sidebar_open`). What is kept, its reading and its writing are
//! the sidebar crate's (`crates/nexus-desktop-sidebar/src/folds.rs`); the drawn-sidebar tests stay here.

#[cfg(test)]
#[path = "sidebar_folds_tests.rs"]
mod tests;
