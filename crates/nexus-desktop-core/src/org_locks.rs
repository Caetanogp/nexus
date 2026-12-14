//! The personal settings an organization's admin locked, read from `GET /v1/orgs/settings`'s optional `personalLocks`.
//! An admin may lock six: single sign-on, name from a directory, local sessions, crash reports, API key expiry and
//! personal memory. A locked row in Settings names who locked it, and the person cannot change it. With personal memory
//! locked, nothing is saved and the reply says memory is off.
//!
//! The field, as a shell reads it (absent or not a list: nothing is locked):
//!
//! ```json
//! {"personalLocks": [{"setting": "personalMemory", "value": false, "lockedBy": {"userId": "u_ana", "name": "Ana Souza"}}]}
//! ```
//!
//! An entry with an unknown `setting`, or without `lockedBy.name`, is left out.

use serde_json::Value;

/// The body field that carries the locks.
pub const FIELD: &str = "personalLocks";

/// A personal setting an admin may lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockedSetting {
    SingleSignOn,
    DirectoryName,
    LocalSessions,
    CrashReports,
    ApiKeyExpiry,
    PersonalMemory,
}

impl LockedSetting {
    pub const ALL: [LockedSetting; 6] = [
        LockedSetting::SingleSignOn,
        LockedSetting::DirectoryName,
        LockedSetting::LocalSessions,
        LockedSetting::CrashReports,
        LockedSetting::ApiKeyExpiry,
        LockedSetting::PersonalMemory,
    ];

    /// The setting's id in `personalLocks`.
    pub fn key(self) -> &'static str {
        match self {
            LockedSetting::SingleSignOn => "singleSignOn",
            LockedSetting::DirectoryName => "directoryName",
            LockedSetting::LocalSessions => "localSessions",
            LockedSetting::CrashReports => "crashReports",
            LockedSetting::ApiKeyExpiry => "apiKeyExpiry",
            LockedSetting::PersonalMemory => "personalMemory",
        }
    }

    pub fn parse(key: &str) -> Option<LockedSetting> {
        LockedSetting::ALL.into_iter().find(|setting| setting.key() == key)
    }
}

/// One lock: the setting, who locked it and the value it holds, when Gateway sends one.
#[derive(Debug, Clone, PartialEq)]
pub struct OrgLock {
    pub setting: LockedSetting,
    /// The admin's name, as Gateway sends it.
    pub by: String,
    pub value: Option<Value>,
}

impl OrgLock {
    /// The few words beside the row: "Locked by Ana Souza".
    pub fn reason(&self) -> String {
        format!("Locked by {}", self.by)
    }

    /// The switch's locked value, when the lock holds one.
    pub fn switch(&self) -> Option<bool> {
        self.value.as_ref().and_then(Value::as_bool)
    }
}

/// A switch's effective value: the locked value when the organization holds one, else the person's own. Every reader
/// of a lockable switch decides with this (the row, whether a crash report goes, whether other apps' conversations are
/// read), so a lock changes what happens, not only what the row shows.
pub fn effective(locked: Option<bool>, own: bool) -> bool {
    locked.unwrap_or(own)
}

/// Every lock of one organization.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrgLocks(Vec<OrgLock>);

impl OrgLocks {
    pub fn get(&self, setting: LockedSetting) -> Option<&OrgLock> {
        self.0.iter().find(|lock| lock.setting == setting)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The switch's locked value, when `setting` is locked to one.
    pub fn switch(&self, setting: LockedSetting) -> Option<bool> {
        self.get(setting).and_then(OrgLock::switch)
    }

    /// `setting`'s effective value for a person whose own choice is `own` ([`effective`]).
    pub fn effective(&self, setting: LockedSetting, own: bool) -> bool {
        effective(self.switch(setting), own)
    }
}

/// The locks in an organization settings body. None of them when the field is absent, which is today's Gateway.
pub fn org_locks_of(body: &Value) -> OrgLocks {
    let Some(entries) = body.get(FIELD).and_then(Value::as_array) else {
        return OrgLocks::default();
    };
    let mut locks: Vec<OrgLock> = Vec::new();
    for entry in entries {
        let Some(setting) = entry
            .get("setting")
            .and_then(Value::as_str)
            .and_then(LockedSetting::parse)
        else {
            continue;
        };
        let Some(by) = entry
            .pointer("/lockedBy/name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        if locks.iter().any(|lock| lock.setting == setting) {
            continue;
        }
        locks.push(OrgLock {
            setting,
            by: by.to_string(),
            value: entry.get("value").cloned().filter(|value| !value.is_null()),
        });
    }
    OrgLocks(locks)
}

/// What "Remember that…" and Add a note answer while personal memory is locked: "Memory is off in Acme. Ana Souza
/// locked it."
pub fn memory_off_text(org_name: &str, lock: &OrgLock) -> String {
    let org = org_name.trim();
    let org = if org.is_empty() { "your organization" } else { org };
    format!("Memory is off in {org}. {} locked it.", lock.by)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn acme() -> Value {
        json!({"chatRetentionDays": 90, "personalLocks": [
            {"setting": "personalMemory", "value": false, "lockedBy": {"userId": "u_ana", "name": "Ana Souza"}},
            {"setting": "crashReports", "value": true, "lockedBy": {"name": "Dev Patel"}},
            {"setting": "apiKeyExpiry", "value": 90, "lockedBy": {"name": "Ana Souza"}},
            {"setting": "screenColor", "value": "red", "lockedBy": {"name": "Ana Souza"}},
            {"setting": "localSessions", "value": false},
            {"setting": "personalMemory", "value": true, "lockedBy": {"name": "Someone Else"}},
        ]})
    }

    #[test]
    fn todays_body_locks_nothing() {
        assert!(org_locks_of(&json!({"chatRetentionDays": 90})).is_empty());
        assert!(org_locks_of(&json!({"personalLocks": {"personalMemory": true}})).is_empty());
    }

    #[test]
    fn known_settings_with_a_name_are_read_once() {
        let locks = org_locks_of(&acme());
        let memory = locks.get(LockedSetting::PersonalMemory).expect("memory is locked");
        assert_eq!(memory.by, "Ana Souza");
        assert_eq!(memory.reason(), "Locked by Ana Souza");
        assert_eq!(memory.value, Some(json!(false)));
        assert_eq!(
            locks.get(LockedSetting::CrashReports).map(|lock| lock.by.as_str()),
            Some("Dev Patel")
        );
        // No name: left out, and the switch stays the person's.
        assert!(locks.get(LockedSetting::LocalSessions).is_none());
        assert!(locks.get(LockedSetting::SingleSignOn).is_none());
    }

    #[test]
    fn the_effective_value_is_the_locked_one() {
        let locks = org_locks_of(&acme());
        assert!(!locks.effective(LockedSetting::PersonalMemory, true));
        assert!(locks.effective(LockedSetting::CrashReports, false));
        // Not a switch's value: the person's own decides.
        assert_eq!(locks.switch(LockedSetting::ApiKeyExpiry), None);
        assert!(locks.effective(LockedSetting::ApiKeyExpiry, true));
        // Not locked: the person's own decides, either way.
        assert!(locks.effective(LockedSetting::LocalSessions, true));
        assert!(!locks.effective(LockedSetting::LocalSessions, false));
        assert!(!OrgLocks::default().effective(LockedSetting::CrashReports, false));
    }

    #[test]
    fn effective_takes_the_lock_over_the_person() {
        assert!(effective(Some(true), false));
        assert!(!effective(Some(false), true));
        assert!(effective(None, true));
        assert!(!effective(None, false));
    }

    #[test]
    fn every_setting_round_trips_its_key() {
        for setting in LockedSetting::ALL {
            assert_eq!(LockedSetting::parse(setting.key()), Some(setting));
        }
        assert_eq!(LockedSetting::parse("memory"), None);
    }

    #[test]
    fn memory_off_names_the_org_and_who_locked_it() {
        let locks = org_locks_of(&acme());
        let lock = locks.get(LockedSetting::PersonalMemory).expect("memory is locked");
        assert_eq!(
            memory_off_text("Acme", lock),
            "Memory is off in Acme. Ana Souza locked it."
        );
        assert_eq!(
            memory_off_text(" ", lock),
            "Memory is off in your organization. Ana Souza locked it."
        );
    }
}
