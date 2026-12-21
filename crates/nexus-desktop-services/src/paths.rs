//! Where the app keeps its shared files: the data folder for the identifier `xyz.nexus.desktop`, which an older
//! Nexus install also uses, so both show the same Code sessions. Its `settings.json` is read and written in
//! `services/desktop_settings.rs`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

use serde_json::Value;

const APP_ID: &str = "xyz.nexus.desktop";

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// `path` as a person reads it: under their home folder it starts with `~`.
pub fn shown(path: &std::path::Path) -> String {
    match home().and_then(|home| path.strip_prefix(&home).ok().map(|rest| rest.to_path_buf())) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
    }
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|dir| !dir.is_empty()).map(PathBuf::from)
}

/// The person's own folder of `kind` (data, config or cache), as `resolve` finds it on this OS.
#[cfg(not(any(test, feature = "test-support")))]
pub fn person_dir(kind: impl AsRef<std::path::Path>, resolve: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    let _ = kind;
    resolve()
}

/// In a test, `kind` under [`test_root`]: no test reads or changes the person's own files.
#[cfg(any(test, feature = "test-support"))]
pub fn person_dir(kind: impl AsRef<std::path::Path>, resolve: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    let _ = resolve;
    Some(test_root().join(kind))
}

/// A test process's stand-in for the person's folders: one folder per process under the build's `target/`.
/// The folder is emptied on first use: Windows reuses process ids soon, so a later test process would read an
/// earlier one's files, such as a saved bottom panel layout that opens a real shell.
#[cfg(any(test, feature = "test-support"))]
pub fn test_root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let root = PathBuf::from(env!("OUT_DIR"))
            .join("test-folders")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        root
    })
    .clone()
}

/// The app's data folder: the Code sessions' event log (`workbench.sqlite3`), plan accounts and attachments.
pub fn data_dir() -> Option<PathBuf> {
    person_dir(std::path::Path::new("data").join(APP_ID), || {
        nexus_workbench::accounts::desktop_data_dir(home().as_deref(), &env_dir)
    })
}

/// The custom ACP registry, inside the home folder that the agent sandbox closes.
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
pub(crate) fn local_acp_dir(home: &std::path::Path) -> PathBuf {
    home.join(".nexus").join("local-acp")
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn local_acp_home() -> Option<PathBuf> {
    person_dir("home", home).filter(|home| home.is_absolute())
}

/// This build's own data folder, apart from the shared one: its crash file (`crash.rs`), so neither app takes the
/// other's crash.
pub fn own_data_dir() -> Option<PathBuf> {
    data_dir().and_then(|dir| dir.parent().map(|base| base.join("nexus-desktop-gpui")))
}

/// The Desktop agents' empty CLI config folder.
pub fn agent_cli_config_dir() -> Option<PathBuf> {
    own_data_dir().map(|dir| dir.join(nexus_desktop_core::agent_cli_config::DIR))
}

/// This build's own cache folder (the web engine's profile): nothing there is shared.
pub fn cache_dir() -> PathBuf {
    let base = person_dir("cache", || {
        if cfg!(target_os = "macos") {
            home().map(|home| home.join("Library/Caches"))
        } else if cfg!(windows) {
            env_dir("LOCALAPPDATA")
        } else {
            xdg_cache_dir(env_dir("XDG_CACHE_HOME"), home())
        }
    });
    base.unwrap_or_else(std::env::temp_dir).join("nexus-desktop-gpui")
}

fn xdg_cache_dir(cache_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    cache_home
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| home.join(".cache")))
}

/// This build's own settings, apart from the Nexus app's `settings.json` (`services/desktop_settings.rs`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppSettings {
    /// `system`, `light` or `dark`.
    pub theme: Option<String>,
}

/// Where this build keeps its own settings: `nexus-desktop-gpui/settings.json` in the config folder.
pub fn app_settings_file() -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(file) = TEST_APP_SETTINGS.with_borrow(|dir| dir.as_ref().map(|dir| dir.path().join("settings.json"))) {
        return Some(file);
    }
    let base = person_dir("config", || {
        if cfg!(target_os = "macos") {
            home().map(|home| home.join("Library/Application Support"))
        } else if cfg!(windows) {
            env_dir("APPDATA")
        } else {
            env_dir("XDG_CONFIG_HOME").or_else(|| home().map(|home| home.join(".config")))
        }
    });
    base.map(|base| base.join("nexus-desktop-gpui").join("settings.json"))
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_APP_SETTINGS: std::cell::RefCell<Option<tempfile::TempDir>> = const { std::cell::RefCell::new(None) };
}

#[cfg(any(test, feature = "test-support"))]
/// Keep app settings in a temporary directory for the current test thread.
pub struct IsolatedAppSettings(std::marker::PhantomData<std::rc::Rc<()>>);

#[cfg(any(test, feature = "test-support"))]
impl IsolatedAppSettings {
    pub fn new() -> Self {
        // The ui reads its choices from these files too, not from memory (`ui/saved.rs`).
        crate::ui_saved::install();
        TEST_APP_SETTINGS.with_borrow_mut(|dir| {
            assert!(dir.is_none());
            *dir = Some(tempfile::tempdir().expect("test app settings directory"));
        });
        Self(std::marker::PhantomData)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for IsolatedAppSettings {
    fn drop(&mut self) {
        TEST_APP_SETTINGS.with_borrow_mut(|dir| *dir = None);
    }
}

/// Where this build keeps its prompt stash (`workspace/stash.rs`), beside its settings. The Nexus app keeps its own in
/// its webview's localStorage, which this build cannot read.
pub fn prompt_stash_file() -> Option<PathBuf> {
    app_settings_file().map(|file| file.with_file_name("prompt-stash.json"))
}

/// Where this build keeps when the person last saw each Code session (`workspace/seen.rs`), beside its settings.
pub fn seen_file() -> Option<PathBuf> {
    app_settings_file().map(|file| file.with_file_name("seen.json"))
}

/// Only Nexus session identifiers and credential fingerprints, never agent transcripts or credentials.
pub fn update_recovery_file() -> Option<PathBuf> {
    app_settings_file().map(|file| file.with_file_name("update-recovery.json"))
}

pub fn automatic_updates() -> bool {
    stored_setting("automaticUpdates")
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
}

pub fn save_automatic_updates(enabled: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        stored.insert("automaticUpdates".into(), Value::Bool(enabled));
    })
}

/// The update channel the person chose in Settings › App (`updates.rs`), None when they never chose one.
pub fn update_channel() -> Option<nexus_desktop_updates::ChannelChoice> {
    stored_setting("updateChannel")
        .and_then(|value| value.as_str().and_then(nexus_desktop_updates::ChannelChoice::parse))
}

pub fn save_update_channel(choice: nexus_desktop_updates::ChannelChoice) -> Result<(), String> {
    try_update_app_settings(|stored| {
        stored.insert("updateChannel".into(), Value::String(choice.name().into()));
    })
}

/// Where this build records that the person has read the dictation privacy note (`workspace/mic.rs`), beside its
/// settings. The note shows once per device, as Nexus UI does with `nexus.dictation.notice`.
fn dictation_notice_file() -> Option<PathBuf> {
    app_settings_file().map(|file| file.with_file_name("dictation-notice"))
}

/// Whether the dictation privacy note was already shown on this device.
pub fn dictation_notice_told() -> bool {
    dictation_notice_file().is_some_and(|file| file.exists())
}

/// Records that the dictation privacy note was shown alongside a dictation that listened. A failed write only means
/// the note shows once more.
pub fn mark_dictation_notice_told() {
    if let Some(file) = dictation_notice_file() {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(file, "").ok();
    }
}

/// The microphone dictation uses, as the composer's microphone menu saved it on this computer; None for the system
/// default.
pub fn dictation_microphone() -> Option<crate::microphones::Choice> {
    let value = stored_setting("dictationMicrophone")?;
    Some(crate::microphones::Choice {
        id: value.get("id")?.as_str()?.to_string(),
        name: value.get("name")?.as_str()?.to_string(),
    })
}

/// Save the microphone dictation uses; None goes back to the system default.
pub fn save_dictation_microphone(choice: Option<&crate::microphones::Choice>) -> Result<(), String> {
    try_update_app_settings(|stored| match choice {
        Some(choice) => {
            stored.insert(
                "dictationMicrophone".into(),
                serde_json::json!({ "id": choice.id, "name": choice.name }),
            );
        }
        None => {
            stored.remove("dictationMicrophone");
        }
    })
}

/// Root for private, identity-scoped composer stores. Resolving it performs no I/O.
pub fn composer_drafts_root() -> Option<PathBuf> {
    app_settings_file().and_then(|file| file.parent().map(|dir| dir.join("composer-drafts")))
}

pub fn app_settings() -> AppSettings {
    let Some(text) = app_settings_file().and_then(|file| std::fs::read_to_string(file).ok()) else {
        return AppSettings::default();
    };
    let settings: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    AppSettings {
        theme: settings.get("theme").and_then(Value::as_str).map(String::from),
    }
}

/// Write the settings, keeping fields this version does not know. A failure is logged and answered: the choice still
/// holds until the app quits, and Settings says it was not kept.
pub fn save_app_settings(settings: &AppSettings) -> Result<(), String> {
    try_update_app_settings(|stored| match &settings.theme {
        Some(theme) => {
            stored.insert("theme".into(), Value::String(theme.clone()));
        }
        None => {
            stored.remove("theme");
        }
    })
}

/// The window's transparency (`frost.rs`): `opaque`, `frost`, `glass` or `custom`; None when never chosen.
pub fn transparency() -> Option<String> {
    stored_setting("transparency").and_then(|value| value.as_str().map(String::from))
}

/// The Fine-tune values (`frost::Frost`): see-through and blur, each 0 to 100. A `custom` choice reads them.
pub fn transparency_values() -> (Option<u64>, Option<u64>) {
    let read = |key: &str| stored_setting(key).and_then(|value| value.as_u64());
    (read("transparencySeeThrough"), read("transparencyBlur"))
}

pub fn save_transparency(level: &str, see_through: u8, blur: u8) -> Result<(), String> {
    try_update_app_settings(|stored| {
        stored.insert("transparency".into(), Value::String(level.into()));
        stored.insert("transparencySeeThrough".into(), Value::from(see_through));
        stored.insert("transparencyBlur".into(), Value::from(blur));
    })
}

/// The Gateway picked at sign-in on a development build (`gatewayUrl`); the Nexus app's own is read after it.
pub fn app_gateway_url() -> Option<String> {
    app_settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| settings.get("gatewayUrl")?.as_str().map(String::from))
        .filter(|url| !url.trim().is_empty())
}

pub fn save_app_gateway_url(url: &str) {
    update_app_settings(|stored| {
        stored.insert("gatewayUrl".into(), Value::String(url.to_string()));
    });
}

/// When this app last finished a person's sign-in to `url`, in Unix ms by this computer's clock: "Enable Remote control
/// on this computer?" asks for a recent one. None before the first sign-in this app recorded, or for another Gateway.
pub fn signed_in_at(url: &str) -> Option<i64> {
    let stored = stored_setting("lastSignIn")?;
    (stored.get("url")?.as_str()? == url)
        .then(|| stored.get("at")?.as_i64())
        .flatten()
}

pub fn set_signed_in_at(url: &str, at: i64) {
    update_app_settings(|stored| {
        stored.insert("lastSignIn".into(), serde_json::json!({"url": url, "at": at}));
    });
}

/// A Gateway chosen from Local keeps its saved credential parked across app launches.
pub fn gateway_restore_suppressed(url: &str) -> bool {
    stored_setting("signedOutGateway")
        .and_then(|value| value.as_str().map(|saved| saved == url))
        .unwrap_or(false)
}

pub fn set_gateway_restore_suppressed(url: &str, suppressed: bool) -> Result<(), String> {
    try_update_app_settings(|settings| record_gateway_restore_policy(settings, url, suppressed))
}

fn record_gateway_restore_policy(settings: &mut serde_json::Map<String, Value>, url: &str, suppressed: bool) {
    if suppressed {
        settings.insert("signedOutGateway".into(), Value::String(url.into()));
    } else if settings.get("signedOutGateway").and_then(Value::as_str) == Some(url) {
        settings.remove("signedOutGateway");
    }
}

/// The device's subscription setup hint, independent of organization or session text.
pub fn setup_line() -> nexus_desktop_core::setup_line::State {
    let stored = app_settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    nexus_desktop_core::setup_line::State::read(&stored["setupLine"])
}

pub fn save_setup_line(state: nexus_desktop_core::setup_line::State) {
    update_app_settings(|stored| {
        stored.insert("setupLine".into(), serde_json::to_value(state).unwrap_or(Value::Null));
    });
}

/// How long the person's last cloud starts took, in seconds, oldest first (`cloud/start_steps.rs`).
pub fn cloud_start_times() -> Vec<u64> {
    app_settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| serde_json::from_value(settings.get("cloudStartTimes")?.clone()).ok())
        .unwrap_or_default()
}

pub fn save_cloud_start_times(times: &[u64]) {
    update_app_settings(|stored| {
        stored.insert("cloudStartTimes".into(), times.into());
    });
}

/// The choices remembered for new Code sessions in `org` (`newSession.<org>`), as the Nexus app keeps them per
/// organization (`session-defaults.ts`): the models and their efforts are an organization's policy.
pub fn new_session_defaults(org: &str) -> Value {
    app_settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| settings.get("newSession")?.get(org).cloned())
        .unwrap_or(Value::Null)
}

/// Remember `defaults` as `org`'s new-session choices.
pub fn save_new_session_defaults(org: &str, defaults: Value) {
    update_app_settings(|stored| {
        let orgs = stored
            .entry("newSession")
            .or_insert_with(|| Value::Object(Default::default()));
        if !orgs.is_object() {
            *orgs = Value::Object(Default::default());
        }
        if let Some(orgs) = orgs.as_object_mut() {
            orgs.insert(org.to_string(), defaults);
        }
    });
}

/// The left sidebar's width, as the person last left it (`sidebarWidth`).
pub fn sidebar_width() -> Option<f32> {
    stored_setting("sidebarWidth")
        .and_then(|width| width.as_f64())
        .map(|width| width as f32)
}

pub fn save_sidebar_width(width: f32) {
    update_app_settings(|stored| {
        stored.insert("sidebarWidth".into(), Value::from(width.round() as i64));
    });
}

/// The sidebar's folds as the person last left them (`sidebarFolds`, `workspace/sidebar_folds.rs`). A test keeps them
/// only in settings it isolated (`IsolatedAppSettings`), so no test starts with another's folds.
pub fn sidebar_folds() -> Option<Value> {
    #[cfg(any(test, feature = "test-support"))]
    if !app_settings_isolated() {
        return None;
    }
    stored_setting("sidebarFolds")
}

pub fn save_sidebar_folds(folds: Value) {
    #[cfg(any(test, feature = "test-support"))]
    if !app_settings_isolated() {
        return;
    }
    update_app_settings(|stored| {
        stored.insert("sidebarFolds".into(), folds);
    });
}

/// Whether the left sidebar was open at the last quit (`sidebarOpen`, Cmd+B). Kept as `sidebar_folds` is in a test.
pub fn sidebar_open() -> Option<bool> {
    #[cfg(any(test, feature = "test-support"))]
    if !app_settings_isolated() {
        return None;
    }
    stored_setting("sidebarOpen").and_then(|open| open.as_bool())
}

pub fn save_sidebar_open(open: bool) {
    #[cfg(any(test, feature = "test-support"))]
    if !app_settings_isolated() {
        return;
    }
    update_app_settings(|stored| {
        stored.insert("sidebarOpen".into(), Value::from(open));
    });
}

#[cfg(any(test, feature = "test-support"))]
fn app_settings_isolated() -> bool {
    TEST_APP_SETTINGS.with_borrow(Option::is_some)
}

/// The system's last light or dark the app saw (`lastAppearance`: `dark` or `light`), for `appearance.rs`.
pub fn last_appearance_dark() -> Option<bool> {
    match stored_setting("lastAppearance")?.as_str()? {
        "dark" => Some(true),
        "light" => Some(false),
        _ => None,
    }
}

pub fn save_last_appearance_dark(dark: bool) {
    update_app_settings(|stored| {
        stored.insert(
            "lastAppearance".into(),
            Value::from(if dark { "dark" } else { "light" }),
        );
    });
}

/// Whether a page comment of the page's owner goes to Nexus too (`sendCommentsToNexus`): the comment composer's Send to
/// Nexus check, as the person last left it. Checked until they uncheck it.
pub fn send_comments_to_nexus() -> bool {
    stored_setting("sendCommentsToNexus")
        .and_then(|send| send.as_bool())
        .unwrap_or(true)
}

pub fn save_send_comments_to_nexus(send: bool) {
    update_app_settings(|stored| {
        stored.insert("sendCommentsToNexus".into(), Value::Bool(send));
    });
}

/// The most pages whose comment mode or seen comments the settings keep; past that, some are forgotten (the mode's
/// oldest first).
const COMMENT_PAGES_KEPT: usize = 200;

/// Whether comment mode is on for page `page_id` (`commentModePages`): as the person last left it on that page.
pub fn comment_mode(page_id: &str) -> bool {
    stored_setting("commentModePages")
        .and_then(|pages| {
            pages
                .as_array()
                .map(|pages| pages.iter().any(|page| page.as_str() == Some(page_id)))
        })
        .unwrap_or(false)
}

pub fn save_comment_mode(page_id: &str, on: bool) {
    update_app_settings(|stored| {
        let mut pages: Vec<Value> = stored
            .get("commentModePages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        pages.retain(|page| page.as_str() != Some(page_id));
        if on {
            pages.push(Value::from(page_id));
        }
        let extra = pages.len().saturating_sub(COMMENT_PAGES_KEPT);
        pages.drain(..extra);
        stored.insert("commentModePages".into(), Value::Array(pages));
    });
}

/// When the person last saw page `page_id`'s comments (`commentsSeen`): the newest comment's `createdAt` then.
pub fn comments_seen(page_id: &str) -> Option<String> {
    stored_setting("commentsSeen")?
        .get(page_id)?
        .as_str()
        .map(str::to_string)
}

pub fn save_comments_seen(page_id: &str, at: &str) {
    update_app_settings(|stored| {
        let mut seen = stored
            .get("commentsSeen")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        seen.remove(page_id);
        seen.insert(page_id.into(), Value::from(at));
        while seen.len() > COMMENT_PAGES_KEPT {
            let Some(oldest) = seen.keys().next().cloned() else {
                break;
            };
            seen.remove(&oldest);
        }
        stored.insert("commentsSeen".into(), Value::Object(seen));
    });
}

/// The most subsessions whose "Detach to top level" the settings keep; past that, the oldest are forgotten.
const DETACHED_KEPT: usize = 500;

/// The subsessions the person detached to the top level of the sidebar (`detachedSessions`), by session id.
pub fn detached_sessions() -> std::collections::HashSet<String> {
    stored_setting("detachedSessions")
        .and_then(|ids| {
            ids.as_array()
                .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_string).collect())
        })
        .unwrap_or_default()
}

pub fn save_detached_session(id: &str) {
    update_app_settings(|stored| {
        let mut ids: Vec<Value> = stored
            .get("detachedSessions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        ids.retain(|one| one.as_str() != Some(id));
        ids.push(Value::from(id));
        let extra = ids.len().saturating_sub(DETACHED_KEPT);
        ids.drain(..extra);
        stored.insert("detachedSessions".into(), Value::Array(ids));
    });
}

/// The Code session side pane's width, as the person last left it (`sidePaneWidth`).
pub fn side_pane_width() -> Option<f32> {
    app_settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| settings.get("sidePaneWidth")?.as_f64())
        .map(|width| width as f32)
}

pub fn save_side_pane_width(width: f32) {
    update_app_settings(|stored| {
        stored.insert("sidePaneWidth".into(), Value::from(width.round() as i64));
    });
}

/// The Resources page's session sheet's width, as the person last dragged it (`resourcesSheetWidth`). A file read: call
/// it off the UI thread.
pub fn resources_sheet_width() -> Option<f32> {
    stored_setting("resourcesSheetWidth")
        .and_then(|width| width.as_f64())
        .map(|width| width as f32)
}

pub fn save_resources_sheet_width(width: f32) {
    update_app_settings(|stored| {
        stored.insert("resourcesSheetWidth".into(), Value::from(width.round() as i64));
    });
}

/// Whether crash reports go without asking (`errorReports`, Settings, Appearance): Nexus UI's "Send crash and error
/// reports", kept per computer as the Nexus app keeps it. Off by default: a desktop crash report carries the person's
/// name, email and organization, and the open build is opt-in (PRIVACY.md, "Crash reports"). Nexus UI on
/// the web keeps its own default.
pub fn error_reports() -> bool {
    reports_on(stored_setting("errorReports"))
}

fn reports_on(stored: Option<Value>) -> bool {
    stored.and_then(|on| on.as_bool()).unwrap_or(false)
}

pub fn save_error_reports(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        stored.insert("errorReports".into(), Value::Bool(on));
    })
}

/// The person's "Send usage data" choice (`usageData`, Settings, Privacy), kept per computer. None until they choose.
pub fn usage_data() -> Option<bool> {
    app_settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| settings.get("usageData")?.as_bool())
}

/// Saves the choice and applies it. On: a new install ID. Off: the ID and the day not sent are deleted, and the ID
/// comes back to be shown one last time (PRIVACY.md, "The install ID").
pub fn save_usage_data(on: bool) -> Result<Option<String>, String> {
    try_update_app_settings(|stored| {
        stored.insert("usageData".into(), Value::Bool(on));
    })?;
    apply_usage_data();
    let Some(dir) = own_data_dir() else {
        return Ok(None);
    };
    // Off first, then forgotten: the loop stops before the files go. On: always a fresh ID.
    let forgotten = nexus_desktop_core::daily_active::forget(&dir);
    // The install ID exists only for daily_active, so it is made only while that is on.
    if on && nexus_desktop_core::usage::allowed() && nexus_desktop_core::daily_active::enabled() {
        nexus_desktop_core::daily_active::ensure_install_id(&dir);
        return Ok(None);
    }
    Ok(forgotten)
}

/// Whether to ask the first-start question: `NEXUS_DESKTOP_DAILY_ACTIVE` on, a release build, no choice saved, and no
/// environment variable that turns usage data off (PRIVACY.md: either variable wins, and the app does not ask).
pub fn asks_usage_data() -> bool {
    nexus_desktop_core::daily_active::enabled()
        && crate::channel::RELEASE_BUILD
        && usage_data().is_none()
        && nexus_desktop_core::usage::decide(Some(true), |name| std::env::var(name).ok(), true)
}

/// This install's ID while usage data is on (Settings, Privacy).
pub fn install_id() -> Option<String> {
    own_data_dir().and_then(|dir| nexus_desktop_core::daily_active::install_id(&dir))
}

/// Sets `nexus_desktop_core::usage` from the choice, the environment and the kind of build: at start and on a change.
pub fn apply_usage_data() {
    use nexus_desktop_core::usage;
    usage::set(usage::decide(
        usage_data(),
        |name| std::env::var(name).ok(),
        crate::channel::RELEASE_BUILD,
    ));
}

/// The new session's background (`newSessionBackground`, `workspace/backdrop.rs`), kept per computer.
pub fn new_session_background() -> Option<Value> {
    stored_setting("newSessionBackground")
}

pub fn save_new_session_background(choice: Value) {
    update_app_settings(|stored| {
        stored.insert("newSessionBackground".into(), choice);
    });
}

/// Whether this profile has chosen to open the workspace without an account.
pub fn local_workspace_remembered() -> bool {
    stored_setting("localWorkspace")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

pub fn remember_local_workspace() {
    update_app_settings(|settings| {
        settings.insert("localWorkspace".into(), Value::Bool(true));
    });
}

/// First-run onboarding state saved on this computer.
pub fn onboarding() -> Option<Value> {
    stored_setting("onboarding")
}

pub fn save_onboarding(state: Value) {
    update_app_settings(|stored| {
        stored.insert("onboarding".into(), state);
    });
}

pub fn first_connection() -> Option<Value> {
    stored_setting("firstConnection")
}

pub fn save_first_connection(state: Value) {
    update_app_settings(|stored| {
        stored.insert("firstConnection".into(), state);
    });
}

/// Settings › Appearance's text size (`zoom`): 1 is 100%. The Nexus app keeps its zoom per computer too.
pub fn zoom() -> f32 {
    stored_setting("zoom")
        .and_then(|value| value.as_f64())
        .map(|zoom| zoom as f32)
        .unwrap_or(1.)
}

/// Keep the zoom; 100% removes the key, as the Nexus app does.
pub fn save_zoom(zoom: f32) {
    update_app_settings(|stored| {
        if zoom == 1. {
            stored.remove("zoom");
        } else {
            stored.insert("zoom".into(), Value::from((zoom as f64 * 100.).round() / 100.));
        }
    });
}

/// Settings › Appearance's "Reduce motion" (`reduceMotion`). Off by default.
pub fn reduce_motion() -> bool {
    stored_setting("reduceMotion")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

pub fn save_reduce_motion(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.insert("reduceMotion".into(), Value::Bool(true));
        } else {
            stored.remove("reduceMotion");
        }
    })
}

/// Settings › Appearance's "Nexus sounds" (`assistantSounds`): the soft sounds when the person sends and when Nexus
/// replies (`services/sounds.rs`). On by default; off keeps `false`.
pub fn assistant_sounds() -> bool {
    stored_setting("assistantSounds")
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
}

pub fn save_assistant_sounds(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.remove("assistantSounds");
        } else {
            stored.insert("assistantSounds".into(), Value::Bool(false));
        }
    })
}

/// Settings › Appearance's "Sync theme across devices" (`colourThemeSync`), kept on this computer only. On by default:
/// the colour theme is the account's. Off keeps `false`, and this computer keeps its own choice (`colourTheme`).
pub fn colour_theme_sync() -> bool {
    stored_setting("colourThemeSync")
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
}

pub fn save_colour_theme_sync(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.remove("colourThemeSync");
        } else {
            stored.insert("colourThemeSync".into(), Value::Bool(false));
        }
    })
}

/// This computer's own colour theme record (`{ selected, imported }`), worn while sync is off.
pub fn local_colour_theme() -> Option<Value> {
    stored_setting("colourTheme").filter(Value::is_object)
}

pub fn save_local_colour_theme(record: &Value) -> Result<(), String> {
    try_update_app_settings(|stored| {
        stored.insert("colourTheme".into(), record.clone());
    })
}

/// Settings › Appearance's "Agent logos" (`agentLogos`): each session row shows its agent's mark. On by default; off
/// keeps `false`. Every session row reads it while it draws, so the file is read once and the value is kept in
/// memory; `save_agent_logos` keeps the two the same.
pub fn agent_logos() -> bool {
    match AGENT_LOGOS.load(Ordering::Relaxed) {
        LOGOS_ON => true,
        LOGOS_OFF => false,
        _ => {
            let on = stored_setting("agentLogos")
                .and_then(|value| value.as_bool())
                .unwrap_or(true);
            AGENT_LOGOS.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
            on
        }
    }
}

pub fn save_agent_logos(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.remove("agentLogos");
        } else {
            stored.insert("agentLogos".into(), Value::Bool(false));
        }
    })?;
    AGENT_LOGOS.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
    Ok(())
}

/// `agent_logos`'s value in memory: not read yet, off or on.
static AGENT_LOGOS: AtomicU8 = AtomicU8::new(LOGOS_UNREAD);
const LOGOS_UNREAD: u8 = 0;
const LOGOS_OFF: u8 = 1;
const LOGOS_ON: u8 = 2;

/// Settings › Appearance's "Minimal composer" (`composerStyle`): the composer keeps one line, with where and who in
/// a strip under the box and what waits in a tray over it (`composer_strip.rs`). On by default; off keeps `"classic"`,
/// the box with the text over its toolbar. Every composer reads it while it draws, so the value is kept in memory, as
/// `agent_logos`'s.
pub fn minimal_composer() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(on) = MINIMAL_COMPOSER_HERE.with(std::cell::Cell::get) {
        return on;
    }
    match MINIMAL_COMPOSER.load(Ordering::Relaxed) {
        LOGOS_ON => true,
        LOGOS_OFF => false,
        _ => {
            let on = stored_setting("composerStyle").and_then(|value| value.as_str().map(String::from))
                != Some("classic".into());
            MINIMAL_COMPOSER.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
            on
        }
    }
}

pub fn save_minimal_composer(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.remove("composerStyle");
        } else {
            stored.insert("composerStyle".into(), Value::String("classic".into()));
        }
    })?;
    MINIMAL_COMPOSER.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
    Ok(())
}

/// Tests pick the composer's style in memory only, for their own thread. `cargo test` runs tests as threads of one
/// process, so a process-wide value set by one test showed in the others (nextest runs each in a process of its own).
#[cfg(any(test, feature = "test-support"))]
pub fn set_minimal_composer_in_memory(on: bool) {
    MINIMAL_COMPOSER_HERE.with(|here| here.set(Some(on)));
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The composer's style a test picked on this thread (`set_minimal_composer_in_memory`).
    static MINIMAL_COMPOSER_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `minimal_composer`'s value in memory, in `AGENT_LOGOS`'s states.
static MINIMAL_COMPOSER: AtomicU8 = AtomicU8::new(LOGOS_UNREAD);

/// Settings › Appearance's "Pin the prompt while scrolling" (`pinPrompt`): scrolled up in a session, the prompt the
/// visible part answers stays at the top of the transcript (`code_scrollback.rs`). Off by default; on keeps `true`.
/// The transcript reads it while it draws, so the value is kept in memory, as `agent_logos`'s.
pub fn pin_prompt() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(on) = PIN_PROMPT_HERE.with(std::cell::Cell::get) {
        return on;
    }
    match PIN_PROMPT.load(Ordering::Relaxed) {
        LOGOS_ON => true,
        LOGOS_OFF => false,
        _ => {
            let on = stored_setting("pinPrompt")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            PIN_PROMPT.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
            on
        }
    }
}

pub fn save_pin_prompt(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.insert("pinPrompt".into(), Value::Bool(true));
        } else {
            stored.remove("pinPrompt");
        }
    })?;
    PIN_PROMPT.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
    Ok(())
}

/// Tests turn the pin on or off in memory only, for their own thread, as `set_minimal_composer_in_memory` does.
#[cfg(any(test, feature = "test-support"))]
pub fn set_pin_prompt_in_memory(on: bool) {
    PIN_PROMPT_HERE.with(|here| here.set(Some(on)));
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The pin a test picked on this thread (`set_pin_prompt_in_memory`).
    static PIN_PROMPT_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `pin_prompt`'s value in memory, in `AGENT_LOGOS`'s states.
static PIN_PROMPT: AtomicU8 = AtomicU8::new(LOGOS_UNREAD);

/// Settings › Appearance's "Show team in sidebar" (`sidebarTeam`): the Team section sits above the person row.
/// Off by default; on keeps `true`. The sidebar reads it while it draws, so the value is kept in memory, as
/// `agent_logos`'s.
pub fn sidebar_team() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(on) = SIDEBAR_TEAM_HERE.with(std::cell::Cell::get) {
        return on;
    }
    match SIDEBAR_TEAM.load(Ordering::Relaxed) {
        LOGOS_ON => true,
        LOGOS_OFF => false,
        _ => {
            let on = stored_setting("sidebarTeam")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            SIDEBAR_TEAM.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
            on
        }
    }
}

pub fn save_sidebar_team(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.insert("sidebarTeam".into(), Value::Bool(true));
        } else {
            stored.remove("sidebarTeam");
        }
    })?;
    SIDEBAR_TEAM.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
    Ok(())
}

/// Tests show or hide the Team section in memory only, for their own thread, as `set_pin_prompt_in_memory` does.
#[cfg(any(test, feature = "test-support"))]
pub fn set_sidebar_team_in_memory(on: bool) {
    SIDEBAR_TEAM_HERE.with(|here| here.set(Some(on)));
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The Team switch a test picked on this thread (`set_sidebar_team_in_memory`).
    static SIDEBAR_TEAM_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `sidebar_team`'s value in memory, in `AGENT_LOGOS`'s states.
static SIDEBAR_TEAM: AtomicU8 = AtomicU8::new(LOGOS_UNREAD);

/// Settings › Appearance's "New design" (`newDesign`): the sidebar splits into a rail of tabs (Work, Chat, Inbox,
/// Board, Artifacts) and the list of the tab picked (the app's `sidebar_rail.rs`). Off by default; on keeps `true`.
/// The sidebar reads it while it draws, so the value is kept in memory, as `agent_logos`'s.
pub fn new_design() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(on) = NEW_DESIGN_HERE.with(std::cell::Cell::get) {
        return on;
    }
    match NEW_DESIGN.load(Ordering::Relaxed) {
        LOGOS_ON => true,
        LOGOS_OFF => false,
        _ => {
            let on = stored_setting("newDesign")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            NEW_DESIGN.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
            on
        }
    }
}

pub fn save_new_design(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.insert("newDesign".into(), Value::Bool(true));
        } else {
            stored.remove("newDesign");
        }
    })?;
    NEW_DESIGN.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
    Ok(())
}

/// Tests turn the new design on or off in memory only, for their own thread, as `set_pin_prompt_in_memory` does.
#[cfg(any(test, feature = "test-support"))]
pub fn set_new_design_in_memory(on: bool) {
    NEW_DESIGN_HERE.with(|here| here.set(Some(on)));
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The New design switch a test picked on this thread (`set_new_design_in_memory`).
    static NEW_DESIGN_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `new_design`'s value in memory, in `AGENT_LOGOS`'s states.
static NEW_DESIGN: AtomicU8 = AtomicU8::new(LOGOS_UNREAD);

/// Settings › Appearance's "Section in New session" (`newSessionSection`): New session's where line shows a section
/// chip after the project's, to pick the section the session goes in (`section_chip.rs`). Off by default; on keeps
/// `true`. With it off, a session still goes in a section when started from that section's "+". The where line reads
/// it while it draws, so the value is kept in memory, as `agent_logos`'s.
pub fn new_session_section() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(on) = NEW_SESSION_SECTION_HERE.with(std::cell::Cell::get) {
        return on;
    }
    match NEW_SESSION_SECTION.load(Ordering::Relaxed) {
        LOGOS_ON => true,
        LOGOS_OFF => false,
        _ => {
            let on = stored_setting("newSessionSection")
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            NEW_SESSION_SECTION.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
            on
        }
    }
}

pub fn save_new_session_section(on: bool) -> Result<(), String> {
    try_update_app_settings(|stored| {
        if on {
            stored.insert("newSessionSection".into(), Value::Bool(true));
        } else {
            stored.remove("newSessionSection");
        }
    })?;
    NEW_SESSION_SECTION.store(if on { LOGOS_ON } else { LOGOS_OFF }, Ordering::Relaxed);
    Ok(())
}

/// Tests show or hide New session's section chip in memory only, for their own thread, as `set_pin_prompt_in_memory`
/// does.
#[cfg(any(test, feature = "test-support"))]
pub fn set_new_session_section_in_memory(on: bool) {
    NEW_SESSION_SECTION_HERE.with(|here| here.set(Some(on)));
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The section chip switch a test picked on this thread (`set_new_session_section_in_memory`).
    static NEW_SESSION_SECTION_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `new_session_section`'s value in memory, in `AGENT_LOGOS`'s states.
static NEW_SESSION_SECTION: AtomicU8 = AtomicU8::new(LOGOS_UNREAD);

/// Where the clones of each machine go: `cloneParent.<machine>`, `""` for this computer. The Nexus app keeps the
/// same map in its window's local storage (`clone.ts`, `nexus.wb.cloneParent`), which no other process reads.
const CLONE_PARENT: &str = "cloneParent";

/// The folder the last clone on `machine` (None: this computer) went under, when one was remembered.
pub fn clone_parent(machine: Option<&str>) -> Option<String> {
    saved_parent(stored_setting(CLONE_PARENT).as_ref(), machine)
}

/// Remember `parent` as where `machine`'s next clone goes (`clone.ts` `saveParent`).
pub fn save_clone_parent(machine: Option<&str>, parent: &str) {
    update_app_settings(|stored| remember_parent(stored, machine, parent));
}

fn saved_parent(parents: Option<&Value>, machine: Option<&str>) -> Option<String> {
    parents?
        .get(machine.unwrap_or_default())?
        .as_str()
        .map(str::trim)
        .filter(|parent| !parent.is_empty())
        .map(str::to_string)
}

fn remember_parent(stored: &mut serde_json::Map<String, Value>, machine: Option<&str>, parent: &str) {
    let parents = stored
        .entry(CLONE_PARENT)
        .or_insert_with(|| Value::Object(Default::default()));
    if !parents.is_object() {
        *parents = Value::Object(Default::default());
    }
    if let Some(parents) = parents.as_object_mut() {
        parents.insert(
            machine.unwrap_or_default().to_string(),
            Value::String(parent.trim().to_string()),
        );
    }
}

/// The app window's last place, for the next launch (`lastPlace`, `workspace/last_place.rs`). The Nexus app keeps its
/// own in its window's local storage (`nexus.desktop.lastPath`), which no other process reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LastPlace {
    /// Nexus UI's path: `/app/<org>/<page>`.
    pub path: String,
    /// A chat's title, shown while it opens.
    pub title: Option<String>,
    /// A Code session on a server or a cloud machine, which may be read only after the launch.
    pub machine: bool,
}

const LAST_PLACE: &str = "lastPlace";

pub fn last_place() -> Option<LastPlace> {
    read_last_place(stored_setting(LAST_PLACE).as_ref())
}

pub fn save_last_place(place: &LastPlace) {
    if last_place().as_ref() == Some(place) {
        return;
    }
    update_app_settings(|stored| {
        stored.insert(LAST_PLACE.into(), last_place_value(place));
    });
}

/// Signed out: the next launch opens the home.
pub fn forget_last_place() {
    if stored_setting(LAST_PLACE).is_none() {
        return;
    }
    update_app_settings(|stored| {
        stored.remove(LAST_PLACE);
    });
}

fn read_last_place(value: Option<&Value>) -> Option<LastPlace> {
    let value = value?;
    let path = value.get("path")?.as_str().filter(|path| !path.is_empty())?;
    Some(LastPlace {
        path: path.to_string(),
        title: value.get("title").and_then(Value::as_str).map(str::to_string),
        machine: value.get("machine").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn last_place_value(place: &LastPlace) -> Value {
    let mut value = serde_json::Map::new();
    value.insert("path".into(), Value::String(place.path.clone()));
    if let Some(title) = &place.title {
        value.insert("title".into(), Value::String(title.clone()));
    }
    if place.machine {
        value.insert("machine".into(), Value::Bool(true));
    }
    Value::Object(value)
}

/// Pending diff comments, scoped to Gateway, organization, and person.
pub fn diff_comment_drafts(
    scope: &str,
) -> std::collections::HashMap<String, Vec<nexus_workbench::diff_comment::DiffComment>> {
    read_diff_comment_drafts(stored_setting("diffCommentDrafts").as_ref(), scope)
}

fn read_diff_comment_drafts(
    value: Option<&Value>,
    scope: &str,
) -> std::collections::HashMap<String, Vec<nexus_workbench::diff_comment::DiffComment>> {
    value
        .and_then(|value| value.get(scope))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(thread, value)| {
            let comments: Vec<nexus_workbench::diff_comment::DiffComment> = value
                .as_array()?
                .iter()
                .filter_map(|value| serde_json::from_value(value.clone()).ok())
                .collect();
            (!comments.is_empty()).then(|| (thread.clone(), comments))
        })
        .collect()
}

pub fn save_diff_comment_drafts(
    scope: &str,
    drafts: &std::collections::HashMap<String, Vec<nexus_workbench::diff_comment::DiffComment>>,
) {
    update_app_settings(|stored| {
        let scopes = stored
            .entry("diffCommentDrafts")
            .or_insert_with(|| Value::Object(Default::default()));
        if !scopes.is_object() {
            *scopes = Value::Object(Default::default());
        }
        if let Some(scopes) = scopes.as_object_mut() {
            if drafts.is_empty() {
                scopes.remove(scope);
            } else if let Ok(value) = serde_json::to_value(drafts) {
                scopes.insert(scope.to_string(), value);
            }
        }
    });
}

/// An organization renamed its handle: unsent review comments of Code scope `from` (`<gateway>|<old>`) move to `to`.
/// Comments already kept under `to` stay. A key is `[scope, email]` as JSON (`diff_comments.rs`).
pub fn rename_diff_comment_scope(from: &str, to: &str) {
    if stored_setting("diffCommentDrafts").and_then(|scopes| {
        scopes
            .as_object()
            .map(|scopes| scopes.keys().any(|key| key.contains(from)))
    }) != Some(true)
    {
        return;
    }
    update_app_settings(|stored| {
        let Some(scopes) = stored.get_mut("diffCommentDrafts").and_then(Value::as_object_mut) else {
            return;
        };
        let moves: Vec<(String, String)> = scopes
            .keys()
            .filter_map(|key| {
                let (scope, email) = serde_json::from_str::<(String, String)>(key).ok()?;
                let new = serde_json::to_string(&(to, email)).ok()?;
                (scope == from).then(|| (key.clone(), new))
            })
            .filter(|(_, new)| !scopes.contains_key(new))
            .collect();
        for (old, new) in moves {
            if let Some(value) = scopes.remove(&old) {
                scopes.insert(new, value);
            }
        }
    });
}

/// The side chats this computer keeps for page `page`'s comment threads, as `page_comments_nexus.rs` saved them.
pub fn page_comment_sides(page: &str) -> Option<Value> {
    stored_setting("pageCommentSides").and_then(|pages| pages.get(page).cloned())
}

pub fn save_page_comment_sides(page: &str, sides: Value) {
    update_app_settings(|stored| {
        let pages = stored
            .entry("pageCommentSides")
            .or_insert_with(|| Value::Object(Default::default()));
        if !pages.is_object() {
            *pages = Value::Object(Default::default());
        }
        if let Some(pages) = pages.as_object_mut() {
            pages.insert(page.to_string(), sides);
        }
    });
}

pub(crate) fn stored_setting(key: &str) -> Option<Value> {
    app_settings_file()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|settings| settings.get(key).cloned())
}

/// Read this build's settings file, change it, and write it back, keeping fields this version does not know.
fn update_app_settings(change: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    // Logged by the try: these settings are kept quietly.
    let _ = try_update_app_settings(change);
}

/// [`update_app_settings`], answering why a write failed, for a setting whose row says so.
pub(crate) fn try_update_app_settings(change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<(), String> {
    let Some(file) = app_settings_file() else {
        return Err("This computer has no config folder.".into());
    };
    update_settings_at(&file, change)
}

/// Read the settings file at `file`, change it and write it back. A failed write leaves the file as it was.
fn update_settings_at(
    file: &std::path::Path,
    change: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> Result<(), String> {
    let mut stored: serde_json::Map<String, Value> = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    change(&mut stored);
    // Replace only after the full new value reaches disk. A failed write must not truncate the saved value.
    let written = (|| -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        nexus_desktop_core::atomic_file::write_atomic(file, &serde_json::to_vec_pretty(&Value::Object(stored))?)
    })();
    written.map_err(|error| {
        log::warn!("settings not saved to {}: {error}", file.display());
        format!("Couldn't save it: {error}.")
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn relative_xdg_cache_home_uses_the_default() {
        let home = std::env::temp_dir().join("home");
        let cache = home.join("custom-cache");
        assert_eq!(
            super::xdg_cache_dir(Some("relative/cache".into()), Some(home.clone())),
            Some(home.join(".cache"))
        );
        assert_eq!(super::xdg_cache_dir(Some(cache.clone()), Some(home)), Some(cache));
    }

    /// A test's composer style stays on its thread: `cargo test` runs the others as threads of the same process.
    #[test]
    fn a_tests_composer_style_stays_on_its_thread() {
        super::set_minimal_composer_in_memory(true);
        std::thread::spawn(|| {
            super::set_minimal_composer_in_memory(false);
            assert!(!super::minimal_composer());
        })
        .join()
        .expect("the other test's thread");
        assert!(
            super::minimal_composer(),
            "another thread's classic composer does not show here"
        );
    }

    use serde_json::{Map, Value, json};

    use super::{LastPlace, last_place_value, read_last_place, remember_parent, saved_parent, update_settings_at};

    #[test]
    fn local_gateway_restore_policy_is_saved_until_sign_in_to_that_gateway() {
        let file = super::test_root().join("local-gateway-restore-test.json");
        let parked = "http://localhost:44221";
        let other = "http://localhost:44222";
        let read =
            || -> Value { serde_json::from_slice(&std::fs::read(&file).expect("saved settings")).expect("JSON") };
        update_settings_at(&file, |settings| {
            super::record_gateway_restore_policy(settings, parked, true)
        })
        .unwrap();
        update_settings_at(&file, |settings| {
            super::record_gateway_restore_policy(settings, other, false)
        })
        .unwrap();
        assert_eq!(read()["signedOutGateway"].as_str(), Some(parked));
        update_settings_at(&file, |settings| {
            super::record_gateway_restore_policy(settings, parked, false)
        })
        .unwrap();
        assert!(read().get("signedOutGateway").is_none());
    }

    /// The update channel is kept by name beside the other settings. Text this version does not know is no choice.
    #[test]
    fn the_update_channel_is_kept_by_name() {
        use nexus_desktop_updates::ChannelChoice;
        let _settings = super::IsolatedAppSettings::new();
        assert_eq!(super::update_channel(), None);
        for choice in [ChannelChoice::Beta, ChannelChoice::Stable] {
            super::save_update_channel(choice).expect("saved");
            assert_eq!(super::update_channel(), Some(choice));
        }
        let file = super::app_settings_file().expect("settings file");
        update_settings_at(&file, |settings| {
            settings.insert("updateChannel".into(), json!("nightly"));
        })
        .unwrap();
        assert_eq!(super::update_channel(), None);
    }

    /// Theme sync is on until this computer turns it off, and its own choice is kept beside it.
    #[test]
    fn colour_theme_sync_and_the_local_choice_are_kept_on_this_computer() {
        let _settings = super::IsolatedAppSettings::new();
        assert!(super::colour_theme_sync());
        assert_eq!(super::local_colour_theme(), None);
        super::save_colour_theme_sync(false).expect("saved");
        assert!(!super::colour_theme_sync());
        let record = json!({ "selected": "harbor", "imported": [] });
        super::save_local_colour_theme(&record).expect("saved");
        assert_eq!(super::local_colour_theme(), Some(record));
        super::save_colour_theme_sync(true).expect("saved");
        assert!(super::colour_theme_sync());
        let file = super::app_settings_file().expect("settings file");
        let stored: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert!(
            stored.get("colourThemeSync").is_none(),
            "on is the default and is not written"
        );
    }

    /// A test never reaches the person's own folders: each of them resolves under the test root.
    #[test]
    fn every_folder_of_the_person_resolves_under_the_test_root() {
        let root = super::test_root();
        let folders = [
            ("data_dir", super::data_dir()),
            ("own_data_dir", super::own_data_dir()),
            ("cache_dir", Some(super::cache_dir())),
            ("app_settings_file", super::app_settings_file()),
            ("prompt_stash_file", super::prompt_stash_file()),
            ("seen_file", super::seen_file()),
            ("dictation_notice_file", super::dictation_notice_file()),
            ("composer_drafts_root", super::composer_drafts_root()),
            ("desktop_settings::file", crate::desktop_settings::file()),
        ];
        for (name, folder) in folders {
            let folder = folder.unwrap_or_else(|| panic!("{name} resolves to nothing"));
            assert!(
                folder.starts_with(&root),
                "{name} resolves outside the test root {}: {}",
                root.display(),
                folder.display()
            );
        }
    }

    /// Crash reports are off for a person who never chose, and an explicit On holds.
    #[test]
    fn crash_reports_are_off_until_turned_on() {
        assert!(!super::reports_on(None), "off by default");
        assert!(super::reports_on(Some(json!(true))), "an explicit On stays on");
        assert!(!super::reports_on(Some(json!(false))));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_answers_why_and_keeps_the_saved_file() {
        let dir = std::env::temp_dir().join(format!("nexus-gpui-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        update_settings_at(&file, |stored| {
            stored.insert("reduceMotion".into(), Value::Bool(true));
        })
        .unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let result = update_settings_at(&file, |stored| {
            stored.insert("reduceMotion".into(), Value::Bool(false));
        });
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = result.unwrap_err();
        assert!(error.starts_with("Couldn't save it:"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn each_machine_remembers_where_its_last_clone_went() {
        let mut stored = Map::new();
        assert_eq!(saved_parent(stored.get("cloneParent"), None), None);
        remember_parent(&mut stored, None, " ~/code ");
        remember_parent(&mut stored, Some("m1"), "/srv/work");
        assert_eq!(saved_parent(stored.get("cloneParent"), None).as_deref(), Some("~/code"));
        assert_eq!(
            saved_parent(stored.get("cloneParent"), Some("m1")).as_deref(),
            Some("/srv/work")
        );
        assert_eq!(
            saved_parent(stored.get("cloneParent"), Some("m2")),
            None,
            "another server starts at home"
        );
        // The next clone there replaces it; the other machine's stays.
        remember_parent(&mut stored, Some("m1"), "/srv/other");
        assert_eq!(stored["cloneParent"], json!({ "": "~/code", "m1": "/srv/other" }));
    }

    #[test]
    fn a_broken_or_blank_entry_reads_as_none() {
        let mut stored = Map::new();
        stored.insert("cloneParent".into(), Value::String("not a map".into()));
        assert_eq!(saved_parent(stored.get("cloneParent"), None), None);
        remember_parent(&mut stored, None, "~/src");
        assert_eq!(stored["cloneParent"], json!({ "": "~/src" }));
        assert_eq!(saved_parent(Some(&json!({ "": "  " })), None), None);
    }

    #[test]
    fn the_last_place_round_trips_and_a_broken_one_reads_as_none() {
        let place = LastPlace {
            path: "/app/acme/sessions/c_1".into(),
            title: Some("Fix the login".into()),
            machine: false,
        };
        let value = last_place_value(&place);
        assert_eq!(
            value,
            json!({ "path": "/app/acme/sessions/c_1", "title": "Fix the login" })
        );
        assert_eq!(read_last_place(Some(&value)), Some(place));
        let code = LastPlace {
            path: "/app/acme/code/t_1".into(),
            title: None,
            machine: true,
        };
        assert_eq!(read_last_place(Some(&last_place_value(&code))), Some(code));
        assert_eq!(read_last_place(None), None);
        assert_eq!(read_last_place(Some(&json!({ "path": "" }))), None);
        assert_eq!(read_last_place(Some(&json!("/app/acme"))), None);
    }
}

#[cfg(test)]
mod diff_comment_tests {
    use super::read_diff_comment_drafts;
    use serde_json::json;

    #[test]
    fn drafts_stay_in_their_account_scope_and_bad_entries_do_not_hide_valid_comments() {
        let comment = json!({"id":"c", "path":"src/a.rs", "range":"line 1", "quote":"+x", "text":"Why?"});
        let value = json!({"alice": {"thread": [comment.clone(), {"text": 3}], "bad": false},
            "bob": {"other": [comment]}});
        let alice = read_diff_comment_drafts(Some(&value), "alice");
        assert_eq!(alice.len(), 1);
        assert_eq!(alice["thread"].len(), 1);
        assert_eq!(alice["thread"][0].quote, "+x");
        assert!(!alice.contains_key("other"));
        assert!(read_diff_comment_drafts(Some(&value), "charlie").is_empty());
        assert!(read_diff_comment_drafts(None, "alice").is_empty());
    }
}

/// Follow mode belongs to the session, across windows. It does not change execution permissions.
static WORKBENCH_MODES: std::sync::LazyLock<std::sync::RwLock<std::collections::HashMap<String, bool>>> =
    std::sync::LazyLock::new(|| {
        let settings = app_settings_file()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let modes = settings
            .and_then(|value| {
                value["workbenchModes"]
                    .as_object()
                    .map(|values| values.iter().map(|(id, mode)| (id.clone(), mode == "manual")).collect())
            })
            .unwrap_or_default();
        std::sync::RwLock::new(modes)
    });
pub fn workbench_manual(id: &str) -> bool {
    WORKBENCH_MODES
        .read()
        .ok()
        .is_some_and(|modes| modes.get(id).copied().unwrap_or(false))
}
pub fn save_workbench_manual(id: &str, manual: bool) {
    if let Ok(mut modes) = WORKBENCH_MODES.write() {
        modes.insert(id.into(), manual);
    }
    update_app_settings(|stored| {
        let modes = stored.entry("workbenchModes").or_insert_with(|| serde_json::json!({}));
        if !modes.is_object() {
            *modes = serde_json::json!({});
        }
        modes[id] = Value::from(if manual { "manual" } else { "follow" });
    });
}
