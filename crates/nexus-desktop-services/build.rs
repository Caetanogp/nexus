//! The app's version for `channel.rs` (`apps/desktop/Cargo.toml`, which the release bumps), and an `OUT_DIR` for the
//! tests' stand-in folders (`paths.rs`).

fn main() {
    let manifest = "../../apps/desktop/Cargo.toml";
    println!("cargo:rerun-if-changed={manifest}");
    let text = std::fs::read_to_string(manifest).expect("the desktop app's Cargo.toml");
    let version = text
        .lines()
        .skip_while(|line| line.trim() != "[package]")
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "version").then(|| value.trim().trim_matches('"').to_string())
        })
        .expect("the desktop app's [package] version");
    println!("cargo:rustc-env=NEXUS_DESKTOP_APP_VERSION={version}");
}
