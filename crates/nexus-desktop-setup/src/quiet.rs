//! The two small parts a note uses around a setup line: the link at its end that goes to the fix ("Pick a project ›"),
//! and the quiet line for what nobody in the app can fix ("This Gateway can't share sessions yet.").

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{FixKey, Fixer, SetupLine, Tone};
use nexus_desktop_ui::palette::Palette;

/// The link lives in the ui crate; this path keeps it where it was.
pub use nexus_desktop_ui::note_link::link;

/// A line nobody in the app can fix: its icon (info, or a lock for a managed setting) and quiet text, no button.
pub fn info_line(
    key: impl Into<FixKey>,
    icon: Lucide,
    what: impl Into<SharedString>,
    palette: Palette,
    cx: &App,
) -> Stateful<Div> {
    // An info line runs no fix, so its fixer does nothing.
    let fixer = Fixer::new(None, |_, _, _, _| {});
    SetupLine::new(key, icon, what)
        .tone(Tone::Info)
        .render(&fixer, palette, cx)
}
