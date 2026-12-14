//! What a Code session's find looks for: the typed text and its options (match case, whole word, regular expression),
//! compiled once per keystroke and run on each block's text.
//!
//! The plain, any-case query is the chat's rule (`find_bar.rs`'s `find_ranges`, `nexus_workbench::find::text_ranges`),
//! so with the default options Code find matches what it matched before. Text and query are compared in NFC: a query
//! typed as "é" finds an "é" stored as "e" and a combining accent, and the marks land on the stored text's bytes.
//!
//! The query lives in the code-view crate (`nexus_desktop_code_view::find_query`); this path re-exports it.

pub(crate) use nexus_desktop_code_view::find_query::{FindOptions, Query};
