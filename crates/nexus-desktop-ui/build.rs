//! Stages the logos `src/assets.rs` embeds with `held!` (`held_assets`, shared with the desktop app's build script),
//! and writes the palette's colours from `tokens/palette.json` (`tokens/generate.rs`).

use std::path::{Path, PathBuf};

include!("../../build/held.rs");

#[path = "tokens/generate.rs"]
mod generate;

fn main() {
    held_assets(&["src/assets.rs"], "../../apps/desktop/assets");
    palette_tokens();
}

fn palette_tokens() {
    for source in ["tokens/palette.json", "tokens/generate.rs"] {
        println!("cargo::rerun-if-changed={source}");
    }
    let json = std::fs::read_to_string("tokens/palette.json").expect("read tokens/palette.json");
    let rust = generate::generate(&json).unwrap_or_else(|e| panic!("{e}"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(out.join("palette_tokens.rs"), rust).expect("write palette_tokens.rs");
}
