//! The build's version, and what only development builds show, such as the Gateway field at sign-in.

/// This build's version: `NEXUS_DESKTOP_BUILD_VERSION` when the release set it, else the app's Cargo.toml (`build.rs`).
pub const VERSION: &str = match option_env!("NEXUS_DESKTOP_BUILD_VERSION") {
    Some(version) => version,
    None => env!("NEXUS_DESKTOP_APP_VERSION"),
};

/// Whether the release pipeline built this (it sets `NEXUS_DESKTOP_BUILD_VERSION`). A build from source never sends
/// usage data (PRIVACY.md).
pub const RELEASE_BUILD: bool = option_env!("NEXUS_DESKTOP_BUILD_VERSION").is_some();

/// Whether sign-in offers a Gateway field: development builds only.
pub fn gateway_editable() -> bool {
    cfg!(debug_assertions)
}
