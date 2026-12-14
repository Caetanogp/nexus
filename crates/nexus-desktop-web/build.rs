//! Tells the web code where CEF's resources are for development runs (`NEXUS_CEF_RESOURCES`, read in `lib.rs`):
//! `cef-dll-sys` downloads CEF's binary distribution under `CEF_PATH`. The app's build script adds `libcef`'s folder to
//! the binary's library path. A shipped build finds both beside the binary instead.

use std::path::{Path, PathBuf};

// `cef_dirs`: where `libcef` and its resources are, shared with the app's build script.
include!("../../build/cef.rs");

fn main() {
    if let Some((_, resources)) = cef_dirs() {
        println!("cargo::rustc-env=NEXUS_CEF_RESOURCES={}", resources.display());
    }
}
