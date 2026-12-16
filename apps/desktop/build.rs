//! Points the binary at CEF's files for development runs: `cef-dll-sys` downloads CEF's binary distribution under
//! `CEF_PATH` (`.cargo/config.toml`), and the binary needs `libcef` and its resources from there at run time. This
//! finds the folder that holds `libcef` (`build/cef.rs`) and adds it to the binary's library path (rpath); the
//! `nexus-desktop-web` crate's build script tells the web code where its resources are. A shipped build copies CEF next to the binary instead, and finds it there through `$ORIGIN` on
//! Linux and the DLL search order on Windows (`packaging/`). On macOS CEF is a framework the app loads at run time from
//! its bundle (`src/web/mac.rs`), so there is nothing to link or point at here.
//!
//! The Nexus host version this build installs on a server (`NEXUS_HOST_VERSION`) comes from the
//! `nexus-desktop-sessions` crate's build script, next to `machines.rs` that reads it.
//!
//! And it stages the logos the app embeds with `held!` (`held_assets`): a mark that is not in the tree, as in the
//! open-source repo while Legal reviews third-party logos and Nexus's own marks, builds with a generic stand-in.

use std::path::{Path, PathBuf};

// `held_assets`: the logos embedded with `held!`, shared with the `nexus-desktop-ui` crate's build script.
include!("../../build/held.rs");
// `cef_dirs`: where `libcef` and its resources are, shared with the `nexus-desktop-web` crate's build script.
include!("../../build/cef.rs");

fn main() {
    held_assets(
        &["../../crates/nexus-desktop-ui/src/assets.rs", "src/tray.rs"],
        "assets",
    );
    println!("cargo::rerun-if-env-changed=CEF_PATH");
    // A shipped build's `libcef.so` sits beside the binary. `$ORIGIN` comes first, so a package never loads a
    // development copy.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        return;
    }
    let Some((dir, _)) = cef_dirs() else {
        return;
    };
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath,{}", dir.display());
    }
}
