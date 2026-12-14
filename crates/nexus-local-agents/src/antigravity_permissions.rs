//! Antigravity's `userSettings.globalPermissionGrants` in `~/.gemini/config/config.json`.
//!
//! `agy acp` reads global MCP permission grants from `~/.gemini/config/config.json` under
//! `userSettings.globalPermissionGrants` (not `~/.gemini/antigravity-cli/settings.json`).
//! Reads `allow`, `ask`, and `deny` lists (`Deny > Ask > Allow`) and adds or removes requested
//! `allow` rules atomically under a directory lock while preserving every other setting and key order.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

const LOCK_NAME: &str = ".nexus-antigravity-config.lock";
const MAX_SYMLINK_DEPTH: usize = 32;

/// What `config.json` currently holds relative to a set of desired allow rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowlistStatus {
    /// Path to Antigravity's shared `config.json`.
    pub path: PathBuf,
    /// Desired rules not yet covered by `userSettings.globalPermissionGrants.allow`.
    pub missing: Vec<String>,
    /// Desired rules present verbatim in `userSettings.globalPermissionGrants.allow`.
    pub present: Vec<String>,
    /// Exact allow entries for the managed servers outside the desired set.
    pub other: Vec<String>,
    /// Wildcards (such as `mcp(nexus/*)`) covering rules not listed verbatim.
    pub covered_by: Vec<String>,
    /// Distinct `ask` or `deny` rules that override one or more desired rules (`Deny > Ask > Allow`).
    pub overridden_by: Vec<String>,
}

impl AllowlistStatus {
    /// True when every desired rule is allowed and no `ask` or `deny` rule overrides it.
    pub fn all_allowed(&self) -> bool {
        self.missing.is_empty() && self.overridden_by.is_empty()
    }
}

/// Which exact grants the person reviewed for removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantGroup {
    ReadOnly,
    Other,
}

impl GrantGroup {
    /// The saved allow entries in this group.
    pub fn rules(self, status: &AllowlistStatus) -> &[String] {
        match self {
            Self::ReadOnly => &status.present,
            Self::Other => &status.other,
        }
    }
}

/// Inspects `path`'s `userSettings.globalPermissionGrants` against `desired`.
/// A missing or empty file reports all `desired` rules as missing.
pub fn inspect(path: &Path, desired: &[String], servers: &[&str]) -> Result<AllowlistStatus, String> {
    let doc = read_doc(path)?;
    let grants = read_grants(&doc, path)?;
    Ok(summarize(path, desired, servers, &grants))
}

/// Adds every rule in `desired` that is not already covered by `userSettings.globalPermissionGrants.allow` in `path`.
/// Creates parent directories and the file when missing; preserves all other keys and rules.
pub fn add(path: &Path, desired: &[String], servers: &[&str]) -> Result<AllowlistStatus, String> {
    let target = resolve_target(path)?;
    let parent = parent_dir(&target);
    fs::create_dir_all(parent).map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    let _lock = lock(parent)?;

    let mut doc = read_doc(&target)?;
    let grants = read_grants(&doc, &target)?;
    let before = summarize(path, desired, servers, &grants);
    if before.missing.is_empty() {
        return Ok(before);
    }

    let root = doc.as_object_mut().expect("validated JSON object");
    let user_settings = ensure_object(root, "userSettings", "userSettings", &target)?;
    let grants_obj = ensure_object(
        user_settings,
        "globalPermissionGrants",
        "userSettings.globalPermissionGrants",
        &target,
    )?;
    let allow = grants_obj.entry("allow").or_insert_with(|| Value::Array(Vec::new()));
    if allow.is_null() {
        *allow = Value::Array(Vec::new());
    }
    let allow_arr = allow.as_array_mut().ok_or_else(|| {
        format!(
            "userSettings.globalPermissionGrants.allow in {} is not a JSON array.",
            target.display()
        )
    })?;

    for rule in &before.missing {
        allow_arr.push(Value::String(rule.clone()));
    }

    write_doc(&target, &doc)?;
    let updated = read_grants(&doc, &target)?;
    Ok(summarize(path, desired, servers, &updated))
}

/// Removes reviewed entries from one group, preserving the other group and wildcards.
pub fn remove(
    path: &Path,
    desired: &[String],
    servers: &[&str],
    group: GrantGroup,
    reviewed: &[String],
) -> Result<AllowlistStatus, String> {
    let target = resolve_target(path)?;
    let parent = parent_dir(&target);
    if !parent.exists() {
        return inspect(path, desired, servers);
    }
    let _lock = lock(parent)?;

    let mut doc = read_doc(&target)?;
    let grants = read_grants(&doc, &target)?;
    let before = summarize(path, desired, servers, &grants);
    let reviewed: HashSet<&str> = reviewed.iter().map(String::as_str).collect();
    let targets: HashSet<&str> = group
        .rules(&before)
        .iter()
        .map(String::as_str)
        .filter(|rule| reviewed.contains(rule))
        .collect();
    if targets.is_empty() {
        return Ok(before);
    }

    if let Some(allow_arr) = doc
        .as_object_mut()
        .and_then(|root| root.get_mut("userSettings"))
        .and_then(Value::as_object_mut)
        .and_then(|us| us.get_mut("globalPermissionGrants"))
        .and_then(Value::as_object_mut)
        .and_then(|grants| grants.get_mut("allow"))
        .and_then(Value::as_array_mut)
    {
        allow_arr.retain(|item| item.as_str().is_none_or(|rule| !targets.contains(rule)));
    }

    write_doc(&target, &doc)?;
    let updated = read_grants(&doc, &target)?;
    Ok(summarize(path, desired, servers, &updated))
}

#[derive(Default)]
struct Grants {
    allow: Vec<String>,
    ask: Vec<String>,
    deny: Vec<String>,
}

fn ensure_object<'a>(
    parent: &'a mut Map<String, Value>,
    key: &str,
    label: &str,
    path: &Path,
) -> Result<&'a mut Map<String, Value>, String> {
    let slot = parent.entry(key).or_insert_with(|| Value::Object(Map::new()));
    if slot.is_null() {
        *slot = Value::Object(Map::new());
    }
    slot.as_object_mut()
        .ok_or_else(|| format!("{label} in {} is not a JSON object.", path.display()))
}

fn summarize(path: &Path, desired: &[String], servers: &[&str], grants: &Grants) -> AllowlistStatus {
    let allow_set: HashSet<&str> = grants.allow.iter().map(String::as_str).collect();
    let mut seen_desired = HashSet::new();
    let mut missing = Vec::new();
    let mut present = Vec::new();
    let mut covered_by = Vec::new();
    let mut overridden_seen = HashSet::new();
    let mut overridden_by = Vec::new();

    for rule in desired {
        if !seen_desired.insert(rule.as_str()) {
            continue;
        }
        if allow_set.contains(rule.as_str()) {
            present.push(rule.clone());
        } else if let Some(wildcard) = covering_rule(rule, &grants.allow) {
            if !covered_by.iter().any(|entry| entry == wildcard) {
                covered_by.push(wildcard.to_string());
            }
        } else {
            missing.push(rule.clone());
        }

        for blocking in grants.deny.iter().chain(grants.ask.iter()) {
            if rule_matches(blocking, rule) && overridden_seen.insert(blocking.as_str()) {
                overridden_by.push(blocking.clone());
            }
        }
    }

    let mut seen_other = HashSet::new();
    let other = grants
        .allow
        .iter()
        .filter(|rule| !seen_desired.contains(rule.as_str()) && is_exact_rule_for(rule, servers))
        .filter(|rule| seen_other.insert(rule.as_str()))
        .cloned()
        .collect();

    AllowlistStatus {
        path: path.to_path_buf(),
        missing,
        present,
        other,
        covered_by,
        overridden_by,
    }
}

fn is_exact_rule_for(rule: &str, servers: &[&str]) -> bool {
    let Some((server, tool)) = rule
        .strip_prefix("mcp(")
        .and_then(|rule| rule.strip_suffix(')'))
        .and_then(|rule| rule.split_once('/'))
    else {
        return false;
    };
    servers.contains(&server)
        && !tool.is_empty()
        && tool
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// Finds a broader rule in `entries` whose glob pattern covers `rule`.
fn covering_rule<'a>(rule: &str, entries: &'a [String]) -> Option<&'a str> {
    entries
        .iter()
        .map(String::as_str)
        .find(|entry| rule_matches(entry, rule))
}

/// Matches an exact rule or an `mcp(...)` glob pattern (supporting `*` wildcards) against `target`.
fn rule_matches(pattern: &str, target: &str) -> bool {
    if pattern == target {
        return true;
    }
    let (Some(pat_inner), Some(tgt_inner)) = (
        pattern.strip_prefix("mcp(").and_then(|s| s.strip_suffix(')')),
        target.strip_prefix("mcp(").and_then(|s| s.strip_suffix(')')),
    ) else {
        return false;
    };
    if pat_inner == "*" {
        return true;
    }
    match (pat_inner.split_once('/'), tgt_inner.split_once('/')) {
        (Some((ps, pt)), Some((ts, tt))) => glob_matches(ps, ts) && glob_matches(pt, tt),
        _ => false,
    }
}

/// Simple `*`-only glob matching over ASCII/UTF-8 slices without backtracking blowup.
fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((star_pi, star_ti)) = star {
            let next_ti = star_ti + 1;
            star = Some((star_pi, next_ti));
            ti = next_ti;
            pi = star_pi + 1;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn read_doc(path: &Path) -> Result<Value, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Value::Object(Map::new())),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let doc: Value =
        serde_json::from_str(&text).map_err(|error| format!("{} is not valid JSON: {error}", path.display()))?;
    if !doc.is_object() {
        return Err(format!("{} must contain a JSON object.", path.display()));
    }
    Ok(doc)
}

fn read_grants(doc: &Value, path: &Path) -> Result<Grants, String> {
    let Some(user_settings) = doc.get("userSettings") else {
        return Ok(Grants::default());
    };
    if user_settings.is_null() {
        return Ok(Grants::default());
    }
    let Some(user_settings) = user_settings.as_object() else {
        return Err(format!("userSettings in {} is not a JSON object.", path.display()));
    };
    let Some(grants) = user_settings.get("globalPermissionGrants") else {
        return Ok(Grants::default());
    };
    if grants.is_null() {
        return Ok(Grants::default());
    }
    let Some(grants) = grants.as_object() else {
        return Err(format!(
            "userSettings.globalPermissionGrants in {} is not a JSON object.",
            path.display()
        ));
    };
    Ok(Grants {
        allow: read_string_list(grants, "allow", path)?,
        ask: read_string_list(grants, "ask", path)?,
        deny: read_string_list(grants, "deny", path)?,
    })
}

fn read_string_list(grants: &Map<String, Value>, key: &str, path: &Path) -> Result<Vec<String>, String> {
    let Some(value) = grants.get(key) else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let Some(items) = value.as_array() else {
        return Err(format!(
            "userSettings.globalPermissionGrants.{key} in {} is not a JSON array.",
            path.display()
        ));
    };
    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return Err(format!(
                "userSettings.globalPermissionGrants.{key} in {} contains a non-string entry.",
                path.display()
            ));
        };
        entries.push(text.to_string());
    }
    Ok(entries)
}

/// Resolves symlinks (including dangling ones) up to a bounded depth so dotfiles checkouts keep their link.
fn resolve_target(path: &Path) -> Result<PathBuf, String> {
    let mut current = path.to_path_buf();
    for _ in 0..MAX_SYMLINK_DEPTH {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&current)
                    .map_err(|error| format!("Could not read symlink {}: {error}", current.display()))?;
                current = if target.is_absolute() {
                    target
                } else {
                    parent_dir(&current).join(target)
                };
            }
            Ok(_) => return Ok(current),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(error) => return Err(format!("Could not inspect {}: {error}", current.display())),
        }
    }
    Err(format!("Too many symlink levels resolving {}.", path.display()))
}

fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn lock(dir: &Path) -> Result<File, String> {
    let lock_path = dir.join(LOCK_NAME);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|error| format!("Could not open {}: {error}", lock_path.display()))?;
    file.lock()
        .map_err(|error| format!("Could not lock {}: {error}", lock_path.display()))?;
    Ok(file)
}

fn write_doc(target: &Path, doc: &Value) -> Result<(), String> {
    let mut text =
        serde_json::to_string_pretty(doc).map_err(|error| format!("Could not format {}: {error}", target.display()))?;
    text.push('\n');

    let existing_meta = match fs::metadata(target) {
        Ok(meta) => {
            if meta.permissions().readonly() {
                return Err(format!("{} is read-only.", target.display()));
            }
            Some(meta)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not inspect {}: {error}", target.display())),
    };

    let parent = parent_dir(target);
    fs::create_dir_all(parent).map_err(|error| format!("Could not create {}: {error}", parent.display()))?;

    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("Could not stage {}: {error}", target.display()))?;
    tmp.write_all(text.as_bytes())
        .map_err(|error| format!("Could not write {}: {error}", target.display()))?;
    if let Some(meta) = existing_meta {
        tmp.as_file()
            .set_permissions(meta.permissions())
            .map_err(|error| format!("Could not copy permissions for {}: {error}", target.display()))?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|error| format!("Could not sync {}: {error}", target.display()))?;
    tmp.persist(target)
        .map_err(|error| format!("Could not save {}: {}", target.display(), error.error))?;
    Ok(())
}

#[cfg(test)]
#[path = "antigravity_permissions_other_tests.rs"]
mod other_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SERVERS: &[&str] = &["nexus", "nexus_app", "nexus_browser"];

    fn rules() -> Vec<String> {
        vec!["mcp(nexus/recall)".into(), "mcp(nexus/listPages)".into()]
    }

    #[test]
    fn missing_file_reports_all_rules_missing_and_add_creates_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(".gemini/config/config.json");

        let before = inspect(&path, &rules(), SERVERS).expect("inspect");
        assert_eq!(before.missing, rules());
        assert!(before.present.is_empty());
        assert!(before.overridden_by.is_empty());
        assert!(!before.all_allowed());

        let after = add(&path, &rules(), SERVERS).expect("add");
        assert!(after.all_allowed());
        assert_eq!(after.present, rules());

        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(
            saved,
            json!({
                "userSettings": {
                    "globalPermissionGrants": {
                        "allow": ["mcp(nexus/recall)", "mcp(nexus/listPages)"]
                    }
                }
            })
        );
    }

    #[test]
    fn add_preserves_other_settings_and_rules_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            serde_json::to_string_pretty(&json!({
                "plugins": { "enabled": ["foo"] },
                "userSettings": {
                    "theme": "dark",
                    "globalPermissionGrants": {
                        "allow": ["command(git status)", "mcp(nexus/recall)"],
                        "ask": ["mcp(nexus/createPage)"],
                        "deny": ["write_file(.env)"]
                    }
                }
            }))
            .expect("json"),
        )
        .expect("write");

        let mut expanded = rules();
        expanded.extend([
            "mcp(nexus_app/list_sessions)".into(),
            "mcp(nexus_browser/browser_read)".into(),
        ]);

        let status = inspect(&path, &expanded, SERVERS).expect("inspect");
        assert_eq!(status.present, vec!["mcp(nexus/recall)"]);
        assert_eq!(status.missing, expanded[1..]);
        assert!(status.overridden_by.is_empty());

        let after = add(&path, &expanded, SERVERS).expect("add");
        assert!(after.all_allowed());
        let again = add(&path, &expanded, SERVERS).expect("add again");
        assert!(again.all_allowed());
        assert_eq!(again.present, expanded);

        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(
            saved,
            json!({
                "plugins": { "enabled": ["foo"] },
                "userSettings": {
                    "theme": "dark",
                    "globalPermissionGrants": {
                        "allow": [
                            "command(git status)", "mcp(nexus/recall)", "mcp(nexus/listPages)",
                            "mcp(nexus_app/list_sessions)", "mcp(nexus_browser/browser_read)"
                        ],
                        "ask": ["mcp(nexus/createPage)"],
                        "deny": ["write_file(.env)"]
                    }
                }
            })
        );
    }

    #[test]
    fn wildcard_and_glob_rules_cover_without_adding_duplicates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            r#"{"userSettings":{"globalPermissionGrants":{"allow":["mcp(nexus/list*)","mcp(*/*)"]}}}"#,
        )
        .expect("write");

        let status = inspect(&path, &rules(), SERVERS).expect("inspect");
        assert!(status.all_allowed());
        assert!(status.present.is_empty());
        assert_eq!(status.covered_by, ["mcp(*/*)", "mcp(nexus/list*)"]);

        let after = add(&path, &rules(), SERVERS).expect("add");
        assert!(after.all_allowed());
        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(
            saved,
            json!({"userSettings": {"globalPermissionGrants": {"allow": ["mcp(nexus/list*)", "mcp(*/*)"]}}})
        );
    }

    #[test]
    fn deny_and_ask_rules_override_allow_status() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            serde_json::to_string_pretty(&json!({
                "userSettings": {
                    "globalPermissionGrants": {
                        "allow": ["mcp(nexus/recall)", "mcp(nexus/listPages)"],
                        "ask": ["mcp(nexus/list*)"],
                        "deny": ["mcp(nexus/recall)"]
                    }
                }
            }))
            .expect("json"),
        )
        .expect("write");

        let status = inspect(&path, &rules(), SERVERS).expect("inspect");
        assert!(status.missing.is_empty());
        assert!(!status.all_allowed());
        assert_eq!(
            status.overridden_by,
            vec!["mcp(nexus/recall)".to_string(), "mcp(nexus/list*)".to_string()]
        );
    }

    #[test]
    fn duplicate_desired_rules_are_deduplicated() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        let dupes = vec!["mcp(nexus/recall)".into(), "mcp(nexus/recall)".into()];

        let after = add(&path, &dupes, SERVERS).expect("add");
        assert_eq!(after.present, vec!["mcp(nexus/recall)"]);
        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(
            saved,
            json!({"userSettings": {"globalPermissionGrants": {"allow": ["mcp(nexus/recall)"]}}})
        );
    }

    #[test]
    fn remove_deletes_only_matching_rules_and_keeps_user_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            r#"{"plugins":{},"userSettings":{"globalPermissionGrants":{"allow":["command(rg)","mcp(nexus/recall)","mcp(nexus/listPages)"]}}}"#,
        )
        .expect("write");

        let after = remove(&path, &rules(), SERVERS, GrantGroup::ReadOnly, &rules()).expect("remove");
        assert_eq!(after.missing, rules());
        assert!(after.present.is_empty());

        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(
            saved,
            json!({"plugins": {}, "userSettings": {"globalPermissionGrants": {"allow": ["command(rg)"]}}})
        );
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_creates_target_without_replacing_link() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("dotfiles/config.json");
        let link = dir.path().join(".gemini/config/config.json");
        fs::create_dir_all(link.parent().expect("link parent")).expect("mkdir");
        symlink(&target, &link).expect("symlink");

        let before = inspect(&link, &rules(), SERVERS).expect("inspect");
        assert_eq!(before.missing, rules());

        let after = add(&link, &rules(), SERVERS).expect("add");
        assert!(after.all_allowed());
        assert!(
            fs::symlink_metadata(&link)
                .expect("symlink metadata")
                .file_type()
                .is_symlink()
        );
        assert!(target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn readonly_file_refuses_to_overwrite() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(&path, "{}").expect("write");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).expect("chmod");

        let err = add(&path, &rules(), SERVERS).expect_err("should refuse readonly");
        assert!(err.contains("read-only"), "{err}");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("restore perms");
    }

    #[test]
    fn invalid_json_or_shape_fails_without_overwriting() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(&path, "{not json").expect("write");
        assert!(inspect(&path, &rules(), SERVERS).is_err());
        assert!(add(&path, &rules(), SERVERS).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read"), "{not json");

        fs::write(&path, r#"{"userSettings": "bad"}"#).expect("write");
        assert!(add(&path, &rules(), SERVERS).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read"), r#"{"userSettings": "bad"}"#);

        fs::write(&path, r#"{"userSettings": {"globalPermissionGrants": "bad"}}"#).expect("write");
        assert!(add(&path, &rules(), SERVERS).is_err());

        fs::write(
            &path,
            r#"{"userSettings": {"globalPermissionGrants": {"allow": "bad"}}}"#,
        )
        .expect("write");
        assert!(add(&path, &rules(), SERVERS).is_err());
    }
}
