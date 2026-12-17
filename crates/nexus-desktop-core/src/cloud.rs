//! Desktop keeps the cloud GitHub and Claude sign-ins in the keychain.
//! `settings.json` keeps their hints and save times.

use crate::settings::{CloudAccountSetting, CloudClaudeAccount, Settings};

/// A hint of a secret for the webview: its first `head` characters and its last four, never enough to use.
pub fn hint(secret: &str, head: usize) -> String {
    let chars: Vec<char> = secret.trim().chars().collect();
    if chars.len() <= head + 4 {
        return "…".into();
    }
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - 4..].iter().collect();
    format!("{start}…{end}")
}

/// Why a pasted value is not saved as the Claude setup token.
pub const NOT_A_SETUP_TOKEN: &str = "That doesn't look like a setup token. Run `claude setup-token` and paste what it \
                                     prints (it starts with sk-ant-oat).";

/// Change `settings.cloud`, and drop it once nothing is left in it but its owner.
pub fn change_account(settings: &mut Settings, change: impl FnOnce(&mut CloudAccountSetting)) {
    let mut account = settings.cloud.take().unwrap_or_default();
    change(&mut account);
    let empty = CloudAccountSetting {
        owner: None,
        ..account.clone()
    } == CloudAccountSetting::default();
    settings.cloud = (!empty).then_some(account);
}

/// A Claude setup token was saved at `at` (unix ms): keep its hint, never the token.
pub fn claude_saved(account: &mut CloudAccountSetting, token: &str, at: i64) {
    account.claude_hint = Some(hint(token, 10));
    account.claude_saved_at = Some(at);
    account.claude_cleared = false;
}

/// The Claude setup token was removed here: the next connect removes it from the machines too.
pub fn claude_cleared(account: &mut CloudAccountSetting) {
    account.claude_hint = None;
    account.claude_saved_at = None;
    account.claude_cleared = true;
}

/// The id for an account saved at `at` (unix ms): that time, or the first free one after it.
pub fn next_claude_account(account: &CloudAccountSetting, at: i64) -> String {
    let taken = |id: &String| account.claude_accounts.iter().any(|extra| extra.id == *id);
    (at.max(0)..)
        .map(|at| format!("c_{at}"))
        .find(|id| !taken(id))
        .unwrap_or_default()
}

/// One more Claude account was saved at `at` (unix ms): keep its name and hint, never the token. `local`: the plan
/// account on this computer it was approved for.
pub fn claude_account_added(
    account: &mut CloudAccountSetting,
    id: &str,
    label: &str,
    token: &str,
    at: i64,
    local: Option<&str>,
) {
    account.claude_accounts.push(CloudClaudeAccount {
        id: id.into(),
        label: label.into(),
        hint: hint(token, 10),
        saved_at: at,
        local: local.map(str::to_string),
    });
}

/// Account `id`'s token was replaced at `at` (unix ms) by a new approval, named `label`.
pub fn claude_account_renewed(account: &mut CloudAccountSetting, id: &str, label: &str, token: &str, at: i64) {
    if let Some(extra) = account.claude_accounts.iter_mut().find(|extra| extra.id == id) {
        extra.label = label.into();
        extra.hint = hint(token, 10);
        extra.saved_at = at;
    }
}

/// Where a plan account's cloud approval is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    /// The token every machine gets: the agent's own login's.
    Default,
    /// An extra account's token, by its `c_` id.
    Extra(String),
}

impl Approval {
    /// The account id a cloud session runs on: `""` for the token every machine gets (`Cloud::use_claude_account`).
    pub fn session_account(&self) -> &str {
        match self {
            Approval::Default => "",
            Approval::Extra(id) => id,
        }
    }
}

/// Where the cloud approval of plan account `local` (None: the agent's own login) is kept, saved or not.
pub fn approval_slot(account: &CloudAccountSetting, local: Option<&str>) -> Option<Approval> {
    match local {
        None => Some(Approval::Default),
        Some(local) => account
            .claude_accounts
            .iter()
            .find(|extra| extra.local.as_deref() == Some(local))
            .map(|extra| Approval::Extra(extra.id.clone())),
    }
}

/// The cloud approval of plan account `local`, when one is saved: the own login's while its hint is kept, an extra
/// account's while it is listed. `saved`: the keychain still has the default token.
pub fn approval_of(account: &CloudAccountSetting, local: Option<&str>, saved: bool) -> Option<Approval> {
    match approval_slot(account, local)? {
        Approval::Default => (saved && account.claude_hint.is_some()).then_some(Approval::Default),
        extra => Some(extra),
    }
}

/// Account `id` was removed here.
pub fn claude_account_removed(account: &mut CloudAccountSetting, id: &str) {
    account.claude_accounts.retain(|extra| extra.id != id);
    account.bot_accounts.retain(|_, picked| picked != id);
}

/// The GitHub token was saved at `at` (unix ms), for `user`.
pub fn github_saved(account: &mut CloudAccountSetting, user: String, at: i64) {
    account.github_user = Some(user);
    account.github_saved_at = Some(at);
}

/// The GitHub token was forgotten here. Machines that have it keep their `gh` sign-in.
pub fn github_cleared(account: &mut CloudAccountSetting) {
    account.github_user = None;
    account.github_saved_at = None;
}

#[cfg(test)]
mod tests {
    use nexus_credentials::plan_sign_in::looks_like_setup_token;

    use super::*;

    #[test]
    fn hints_never_show_the_secret() {
        assert_eq!(
            hint("sk-ant-oat01-abcdefghijklmnopqrstuvwxyz0123", 10),
            "sk-ant-oat…0123"
        );
        assert_eq!(hint("short", 10), "…");
    }

    #[test]
    fn setup_tokens_are_recognised() {
        assert!(looks_like_setup_token("sk-ant-oat01-abcdefghijklmnopqrstuvwxyz_-0123"));
        assert!(looks_like_setup_token("  sk-ant-oat02-ABCDEFGHIJKLMNOPQRSTUVWX \n"));
        assert!(!looks_like_setup_token("sk-ant-api03-abcdefghijklmnopqrstuvwxyz"));
        assert!(!looks_like_setup_token("sk-ant-oat01-short"));
        assert!(!looks_like_setup_token("sk-ant-oatxx-abcdefghijklmnopqrstuvwxyz"));
        assert!(!looks_like_setup_token("sk-ant-oat01-abcdefghijklmnopqrst uvwxyz"));
    }

    #[test]
    fn more_accounts_keep_a_name_and_a_hint_only() {
        let token = "a-made-up-token-of-the-first-account";
        let mut settings = Settings::default();
        for label in ["Work", "Personal"] {
            change_account(&mut settings, |account| {
                let id = next_claude_account(account, 7);
                assert!(nexus_workbench::accounts::token_id(&id), "{id}");
                claude_account_added(account, &id, label, token, 7, None);
            });
        }
        let ids = |settings: &Settings| -> Vec<String> {
            let account = settings.cloud.clone().unwrap_or_default();
            account.claude_accounts.into_iter().map(|extra| extra.id).collect()
        };
        assert_eq!(ids(&settings), ["c_7", "c_8"], "two saved in one millisecond");
        assert!(!serde_json::to_string(&settings).expect("json").contains(token));
        change_account(&mut settings, |account| claude_account_removed(account, "c_7"));
        assert_eq!(ids(&settings), ["c_8"]);
        change_account(&mut settings, |account| claude_account_removed(account, "c_8"));
        assert_eq!(settings.cloud, None);
    }

    #[test]
    fn each_plan_account_finds_its_own_approval() {
        let token = "sk-ant-oat01-abcdefghijklmnopqrstuvwxyz0123";
        let mut account = CloudAccountSetting::default();
        // The own login's slot is the default token, saved or not.
        assert_eq!(approval_slot(&account, None), Some(Approval::Default));
        assert_eq!(approval_of(&account, None, true), None, "nothing saved");
        claude_saved(&mut account, token, 1);
        assert_eq!(approval_of(&account, None, true), Some(Approval::Default));
        assert_eq!(approval_of(&account, None, false), None, "its secret left the keychain");
        // An extra plan account finds the token approved for it, not one pasted by hand.
        claude_account_added(&mut account, "c_5", "Pasted", token, 5, None);
        assert_eq!(approval_of(&account, Some("a_1"), true), None);
        claude_account_added(&mut account, "c_6", "ana@personal.dev", token, 6, Some("a_1"));
        assert_eq!(
            approval_of(&account, Some("a_1"), true),
            Some(Approval::Extra("c_6".into()))
        );
        assert_eq!(Approval::Extra("c_6".into()).session_account(), "c_6");
        assert_eq!(Approval::Default.session_account(), "");
        // A new approval replaces the token and keeps the id, so machines that have it get the new one.
        claude_account_renewed(
            &mut account,
            "c_6",
            "ana@new.dev",
            "sk-ant-oat01-zyxwvutsrqponmlkjihgfedc9999",
            9,
        );
        let renewed = &account.claude_accounts[1];
        assert_eq!(
            (renewed.label.as_str(), renewed.hint.as_str(), renewed.saved_at),
            ("ana@new.dev", "sk-ant-oat…9999", 9)
        );
    }

    #[test]
    fn the_account_keeps_hints_only_and_goes_when_empty() {
        let token = "sk-ant-oat01-abcdefghijklmnopqrstuvwxyz0123";
        let mut settings = Settings::default();
        change_account(&mut settings, |account| claude_saved(account, token, 7));
        let saved = settings.cloud.clone().expect("the account");
        assert_eq!(saved.claude_hint.as_deref(), Some("sk-ant-oat…0123"));
        assert_eq!(saved.claude_saved_at, Some(7));
        assert!(!serde_json::to_string(&settings).expect("json").contains(token));
        change_account(&mut settings, claude_cleared);
        assert!(settings.cloud.as_ref().is_some_and(|account| account.claude_cleared));
        change_account(&mut settings, |account| github_saved(account, "octo".into(), 9));
        change_account(&mut settings, |account| account.owner = Some("tag".into()));
        change_account(&mut settings, github_cleared);
        assert!(settings.cloud.as_ref().is_some_and(|account| account.owner.is_some()));
        change_account(&mut settings, |account| account.claude_cleared = false);
        assert_eq!(settings.cloud, None, "an owner of nothing is not kept");
    }
}
