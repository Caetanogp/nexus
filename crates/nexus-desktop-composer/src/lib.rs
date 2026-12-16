//! The composer: the prompt box's state, its view and its cached drawing, the model panel's state, and the rules for
//! the strip under the box. What it draws comes from its host (the app's `Workspace::render_composer`), so nothing here
//! names a window type.

pub mod answer_footer;
pub mod artifact_chip_menu;
pub mod attachment_chips;
pub mod cache;
pub mod file_card;
mod frame;
pub mod marks;
pub mod mention;
pub mod menu;
pub mod message_actions;
pub mod message_editor;
pub mod message_versions;
pub mod parked_draft;
mod passing_note;
pub mod picker;
pub mod sent_files;
pub mod slash_menu;
pub mod status_marks;
pub mod strip;
pub mod text_keys;
pub mod tool_input;
pub mod tool_rows;
pub mod transcript;
pub mod transcript_block;
pub mod transcript_lines;
pub mod user_message;

pub use frame::{ComposerEvent, ComposerFrame, ComposerLayout, ComposerState, ComposerView};
pub use passing_note::PASSING_NOTE_FOR;

/// The composer's placeholder when nothing better is suggested.
pub const PLACEHOLDER: &str = "Build anything, / for skills, @ for context";

/// A row of the model panel: an agent and its model.
pub type LaunchRow = nexus_desktop_models::code_picker::Row<nexus_workbench::event::SessionAgent>;
