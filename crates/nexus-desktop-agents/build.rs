//! Sets `cfg(nexus_marks_held)` as the app and the `ui` crate do, so the marks tests (`src/marks_tests.rs`) skip on a
//! build with stand-in logos. It scans the `ui` crate's `assets.rs`; the staged copies are not read here.

use std::path::{Path, PathBuf};

include!("../../build/held.rs");

fn main() {
    held_assets(&["../nexus-desktop-ui/src/assets.rs"], "../../apps/desktop/assets");
}
