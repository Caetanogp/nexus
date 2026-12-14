//! A personal setting the organization locked: the row shows the lock and who locked it ("Locked by Ana Souza", drawn
//! as [`locked::reason`]), its control does nothing, and what the setting decides follows the locked value. The locks
//! come with the organization's settings (`GET /v1/orgs/settings`, `personalLocks`, read by
//! `nexus_desktop_core::org_locks`); the window keeps the last read here, for every page. Gateway does not send the
//! field yet, so nothing is locked until it does.
//!
//! Every reader of a lockable switch goes through [`effective`]: crash reports through [`error_reports`] and
//! [`save_error_reports`], other apps' conversations through [`local_history`].

use gpui_kit::*;
use nexus_desktop_core::org_locks::{self, LockedSetting, OrgLock, OrgLocks, org_locks_of};
use nexus_desktop_core::settings::Settings;
use serde_json::Value;

use super::locked;
use nexus_desktop_ui::palette::Palette;

struct Current(OrgLocks);

impl Global for Current {}

/// The organization's settings were read: keep its locks. None (no answer, or another organization) locks nothing.
pub fn set(settings: Option<&Value>, cx: &mut App) {
    let locks = settings.map(org_locks_of).unwrap_or_default();
    if cx.try_global::<Current>().map(|current| &current.0) != Some(&locks) {
        cx.set_global(Current(locks));
        cx.refresh_windows();
    }
}

/// The lock on `setting`, if the organization holds one.
pub fn lock(setting: LockedSetting, cx: &App) -> Option<OrgLock> {
    cx.try_global::<Current>()
        .and_then(|current| current.0.get(setting))
        .cloned()
}

/// The switch's locked value, when the organization locked it to one.
pub fn locked_switch(setting: LockedSetting, cx: &App) -> Option<bool> {
    cx.try_global::<Current>().and_then(|current| current.0.switch(setting))
}

/// `setting`'s effective value for a person whose own choice is `own`: the locked value, else theirs.
pub fn effective(setting: LockedSetting, own: bool, cx: &App) -> bool {
    org_locks::effective(locked_switch(setting, cx), own)
}

/// Whether a crash report goes without asking: the saved "Send crash and error reports", or the organization's lock.
pub fn error_reports(cx: &App) -> bool {
    effective(
        LockedSetting::CrashReports,
        nexus_desktop_services::paths::error_reports(),
        cx,
    )
}

/// Save "Send crash and error reports", unless the organization locked it: then nothing changes, and the error says
/// who locked it.
pub fn save_error_reports(on: bool, cx: &App) -> Result<(), String> {
    match lock(LockedSetting::CrashReports, cx) {
        Some(lock) => Err(lock.reason()),
        None => nexus_desktop_services::paths::save_error_reports(on),
    }
}

/// The saved settings as other apps' conversations read them: "Show conversations from other apps" takes its
/// effective value. `locked` is [`locked_switch`]`(LocalSessions)`, taken on the UI thread before the read goes off it.
pub fn local_history(mut settings: Settings, locked: Option<bool>) -> Settings {
    let own = nexus_desktop_core::session_history::enabled(&settings);
    settings.local_session_history = Some(org_locks::effective(locked, own));
    settings
}

/// The lock beside a row: a lock icon and "Locked by Ana Souza".
pub fn reason(lock: &OrgLock, palette: Palette) -> Div {
    locked::reason(lock.reason(), palette)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use nexus_desktop_core::session_history;
    use serde_json::json;

    #[gpui_kit::test]
    fn a_read_keeps_the_locks_and_another_organization_drops_them(cx: &mut TestAppContext) {
        cx.update(|cx| {
            assert!(lock(LockedSetting::PersonalMemory, cx).is_none());
            let body = json!({"personalLocks": [
                {"setting": "personalMemory", "value": false, "lockedBy": {"name": "Ana Souza"}},
            ]});
            set(Some(&body), cx);
            let memory = lock(LockedSetting::PersonalMemory, cx).expect("locked");
            assert_eq!(memory.reason(), "Locked by Ana Souza");
            assert!(lock(LockedSetting::CrashReports, cx).is_none());
            set(None, cx);
            assert!(lock(LockedSetting::PersonalMemory, cx).is_none());
        });
    }

    #[gpui_kit::test]
    fn a_locked_switch_decides_and_its_save_is_refused(cx: &mut TestAppContext) {
        cx.update(|cx| {
            assert!(effective(LockedSetting::CrashReports, true, cx));
            assert!(!effective(LockedSetting::CrashReports, false, cx));
            let body = json!({"personalLocks": [
                {"setting": "crashReports", "value": true, "lockedBy": {"name": "Dev Patel"}},
                {"setting": "localSessions", "value": false, "lockedBy": {"name": "Ana Souza"}},
            ]});
            set(Some(&body), cx);
            assert!(effective(LockedSetting::CrashReports, false, cx));
            assert!(!effective(LockedSetting::LocalSessions, true, cx));
            // Locked: the save never reaches the settings file.
            assert_eq!(save_error_reports(false, cx), Err("Locked by Dev Patel".into()));
            assert_eq!(locked_switch(LockedSetting::LocalSessions, cx), Some(false));
            set(None, cx);
        });
    }

    #[test]
    fn local_history_follows_the_lock() {
        let opted_in = Settings {
            local_session_history: Some(true),
            ..Settings::default()
        };
        assert!(session_history::enabled(&local_history(opted_in.clone(), None)));
        assert!(!session_history::enabled(&local_history(opted_in, Some(false))));
        let off = Settings::default();
        assert!(!session_history::enabled(&local_history(off.clone(), None)));
        assert!(session_history::enabled(&local_history(off, Some(true))));
    }
}
