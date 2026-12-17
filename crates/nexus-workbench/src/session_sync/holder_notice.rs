//! The notice a person sees before this computer gives a new device their session keys.
//!
//! When a device joins the person's trusted devices, session sync would lock a copy of every synced session's key for
//! it. On a computer that follows Gateway's device list, this computer records the device as waiting before the first
//! copy, and copies nothing. Each shell (the desktop's Settings › Devices, `nexus devices share`) shows the device's
//! name and code. The person allows it, and the next sync pass gives it every key. Or the person refuses it, and it gets
//! nothing from this computer. Under approvals the device's approval, made after comparing its code, allows it: no
//! notice shows.
//!
//! The code is computed here from the device's keys ([`e2e::short_code`]), the same code that device shows for
//! itself. Gateway's name for the device is only a label. An answer counts only for the keys the person saw: a
//! device listed again with other keys waits again. A device answered once is not shown again, on any later copy.

use nexus_client::e2e;

pub use super::keystore::Choice;
use super::keystore::KeyStore;

/// A device waiting for the person's answer, or answered, as a shell shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: String,
    /// Gateway's name for the device. Empty when Gateway gives none.
    pub name: String,
    /// The device's 16-character code, as this computer computes it from the device's keys.
    pub code: String,
    pub choice: Choice,
    /// A recovery key (a passkey or a recovery code): it has no signing key, and no screen that shows a code.
    pub recovery: bool,
}

impl Notice {
    /// What the person checks before answering: the code on the device, or, for a recovery key, that they made it.
    pub fn compare(&self) -> &'static str {
        if self.recovery {
            copy::COMPARE_RECOVERY
        } else {
            copy::COMPARE
        }
    }
}

/// What every shell says. One text for one meaning, so a person reads the same words on each.
pub mod copy {
    pub const TITLE: &str = "A new device wants your session keys";
    pub const ABOUT: &str = "This computer gives your synced sessions' keys only to devices you allow here. Allow a device only if you added it yourself.";
    pub const COMPARE: &str =
        "On that device, open Settings › Devices or run `nexus devices list`. Its code must match this one.";
    pub const COMPARE_RECOVERY: &str = "This is a recovery key: a passkey or a recovery code. It shows no code. Allow it only if you set it up yourself. Until you allow it, a recovery with it reads no sessions from this computer.";
    pub const ALLOW: &str = "Allow";
    pub const REFUSE: &str = "Don't allow";
    pub const ALLOWED: &str = "Allowed. This computer gives that device your session keys on its next sync.";
    pub const REFUSED: &str = "Not allowed. This computer gives that device none of your session keys.";
    pub const MISMATCH: &str =
        "That device's keys changed since you saw its code. Nothing was recorded. Check its code again.";
    pub const NONE_WAITING: &str = "No device is waiting for your session keys.";
}

/// Why an answer was not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerError {
    /// No device with this id is recorded for the person.
    Unknown,
    /// The device's keys are not the ones behind the code the person saw.
    Mismatch,
    /// The key store failed.
    Store,
}

impl AnswerError {
    pub fn message(self) -> &'static str {
        match self {
            AnswerError::Unknown => "This computer has no device with that id waiting for your session keys.",
            AnswerError::Mismatch => copy::MISMATCH,
            AnswerError::Store => "The session sync key store failed.",
        }
    }
}

impl std::fmt::Display for AnswerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for AnswerError {}

fn notice(recorded: super::keystore::Recorded) -> Notice {
    let keys = recorded.holder.keys;
    Notice {
        code: e2e::short_code(&e2e::fingerprint(&keys.encryption, keys.signing.as_ref())),
        id: recorded.holder.id,
        name: recorded.name,
        choice: recorded.choice,
        recovery: keys.signing.is_none(),
    }
}

/// Every device recorded for `owner` ([`super::approver::owner`]), waiting ones first, then by id.
pub fn all(keys: &KeyStore, owner: &str) -> Result<Vec<Notice>, AnswerError> {
    let mut notices: Vec<Notice> = keys
        .holder_choices(owner)
        .map_err(|_| AnswerError::Store)?
        .into_iter()
        .map(notice)
        .collect();
    notices.sort_by_key(|notice| notice.choice != Choice::Pending);
    Ok(notices)
}

/// The devices waiting for the person's answer.
pub fn waiting(keys: &KeyStore, owner: &str) -> Result<Vec<Notice>, AnswerError> {
    Ok(all(keys, owner)?
        .into_iter()
        .filter(|notice| notice.choice == Choice::Pending)
        .collect())
}

fn normalized(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Records that the person allowed device `id` with these keys (base64url, as Gateway lists them) before session sync
/// saw it: they approved it on this computer after comparing its code, so this computer does not ask again. A device
/// already answered keeps the person's answer. False when a row for other keys stood and nothing was written.
pub fn allow_approved(
    keys: &KeyStore,
    owner: &str,
    id: &str,
    name: &str,
    encryption: &str,
    signing: &str,
) -> Result<bool, AnswerError> {
    let key = |text: &str| super::trust::key32(text).ok_or(AnswerError::Mismatch);
    let holder = super::trust::Holder {
        id: id.to_string(),
        keys: super::trust::Keys {
            encryption: key(encryption)?,
            signing: Some(key(signing)?),
        },
    };
    keys.allow_holder(owner, &holder, name).map_err(|_| AnswerError::Store)
}

/// Records the person's answer for device `id`. `code` is the code they saw, in any case, with or without spaces or
/// hyphens. It is recorded only while the device's recorded keys give that code. `allow` false refuses it.
pub fn answer(keys: &KeyStore, owner: &str, id: &str, code: &str, allow: bool) -> Result<Notice, AnswerError> {
    let recorded = keys
        .holder_choices(owner)
        .map_err(|_| AnswerError::Store)?
        .into_iter()
        .find(|recorded| recorded.holder.id == id)
        .ok_or(AnswerError::Unknown)?;
    let holder = recorded.holder.clone();
    let shown = notice(recorded);
    if normalized(code) != normalized(&shown.code) {
        return Err(AnswerError::Mismatch);
    }
    let choice = if allow { Choice::Accepted } else { Choice::Refused };
    if !keys
        .answer_holder(owner, &holder, choice)
        .map_err(|_| AnswerError::Store)?
    {
        return Err(AnswerError::Mismatch);
    }
    Ok(Notice { choice, ..shown })
}
