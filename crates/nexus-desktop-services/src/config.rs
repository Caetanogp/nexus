//! The app's `NEXUS_*` environment settings, one typed accessor each.
//!
//! Every accessor reads the environment when it is called, with the parsing and default its call site had before,
//! so a test that sets a variable at run time and code that reads it at one moment both behave as they did.
//! New settings go here; a view or a feature does not call `std::env::var("NEXUS_...")` itself.
//! Settings are moved here a batch at a time: [`NAMES`] lists the ones that are.

// Some settings are read on one platform or in one kind of build only.
#![allow(dead_code)]

use std::ffi::OsString;

const CANON_KEYS: &str = "NEXUS_DESKTOP_CANON_KEYS";
const CANON_TRANSCRIPT_ACTIONS: &str = "NEXUS_DESKTOP_CANON_TRANSCRIPT_ACTIONS";
const CEF_OZONE: &str = "NEXUS_CEF_OZONE";
const CEF_SANDBOX: &str = "NEXUS_CEF_SANDBOX";
// Debug builds only, so a release binary does not even hold the name.
#[cfg(debug_assertions)]
const DEBUG_DRIVER: &str = "NEXUS_DEBUG_DRIVER";
const DESKTOP_APP_ID: &str = "NEXUS_DESKTOP_APP_ID";
const DESKTOP_BOTTOM_PANEL: &str = "NEXUS_DESKTOP_BOTTOM_PANEL";
const DESKTOP_GUEST: &str = "NEXUS_DESKTOP_GUEST";
const DESKTOP_GUEST_TURNSTILE_TOKEN: &str = "NEXUS_DESKTOP_GUEST_TURNSTILE_TOKEN";
const DESKTOP_LOCAL_ACP: &str = "NEXUS_DESKTOP_LOCAL_ACP";
const DESKTOP_IDE_BETA: &str = "NEXUS_DESKTOP_IDE_BETA";
const DESKTOP_KEYCHAIN_SERVICE: &str = "NEXUS_DESKTOP_KEYCHAIN_SERVICE";
const DESKTOP_RECORD: &str = "NEXUS_DESKTOP_RECORD";
const FROST_PREVIEW: &str = "NEXUS_FROST_PREVIEW";
const GPUI_UPDATE: &str = "NEXUS_GPUI_UPDATE";
const GPUI_UPDATE_RELEASE: &str = "NEXUS_GPUI_UPDATE_RELEASE";
const GPUI_UPDATE_VERSION: &str = "NEXUS_GPUI_UPDATE_VERSION";
const GPUI_WINDOWS: &str = "NEXUS_GPUI_WINDOWS";
const LAYOUT_DUMP: &str = "NEXUS_LAYOUT_DUMP";
const LOG: &str = "NEXUS_LOG";
const MEASURE_KEY: &str = "NEXUS_DESKTOP_MEASURE_KEY";
const MEASURE_PAGE: &str = "NEXUS_DESKTOP_MEASURE_PAGE";
const MEASURE_PAGES: &str = "NEXUS_DESKTOP_MEASURE_PAGES";
const MEASURE_PAGE_DWELL_MS: &str = "NEXUS_DESKTOP_MEASURE_PAGE_DWELL_MS";
const MEASURE_PAGE_HOVER_MS: &str = "NEXUS_DESKTOP_MEASURE_PAGE_HOVER_MS";
const MEASURE_SESSIONS: &str = "NEXUS_DESKTOP_MEASURE_SESSIONS";
const OFFLINE_STRIP: &str = "NEXUS_DESKTOP_OFFLINE_STRIP";
const ONBOARDING: &str = "NEXUS_ONBOARDING";
const OPEN_PAGE: &str = "NEXUS_OPEN_PAGE";
const PHONE_APP_URL: &str = "NEXUS_PHONE_APP_URL";
const RESOURCE_LOG: &str = "NEXUS_RESOURCE_LOG";
pub const RESTARTED: &str = "NEXUS_RESTARTED";
const SERVO_HOST: &str = "NEXUS_SERVO_HOST";
const SHIFT_TAB_MODES: &str = "NEXUS_DESKTOP_SHIFT_TAB_MODES";
const SHOW_FEEDBACK: &str = "NEXUS_DESKTOP_SHOW_FEEDBACK";
const SHOW_PANEL: &str = "NEXUS_DESKTOP_SHOW_PANEL";
const UI_BOTS: &str = "NEXUS_UI_BOTS";
const UI_PROJECT_MEMORY: &str = "NEXUS_UI_PROJECT_MEMORY";
const UPDATES_THIN: &str = "NEXUS_UPDATES_THIN";
const UI_WATCHDOG: &str = "NEXUS_UI_WATCHDOG";
const URL: &str = "NEXUS_URL";
const WEB_CHROME_FLAGS: &str = "NEXUS_WEB_CHROME_FLAGS";
const WEB_CONSOLE: &str = "NEXUS_WEB_CONSOLE";
const WEB_ENGINE: &str = "NEXUS_WEB_ENGINE";
const WEB_FAKE_SCROLL: &str = "NEXUS_WEB_FAKE_SCROLL";
const WEB_FPS: &str = "NEXUS_WEB_FPS";
const WEB_GPU: &str = "NEXUS_WEB_GPU";
pub const WEB_GPU_FD: &str = "NEXUS_WEB_GPU_FD";
pub const WEB_GPU_UUID: &str = "NEXUS_WEB_GPU_UUID";
const WEB_PACED: &str = "NEXUS_WEB_PACED";
const WEB_RESAMPLE: &str = "NEXUS_WEB_RESAMPLE";
const WEB_RING: &str = "NEXUS_WEB_RING";
const WEB_RING_QUEUE: &str = "NEXUS_WEB_RING_QUEUE";
const WEB_SELFTEST: &str = "NEXUS_WEB_SELFTEST";
const WEB_TRACE: &str = "NEXUS_WEB_TRACE";
const WEB_TRACE_FILE: &str = "NEXUS_WEB_TRACE_FILE";
const WEB_URL: &str = "NEXUS_WEB_URL";

/// Every setting read through this module.
pub const NAMES: &[&str] = &[
    CANON_KEYS,
    CANON_TRANSCRIPT_ACTIONS,
    CEF_OZONE,
    CEF_SANDBOX,
    #[cfg(debug_assertions)]
    DEBUG_DRIVER,
    DESKTOP_APP_ID,
    DESKTOP_BOTTOM_PANEL,
    DESKTOP_GUEST,
    DESKTOP_GUEST_TURNSTILE_TOKEN,
    DESKTOP_IDE_BETA,
    DESKTOP_KEYCHAIN_SERVICE,
    DESKTOP_LOCAL_ACP,
    DESKTOP_RECORD,
    FROST_PREVIEW,
    GPUI_UPDATE,
    GPUI_UPDATE_RELEASE,
    GPUI_UPDATE_VERSION,
    GPUI_WINDOWS,
    LAYOUT_DUMP,
    LOG,
    MEASURE_KEY,
    MEASURE_PAGE,
    MEASURE_PAGES,
    MEASURE_PAGE_DWELL_MS,
    MEASURE_PAGE_HOVER_MS,
    MEASURE_SESSIONS,
    OFFLINE_STRIP,
    ONBOARDING,
    OPEN_PAGE,
    PHONE_APP_URL,
    RESTARTED,
    SERVO_HOST,
    SHIFT_TAB_MODES,
    SHOW_FEEDBACK,
    SHOW_PANEL,
    nexus_client::bots::SWITCH,
    UI_BOTS,
    UI_PROJECT_MEMORY,
    UI_WATCHDOG,
    UPDATES_THIN,
    URL,
    WEB_CHROME_FLAGS,
    WEB_CONSOLE,
    WEB_ENGINE,
    WEB_FAKE_SCROLL,
    WEB_FPS,
    WEB_GPU,
    WEB_GPU_FD,
    WEB_GPU_UUID,
    WEB_PACED,
    WEB_RESAMPLE,
    WEB_RING,
    WEB_RING_QUEUE,
    WEB_SELFTEST,
    WEB_TRACE,
    WEB_TRACE_FILE,
    WEB_URL,
];

fn is(name: &str, expected: &str) -> bool {
    std::env::var(name).is_ok_and(|value| value == expected)
}

/// IDE mode is off until the person opts in at launch.
pub fn ide_beta_enabled() -> bool {
    is(DESKTOP_IDE_BETA, "on")
}

/// The bots UI: on in a beta build (`<x.y.z>-beta.<N>`), off in every other build until the person opts in at launch.
/// `NEXUS_UI_BOTS` set to `on`, `1` or `true` turns it on, and `off`, `0` or `false` turns it off, in any build. Off,
/// the app makes no bots model and calls no bot route. On, bots still show only where Gateway serves them for the
/// sign-in ([`bots_override`], `bots_rows::shown`).
pub fn bots_enabled() -> bool {
    bots_ui(std::env::var(UI_BOTS).ok().as_deref(), crate::channel::VERSION)
}

/// [`bots_enabled`] for a `NEXUS_UI_BOTS` value and a build version.
fn bots_ui(value: Option<&str>, version: &str) -> bool {
    nexus_client::bots::switch(value)
        .unwrap_or_else(|| nexus_desktop_updates::Channel::of(version) == Some(nexus_desktop_updates::Channel::Beta))
}

/// The client's bots switch (`NEXUS_BOTS`, [`nexus_client::bots::switch`]): Some(on) overrides Gateway's
/// `features.bots`, None follows it.
pub fn bots_override() -> Option<bool> {
    nexus_client::bots::switch(std::env::var(nexus_client::bots::SWITCH).ok().as_deref())
}

/// A project's shared memory: off in every build until the person opts in at launch with `NEXUS_UI_PROJECT_MEMORY`
/// set to `on`, `1` or `true`. Off, the app syncs no project memory, calls no memory route and binds no session to a
/// project cache.
pub fn project_memory_enabled() -> bool {
    nexus_client::bots::switch(std::env::var(UI_PROJECT_MEMORY).ok().as_deref()).unwrap_or(false)
}

/// The bottom panel holds the terminals only when the person opts in at launch.
pub fn bottom_panel_enabled() -> bool {
    is(DESKTOP_BOTTOM_PANEL, "on")
}

/// A path setting: unset or empty means none.
fn path(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|path| !path.is_empty())
}

// Web views

/// `NEXUS_CEF_SANDBOX=1` asks for the browser engine's sandbox.
pub fn cef_sandbox_on() -> bool {
    is(CEF_SANDBOX, "1")
}

/// The web self-test mode as written (`surface`, `surface-cpu`), if set to valid text.
pub fn web_selftest() -> Option<String> {
    std::env::var(WEB_SELFTEST).ok()
}

/// `NEXUS_WEB_SELFTEST=surface`: the Windows self-test is on.
pub fn web_selftest_is_surface() -> bool {
    is(WEB_SELFTEST, "surface")
}

/// Web tracing in the macOS self-test: set, not empty and not `0`.
pub fn web_trace_unless_off() -> bool {
    std::env::var(WEB_TRACE).is_ok_and(|value| !value.is_empty() && value != "0")
}

/// `NEXUS_WEB_TRACE=1`: web tracing in the host and the Windows self-test.
pub fn web_trace_is_one() -> bool {
    is(WEB_TRACE, "1")
}

/// The file web trace lines are appended to; unset or empty means stderr.
pub fn web_trace_file() -> Option<OsString> {
    path(WEB_TRACE_FILE)
}

/// `NEXUS_WEB_RING_QUEUE=compute`: the frame ring asks for a compute-only queue family.
pub fn web_ring_queue_is_compute() -> bool {
    is(WEB_RING_QUEUE, "compute")
}

/// `NEXUS_WEB_ENGINE=servo`: pages use Servo instead of CEF.
pub fn web_engine_is_servo() -> bool {
    is(WEB_ENGINE, "servo")
}

/// Where `nexus-servo-host` is, when set (even to an empty value).
pub fn servo_host() -> Option<OsString> {
    std::env::var_os(SERVO_HOST)
}

/// Extra `--trace-*` switches for the web engine in a debug build, space separated; empty when unset.
pub fn web_chrome_flags() -> String {
    std::env::var(WEB_CHROME_FLAGS).unwrap_or_default()
}

/// Whether the web console is echoed to stderr: set to anything.
pub fn web_console_on() -> bool {
    std::env::var_os(WEB_CONSOLE).is_some()
}

/// `NEXUS_WEB_PACED`: `0` turns pacing off and `1` on, anything else (or unset) leaves the platform's default.
pub fn web_paced() -> Option<bool> {
    match std::env::var(WEB_PACED).as_deref() {
        Ok("0") => Some(false),
        Ok("1") => Some(true),
        _ => None,
    }
}

/// `NEXUS_WEB_PACED=1`: pages are paced even with CPU frames.
pub fn web_paced_is_one() -> bool {
    is(WEB_PACED, "1")
}

/// `NEXUS_WEB_RESAMPLE=0`: touchpad scrolling is sent as it comes, not resampled.
pub fn web_resample_is_off() -> bool {
    is(WEB_RESAMPLE, "0")
}

/// `NEXUS_WEB_FPS` as written, if set to valid text; the caller parses it.
pub fn web_fps() -> Option<String> {
    std::env::var(WEB_FPS).ok()
}

/// `NEXUS_CEF_OZONE` as written (even empty), if set to valid text: which display backend the engine's processes use.
pub fn cef_ozone() -> Option<String> {
    std::env::var(CEF_OZONE).ok()
}

/// `NEXUS_WEB_FAKE_SCROLL` as written, if set to valid text; the caller parses it.
pub fn web_fake_scroll() -> Option<String> {
    std::env::var(WEB_FAKE_SCROLL).ok()
}

/// `NEXUS_WEB_GPU=1`: pages ask for GPU frames on Linux.
pub fn web_gpu_is_on() -> bool {
    is(WEB_GPU, "1")
}

/// `NEXUS_WEB_RING=0`: the frame ring is turned off.
pub fn web_ring_is_off() -> bool {
    is(WEB_RING, "0")
}

/// The socket descriptor the app passed to the web host, as written, if set to valid text. The app sets it with
/// [`WEB_GPU_FD`].
pub fn web_gpu_fd() -> Option<String> {
    std::env::var(WEB_GPU_FD).ok()
}

/// The app's GPU id the app passed to the web host, as written, if set to valid text. The app sets it with
/// [`WEB_GPU_UUID`].
pub fn web_gpu_uuid() -> Option<String> {
    std::env::var(WEB_GPU_UUID).ok()
}

/// `NEXUS_FROST_PREVIEW=1`: the window stays opaque, for checking the look where nothing blurs.
pub fn frost_preview_is_on() -> bool {
    std::env::var_os(FROST_PREVIEW).is_some_and(|value| value == "1")
}

// Development and checks

/// Where the layout dump is written; unset or empty means no dump.
pub fn layout_dump_path() -> Option<OsString> {
    path(LAYOUT_DUMP)
}

/// `NEXUS_DEBUG_DRIVER=<port>`, in debug builds: the QA driver's loopback port (`services/debug_driver.rs`), as written.
#[cfg(debug_assertions)]
pub fn debug_driver_port() -> Option<String> {
    std::env::var(DEBUG_DRIVER).ok()
}

/// `NEXUS_DESKTOP_RECORD=<seconds>`: record the screen that long after launch.
pub fn record_seconds() -> Option<u64> {
    std::env::var(DESKTOP_RECORD)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
}

/// `NEXUS_UPDATES_THIN=on`: updates download the package without CEF when the feed has one for the installed CEF. Off
/// until thin packages have shipped on the beta.
pub fn thin_updates() -> bool {
    is(UPDATES_THIN, "on")
}

/// `NEXUS_GPUI_UPDATE=ready`: a development build shows an update as ready.
pub fn gpui_update_is_ready() -> bool {
    is(GPUI_UPDATE, "ready")
}

// Identity and diagnostics

/// The launcher identity Linux matches windows by, as written; the caller checks it is usable.
pub fn desktop_app_id() -> Option<String> {
    std::env::var(DESKTOP_APP_ID).ok()
}

/// The keychain service name to use instead of the default, if set to valid text.
pub fn keychain_service() -> Option<String> {
    std::env::var(DESKTOP_KEYCHAIN_SERVICE).ok()
}

/// `NEXUS_UI_WATCHDOG=1`: a release build runs the UI stall watchdog for as long as it runs, not just at launch.
pub fn ui_watchdog_is_on() -> bool {
    is(UI_WATCHDOG, "1")
}

/// `NEXUS_RESOURCE_LOG=0`: the app does not write its resource log (`services/resources.rs`).
pub fn resource_log_is_off() -> bool {
    is(RESOURCE_LOG, "0")
}

// Sign-in and onboarding

/// `NEXUS_ONBOARDING=1` (or `true`): the onboarding flow is shown at launch.
pub fn onboarding_forced() -> bool {
    std::env::var(ONBOARDING).is_ok_and(|value| value == "1" || value == "true")
}

/// A fixed Turnstile token for the guest challenge; unset or blank means none.
pub fn guest_turnstile_token() -> Option<String> {
    std::env::var(DESKTOP_GUEST_TURNSTILE_TOKEN)
        .ok()
        .filter(|token| !token.trim().is_empty())
}

/// `NEXUS_DESKTOP_SHOW_PANEL`: set and not empty opens the panel once launched.
pub fn show_panel_at_launch() -> bool {
    std::env::var(SHOW_PANEL).is_ok_and(|value| !value.is_empty())
}

/// `NEXUS_DESKTOP_SHOW_FEEDBACK`: set and not empty opens the feedback dialog once launched.
pub fn show_feedback_at_launch() -> bool {
    std::env::var(SHOW_FEEDBACK).is_ok_and(|value| !value.is_empty())
}

/// `NEXUS_GPUI_WINDOWS=<n>`: how many windows a debug build opens at start, if it is a number.
pub fn gpui_windows() -> Option<usize> {
    std::env::var(GPUI_WINDOWS)
        .ok()
        .and_then(|count| count.parse::<usize>().ok())
}

/// `NEXUS_GPUI_UPDATE_RELEASE`: the folder the update test reads its release from, if set.
pub fn gpui_update_release() -> Option<OsString> {
    std::env::var_os(GPUI_UPDATE_RELEASE)
}

/// `NEXUS_GPUI_UPDATE_VERSION`: the version the update test expects, if set to valid text.
pub fn gpui_update_version() -> Option<String> {
    std::env::var(GPUI_UPDATE_VERSION).ok()
}

/// `NEXUS_RESTARTED` is set: this copy was started by the running one in its place.
pub fn restarted() -> bool {
    std::env::var_os(RESTARTED).is_some()
}

/// `NEXUS_LOG` as written, if set to valid text: the log filter.
pub fn log_filter() -> Option<String> {
    std::env::var(LOG).ok()
}

/// `NEXUS_DESKTOP_GUEST=on`: guest chat is on.
pub fn guest_chat_is_on() -> bool {
    is(DESKTOP_GUEST, "on")
}

/// `NEXUS_DESKTOP_CANON_KEYS=on`: the canon's new keys are on.
pub fn canon_keys_is_on() -> bool {
    is(CANON_KEYS, "on")
}

/// `NEXUS_DESKTOP_OFFLINE_STRIP=on`: the offline strip is on.
pub fn offline_strip_is_on() -> bool {
    is(OFFLINE_STRIP, "on")
}

/// `NEXUS_DESKTOP_CANON_TRANSCRIPT_ACTIONS=on`: the canon's transcript actions are on.
pub fn canon_transcript_actions_is_on() -> bool {
    is(CANON_TRANSCRIPT_ACTIONS, "on")
}

/// `NEXUS_DESKTOP_SHIFT_TAB_MODES=on`: Shift+Tab cycles permission modes in a Code prompt.
pub fn shift_tab_modes_is_on() -> bool {
    is(SHIFT_TAB_MODES, "on")
}

// Measuring (`npm run measure`)

/// The API key measure signs in with, as written, if set to valid text.
pub fn measure_key() -> Option<String> {
    std::env::var(MEASURE_KEY).ok()
}

/// The two seeded session ids (`<first>,<second>`), as written, if set to valid text.
pub fn measure_sessions() -> Option<String> {
    std::env::var(MEASURE_SESSIONS).ok()
}

/// The seeded page to open, as written, if set to valid text.
pub fn measure_page() -> Option<String> {
    std::env::var(MEASURE_PAGE).ok()
}

/// The page journey (`id@version,...`) as written; empty when unset.
pub fn measure_pages() -> String {
    std::env::var(MEASURE_PAGES).unwrap_or_default()
}

/// Milliseconds the journey rests on each page, if set to a number.
pub fn measure_page_dwell_ms() -> Option<u64> {
    std::env::var(MEASURE_PAGE_DWELL_MS).ok().and_then(|ms| ms.parse().ok())
}

/// Milliseconds the pointer rests on a page's card before the click, if set to a number.
pub fn measure_page_hover_ms() -> Option<u64> {
    std::env::var(MEASURE_PAGE_HOVER_MS).ok().and_then(|ms| ms.parse().ok())
}

/// Local ACP profile setup requires explicit opt-in on Linux.
pub fn local_acp_enabled() -> bool {
    cfg!(target_os = "linux") && std::env::var(DESKTOP_LOCAL_ACP).is_ok_and(|value| value == "1")
}

// Addresses and launch

/// `NEXUS_URL`: the Gateway to use at launch; unset or empty means none.
pub fn gateway_url() -> Option<String> {
    std::env::var(URL).ok().filter(|url| !url.is_empty())
}

/// `NEXUS_UPDATER_STABLE_PUBKEY`, compiled in by the release workflow, not read at run time: the stable feed's update
/// keys, for a build of another channel that also reads the stable feed (`updates.rs`).
pub const UPDATER_STABLE_PUBKEY: Option<&str> = option_env!("NEXUS_UPDATER_STABLE_PUBKEY");

/// `NEXUS_UPDATER_BETA_PUBKEY`, compiled in by the release workflow, not read at run time: the beta feed's update keys,
/// for a build of another channel whose person chose the beta in Settings › App (`updates.rs`).
pub const UPDATER_BETA_PUBKEY: Option<&str> = option_env!("NEXUS_UPDATER_BETA_PUBKEY");

/// `NEXUS_WEB_URL`: an address to open in the Artifacts tab at launch, for trying it on any page; unset or empty means
/// none.
pub fn web_url() -> Option<String> {
    std::env::var(WEB_URL).ok().filter(|url| !url.is_empty())
}

/// `NEXUS_OPEN_PAGE` as written, if set to valid text: the place to open at launch, for checking it without clicking
/// to it (`settings/members`, `code/new`, `inbox`, ...).
pub fn open_page() -> Option<String> {
    std::env::var(OPEN_PAGE).ok()
}

/// `NEXUS_PHONE_APP_URL`: the phone app's connect address, if set to valid text.
pub fn phone_app_url() -> Option<String> {
    std::env::var(PHONE_APP_URL).ok()
}

#[cfg(test)]
mod tests {
    use super::{NAMES, bots_ui};

    #[test]
    fn bots_ui_is_on_in_a_beta_build_and_the_switch_wins() {
        assert!(bots_ui(None, "0.16.0-beta.3"));
        assert!(!bots_ui(None, "0.16.0"));
        assert!(!bots_ui(None, "0.16.0-dev"));
        assert!(!bots_ui(Some("0"), "0.16.0-beta.3"));
        assert!(!bots_ui(Some("off"), "0.16.0-beta.3"));
        assert!(bots_ui(Some("1"), "0.16.0"));
        assert!(bots_ui(Some("on"), "0.16.0-beta.3"));
        assert!(bots_ui(Some("maybe"), "0.16.0-beta.3"));
        assert!(!bots_ui(Some("maybe"), "0.16.0"));
    }

    #[test]
    fn names_are_unique_nexus_settings() {
        let mut seen = std::collections::HashSet::new();
        for name in NAMES {
            assert!(name.starts_with("NEXUS_"), "{name}");
            assert!(seen.insert(*name), "{name} is listed twice");
        }
    }
}
