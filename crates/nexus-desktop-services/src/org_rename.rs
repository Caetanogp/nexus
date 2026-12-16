//! Keep an organization's local data after it renames its handle.
//!
//! Desktop files most local data by the organization's handle (`Account::org`), not by its id. When an admin renames
//! the handle, that data stays on disk under the old handle and the app shows nothing. On each account read the app
//! asks [`previous`] which old handles belong to the organization now, and [`carry`] moves their data to the current
//! handle. [`remember`] records the organization's id with its handle, so the next rename is found without Gateway.
//!
//! What moves, from the old handle to the new one:
//! - the Code sessions store (`workbench.sqlite3`): built-in rows whose `scope` is `<gateway>|<old>`, in one transaction;
//! - the sidebar's projects and sections (`project-groups.json`);
//! - Projects mode and the account last read (`projects-mode.json`, `projects-accounts.json`);
//! - the inbox's seen marks (`inbox-sessions-<digest>.json`) and the composer's drafts (`composer-drafts/<digest>`);
//! - the plan account each agent uses there (`org_accounts` in the shared settings) and the last organization;
//! - unsent review comments (`diffCommentDrafts` in this build's settings).
//!
//! Data that is already under the new handle wins: a move never replaces it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::Digest;

/// The file that maps `<gateway>|<organization id>` to the handle last read for it.
const HANDLES_FILE: &str = "org-handles.json";
const GROUPS_FILE: &str = "project-groups.json";
const MODES_FILE: &str = "projects-mode.json";
const ACCOUNTS_FILE: &str = "projects-accounts.json";
/// Gateway asked for at most this many old handles per sign-in.
pub const MAX_LOOKUPS: usize = 12;

/// One organization's rename, as one account read sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
    pub gateway: String,
    pub from: String,
    pub to: String,
    /// The person (`Account::person_id`), for the inbox marks. None skips them.
    pub person: Option<String>,
    /// The sign-in's marker, for the composer's drafts. None skips them.
    pub marker: Option<String>,
}

/// The folders the data lives in. [`Dirs::app`] is the app's own; a test passes temporary ones.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// The shared data folder that holds `workbench.sqlite3` ([`crate::paths::data_dir`]).
    pub data: PathBuf,
    /// This build's own data folder ([`crate::paths::own_data_dir`]).
    pub own: PathBuf,
    /// The folder of this build's settings file: `seen.json` and `composer-drafts/` live there.
    pub settings: Option<PathBuf>,
}

impl Dirs {
    pub fn app() -> Option<Dirs> {
        Some(Dirs {
            data: crate::paths::data_dir()?,
            own: crate::paths::own_data_dir()?,
            settings: crate::paths::seen_file().and_then(|file| file.parent().map(Path::to_path_buf)),
        })
    }
}

/// What a lookup needs: the handle recorded for this organization, and other handles that hold local data.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Known {
    /// The handle recorded for this organization's id, when it differs from the current one: a rename this app saw.
    pub recorded: Option<String>,
    /// Nothing recorded this organization yet: the first sign-in with this build. Gateway is asked about `others`.
    pub first: bool,
    /// Handles of this Gateway with local data, other than the current one and those recorded for other
    /// organizations.
    pub others: Vec<String>,
}

fn handles_key(gateway: &str, org_id: &str) -> String {
    format!("{}|{org_id}", gateway.trim_end_matches('/'))
}

/// What is known about organization `org_id`, now named `current`, before any Gateway lookup.
pub fn previous(dirs: &Dirs, gateway: &str, org_id: &str, current: &str) -> Known {
    let handles: BTreeMap<String, String> = read_map(&dirs.own.join(HANDLES_FILE));
    let key = handles_key(gateway, org_id);
    let recorded = handles.get(&key).filter(|handle| *handle != current).cloned();
    let first = !handles.contains_key(&key);
    if !first {
        return Known {
            recorded,
            first,
            others: Vec::new(),
        };
    }
    let prefix = format!("{}|", gateway.trim_end_matches('/'));
    // A handle recorded for another organization of this Gateway is that organization's, never this one's.
    let taken: BTreeSet<&String> = handles
        .iter()
        .filter(|(other, _)| other.starts_with(&prefix) && **other != key)
        .map(|(_, handle)| handle)
        .collect();
    let mut others = BTreeSet::new();
    let store = dirs.data.join(nexus_workbench::reader::STORE_FILE);
    match nexus_workbench::scope_rename::scopes_with_prefix(&store, &format!("{gateway}|")) {
        Ok(scopes) => others.extend(
            scopes
                .iter()
                .filter_map(|scope| scope.split_once('|'))
                .map(|(_, org)| org.to_owned()),
        ),
        Err(error) => log::warn!("org rename: could not list the stored scopes: {error}"),
    }
    others.extend(read_map::<Value>(&dirs.own.join(GROUPS_FILE)).into_keys());
    let others = others
        .into_iter()
        .filter(|handle| !handle.is_empty() && handle != current && !taken.contains(handle))
        .take(MAX_LOOKUPS)
        .collect();
    Known {
        recorded,
        first,
        others,
    }
}

/// Record that organization `org_id` is named `handle` now. Call it only when every old handle was settled: each
/// Gateway lookup got an answer and each [`carry`] was complete. Else the next sign-in would not look again.
pub fn remember(dirs: &Dirs, gateway: &str, org_id: &str, handle: &str) -> Result<(), String> {
    let file = dirs.own.join(HANDLES_FILE);
    let mut handles: BTreeMap<String, String> = read_map(&file);
    let key = handles_key(gateway, org_id);
    if handles.get(&key).map(String::as_str) == Some(handle) {
        return Ok(());
    }
    handles.insert(key, handle.to_owned());
    write_json(&file, &handles)
}

/// What [`carry`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Carried {
    /// The sessions or the sidebar moved: read them again.
    pub shown: bool,
    /// Every part moved or had nothing to move. When false, the caller must not [`remember`] the new handle, so the
    /// next sign-in tries the old handle again.
    pub complete: bool,
}

/// Move the data of `rename.from` to `rename.to`. Each part moves on its own: one that fails is logged, and
/// [`Carried::complete`] is false.
pub fn carry(dirs: &Dirs, rename: &Rename) -> Carried {
    let Rename { gateway, from, to, .. } = rename;
    let mut shown = false;
    let mut complete = true;
    let store = dirs.data.join(nexus_workbench::reader::STORE_FILE);
    match nexus_workbench::scope_rename::rename(&store, &format!("{gateway}|{from}"), &format!("{gateway}|{to}")) {
        Ok(moved) => {
            log::info!(
                "org rename {from} -> {to}: {} stored rows moved, {} kept",
                moved.rows,
                moved.kept
            );
            shown |= moved.rows > 0;
        }
        Err(error) => {
            log::warn!("org rename {from} -> {to}: the sessions did not move: {error}");
            complete = false;
        }
    }
    match move_groups(&dirs.own.join(GROUPS_FILE), from, to) {
        Ok(moved) => shown |= moved,
        Err(error) => {
            log::warn!("org rename {from} -> {to}: the sidebar's groups did not move: {error}");
            complete = false;
        }
    }
    let base = gateway.trim_end_matches('/');
    let rekey = |text: &str| {
        text.strip_prefix(base)
            .and_then(|rest| rest.strip_suffix(&format!("|{from}")))
            .filter(|person| person.starts_with('|') && !person[1..].contains('|'))
            .map(|person| format!("{base}{person}|{to}"))
    };
    if let Err(error) = move_keys(&dirs.own.join(MODES_FILE), &rekey) {
        log::warn!("org rename {from} -> {to}: Projects mode did not move: {error}");
        complete = false;
    }
    if let Err(error) = move_values(&dirs.own.join(ACCOUNTS_FILE), &rekey) {
        log::warn!("org rename {from} -> {to}: the last account did not move: {error}");
        complete = false;
    }
    if let Some(settings) = &dirs.settings {
        if let Some(person) = &rename.person {
            let marks = |org: &str| {
                let scope = serde_json::json!([gateway, org, person]).to_string();
                settings.join(format!(
                    "inbox-sessions-{}.json",
                    hex(&sha2::Sha256::digest(scope.as_bytes()))
                ))
            };
            complete &= move_path(&marks(from), &marks(to));
        }
        if let Some(marker) = &rename.marker {
            let drafts = |org: &str| {
                nexus_workbench::composer_drafts::storage_scope(gateway, org, Some(marker))
                    .map(|scope| settings.join("composer-drafts").join(scope))
            };
            if let (Some(old), Some(new)) = (drafts(from), drafts(to)) {
                complete &= move_path(&old, &new);
            }
        }
    }
    Carried { shown, complete }
}

/// The settings part of [`carry`]: the plan account each agent uses in the organization, the organization last
/// entered, and unsent review comments. Only the store's owner writes the shared settings.
pub fn carry_settings(rename: &Rename) {
    let Rename { gateway, from, to, .. } = rename;
    if crate::desktop_settings::writable() {
        let moved = crate::desktop_settings::update(|settings| {
            let mut changed = false;
            if !settings.org_accounts.contains_key(to)
                && let Some(accounts) = settings.org_accounts.remove(from)
            {
                settings.org_accounts.insert(to.clone(), accounts);
                changed = true;
            }
            if settings.org.as_deref() == Some(from.as_str()) {
                settings.org = Some(to.clone());
                changed = true;
            }
            Ok(changed)
        });
        if let Err(error) = moved {
            log::warn!("org rename {from} -> {to}: the settings did not move: {error}");
        }
    }
    crate::paths::rename_diff_comment_scope(&format!("{gateway}|{from}"), &format!("{gateway}|{to}"));
}

/// Move the sidebar's groups of `from` to `to`. Groups of `to` that hold anything are kept, and `from` stays as it is.
fn move_groups(file: &Path, from: &str, to: &str) -> Result<bool, String> {
    let Some(mut all) = read_object(file)? else {
        return Ok(false);
    };
    let Some(old) = all.get(from).cloned() else {
        return Ok(false);
    };
    if all.get(to).is_some_and(|groups| !empty_groups(groups)) {
        log::warn!("org rename {from} -> {to}: both handles have sidebar groups; the new handle's stay");
        return Ok(false);
    }
    all.insert(to.to_owned(), old);
    all.remove(from);
    write_json(file, &all)?;
    Ok(true)
}

/// Groups as a first read leaves them: no projects, nothing filed, and only the default section.
fn empty_groups(groups: &Value) -> bool {
    let Some(fields) = groups.as_object() else {
        return true;
    };
    fields.iter().all(|(name, value)| match (name.as_str(), value) {
        ("sections", Value::Array(sections)) => sections
            .iter()
            .all(|section| section.get("id").and_then(Value::as_str) == Some("default")),
        (_, Value::Array(list)) => list.is_empty(),
        (_, Value::Object(map)) => map.is_empty(),
        _ => true,
    })
}

/// Rename each key `rekey` answers, unless the new key is there already.
fn move_keys(file: &Path, rekey: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let Some(mut all) = read_object(file)? else {
        return Ok(());
    };
    let moves: Vec<(String, String)> = all
        .keys()
        .filter_map(|key| Some((key.clone(), rekey(key)?)))
        .filter(|(_, new)| !all.contains_key(new))
        .collect();
    if moves.is_empty() {
        return Ok(());
    }
    for (old, new) in moves {
        if let Some(value) = all.remove(&old) {
            all.insert(new, value);
        }
    }
    write_json(file, &all)
}

/// Rewrite each string value `rekey` answers.
fn move_values(file: &Path, rekey: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let Some(mut all) = read_object(file)? else {
        return Ok(());
    };
    let mut changed = false;
    for value in all.values_mut() {
        if let Some(new) = value.as_str().and_then(rekey) {
            *value = Value::String(new);
            changed = true;
        }
    }
    if changed { write_json(file, &all) } else { Ok(()) }
}

/// Rename a file or folder when the new one is not there yet. False when the rename failed.
fn move_path(old: &Path, new: &Path) -> bool {
    if !old.exists() || new.exists() {
        return true;
    }
    match std::fs::rename(old, new) {
        Ok(()) => true,
        Err(error) => {
            log::warn!("org rename: {} did not move: {error}", old.display());
            false
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The JSON object in `file`; None when there is no file. A file that does not parse is an error and stays as it is.
fn read_object(file: &Path) -> Result<Option<serde_json::Map<String, Value>>, String> {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| format!("{} doesn't read ({error})", file.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn read_map<T: serde::de::DeserializeOwned>(file: &Path) -> BTreeMap<String, T> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_json(file: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    nexus_desktop_core::atomic_file::write_atomic(file, &bytes).map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "org_rename_tests.rs"]
mod tests;
