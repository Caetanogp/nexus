//! Stages the logos `src/assets.rs` embeds with `held!` (`held_assets`, shared with the desktop app's build script).

use std::path::{Path, PathBuf};

include!("../../build/held.rs");

fn main() {
    held_assets(&["src/assets.rs"], "../../apps/desktop/assets");
}
