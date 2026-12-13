//! The sidebar: for now its rows (`rows.rs`), the session tree's rules (`session_tree.rs`), a Gateway project's rows
//! and menu (`gateway_rows.rs`), and the rules for its lists: projects and sections (`project_groups.rs`,
//! `project_list.rs`, `session_sections.rs`), session order and paging (`session_order.rs`, `sessions_list.rs`), and
//! where a dragged session lands (`session_drop.rs`, `session_drag_machine.rs`). Also the sidebar's kept folds
//! (`folds.rs`), the edge cue's rules (`edge_cue.rs`), its ask to bring a new head into view (`reveal.rs`), select
//! mode's picks (`picked.rs`), the More menu (`more.rs`), and the find field's state and rules (`filter.rs`). The
//! app's `workspace/sidebar*.rs` still hold the sidebar's state and its view, and re-export what moved here at the old
//! paths.

pub mod edge_cue;
pub mod filter;
pub mod folds;
pub mod gateway_rows;
pub mod hold;
pub mod more;
pub mod picked;
pub mod project_drag;
pub mod project_groups;
pub mod project_list;
pub mod reveal;
pub mod rows;
pub mod session_drag;
pub mod session_drag_machine;
pub mod session_drop;
pub mod session_order;
pub mod session_sections;
pub mod session_tree;
pub mod sessions_list;
#[cfg(test)]
mod test_session;
