//! The open Code session (`apps/desktop/ARCHITECTURE.md`, step 8). It starts with what the transcript shows while the
//! reader is scrolled up (`scrollback.rs`) and the keys that move from prompt to prompt (`nav.rs`), which reach the
//! app's `CodeView` through [`nav::NavView`]. Then the view's small states (`state.rs`), a jump to an event
//! (`jump.rs`), what the view keeps per turn and message (`answer_files.rs`, `auto_page.rs`, `sent_images.rs`), the
//! cards and helpers it holds (`start_card.rs`, `action_card.rs`, `agent_switch.rs`, `auto_browser.rs`, `cite.rs`),
//! find's state, rules and query (`find.rs`, `find_query.rs`), the subsession cards (`subsession_card`), and the dock
//! (`dock.rs`) with its tool requests and their keys, a request for a secret and a queued message being rewritten
//! (`permission_queue.rs`, `approval_keys.rs`, `secret_card.rs`, `queued_edit.rs`). The view itself is `view.rs`, with
//! find's count (`find_count.rs`) and what find opens to show a match (`find_reveal.rs`). The app's
//! `workspace/code_view.rs` makes the view, draws it and drives it; its files re-export what moved here at the old paths.

pub mod action_card;
pub mod agent_switch;
pub mod answer_files;
pub mod approval_keys;
pub mod auto_browser;
pub mod auto_page;
pub mod cite;
pub mod dock;
pub mod dock_parts;
pub mod find;
pub mod find_count;
pub mod find_query;
pub mod find_reveal;
pub mod implement;
pub mod jump;
pub mod nav;
pub mod permission_queue;
pub mod prompt_stops;
pub mod queued_edit;
pub mod result_bodies;
pub mod result_source;
pub mod rows;
pub mod scrollback;
pub mod secret_card;
pub mod sent_images;
pub mod start_card;
pub mod state;
pub mod subsession_card;
pub mod transcript_parts;
pub mod view;
