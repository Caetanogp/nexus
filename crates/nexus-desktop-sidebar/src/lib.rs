//! The sidebar: its view (`view.rs`: the `Sidebar` entity, what it holds and what it asks of its window), which draws
//! through its host (`host.rs`, the app's Workspace), its rows (`rows.rs`), the session tree's rules
//! (`session_tree.rs`), a Gateway project's rows and menu (`gateway_rows.rs`), and the rules for its lists: projects
//! and sections (`project_groups.rs`, `project_list.rs`, `session_sections.rs`), session order and paging
//! (`session_order.rs`, `sessions_list.rs`), and where a dragged session lands (`session_drop.rs`,
//! `session_drag_machine.rs`, `drag_edge.rs`). Also its kept folds (`folds.rs`), the edge cue (`edge_cue.rs`), its ask
//! to bring a new head into view (`reveal.rs`), select mode's picks (`picked.rs`), the More menu (`more.rs`), the
//! usage card's view (`usage_card.rs`), and the find field (`filter.rs`), and the section rows that New session's chip and the session menu share (`section_pick.rs`). The app's `workspace/sidebar*.rs` draw the panel from the window's data and re-export what
//! moved here at the old paths.

pub mod drag_edge;
pub mod edge_cue;
pub mod filter;
pub mod folds;
pub mod gateway_rows;
pub mod hold;
pub mod host;
pub mod more;
pub mod picked;
pub mod project_drag;
pub mod project_groups;
pub mod project_list;
pub mod reveal;
pub mod rows;
pub mod section_pick;
pub mod session_drag;
pub mod session_drag_machine;
pub mod session_drop;
pub mod session_order;
pub mod session_sections;
pub mod session_tree;
pub mod sessions_list;
#[cfg(test)]
mod test_session;
pub mod usage_card;
pub mod view;
