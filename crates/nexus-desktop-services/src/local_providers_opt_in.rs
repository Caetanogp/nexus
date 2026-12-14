use gpui_kit::{App, Global};
#[cfg(any(test, feature = "test-support"))]
use nexus_workbench::provider::LocalProviders;
use nexus_workbench::provider::LocalProvidersOptIn;
use std::sync::Arc;

struct OptIn(LocalProvidersOptIn);
impl Global for OptIn {}

pub fn start(cx: &mut App) {
    install(cx, from_env());
}

pub fn install(cx: &mut App, mode: LocalProvidersOptIn) {
    cx.set_global(OptIn(mode));
}

pub fn get(cx: &App) -> &LocalProvidersOptIn {
    cx.try_global::<OptIn>()
        .map_or(&LocalProvidersOptIn::Disabled, |opt_in| &opt_in.0)
}

pub fn from_env() -> LocalProvidersOptIn {
    LocalProvidersOptIn::from_env(|| Arc::new(nexus_desktop_core::provider_keys::OsProviderKeys))
}

#[cfg(any(test, feature = "test-support"))]
pub fn enabled_for_test() -> LocalProvidersOptIn {
    LocalProvidersOptIn::Enabled(LocalProviders {
        keys: Arc::new(nexus_desktop_core::provider_keys::OsProviderKeys),
    })
}
