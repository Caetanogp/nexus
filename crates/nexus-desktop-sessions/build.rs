//! `NEXUS_HOST_VERSION` for `machines.rs`: the desktop app's version plus the git short sha, as nexus-host's build.rs
//! makes it. A server's host says this version in its hello. The version is `NEXUS_DESKTOP_BUILD_VERSION`, which the
//! release sets for the app and its host alike, else `version` in `apps/desktop/Cargo.toml`.

// git runs at build time, not in the app: the console rule is not for it.
#![allow(clippy::disallowed_methods)]

// `factory_version`: the git short sha every Nexus binary carries. It brings `Path` and `PathBuf`.
include!("../../build/version.rs");

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let app = manifest.join("../../apps/desktop/Cargo.toml");
    println!("cargo::rerun-if-changed={}", app.display());
    let (_, factory) = factory_version(&manifest.join("../nexus-client"));
    let sha = factory.split_once('+').map(|(_, sha)| sha.to_string());
    println!("cargo::rerun-if-env-changed=NEXUS_DESKTOP_BUILD_VERSION");
    let semver = match std::env::var("NEXUS_DESKTOP_BUILD_VERSION") {
        Ok(version) if !version.trim().is_empty() => version.trim().to_string(),
        _ => app_version(&app),
    };
    let version = match sha {
        Some(sha) => format!("{semver}+{sha}"),
        None => semver,
    };
    println!("cargo::rustc-env=NEXUS_HOST_VERSION={version}");
}

/// `version` under `[package]` in the app's Cargo.toml, which the release bumps.
fn app_version(manifest: &Path) -> String {
    let text = std::fs::read_to_string(manifest).expect("the desktop app's Cargo.toml");
    text.lines()
        .skip_while(|line| line.trim() != "[package]")
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "version").then(|| value.trim().trim_matches('"').to_string())
        })
        .expect("the desktop app's [package] version")
}
