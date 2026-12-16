//! What a Code session's transcript shows while the reader is scrolled up from its end: the jump-to-latest button's
//! count of what arrived meanwhile (`nexus_desktop_code_view::scrollback`). No prompt is pinned over the transcript.

pub(super) use nexus_desktop_code_view::scrollback::jump_face;

#[cfg(test)]
#[path = "code_scrollback_tests.rs"]
mod tests;
