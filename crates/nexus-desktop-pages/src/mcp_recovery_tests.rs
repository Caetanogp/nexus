use super::{Change, McpServer, VAULT_ACCOUNT, Values, apply, save};
use crate::desktop_settings::TempFile;
use nexus_desktop_core::{secrets::Vault, settings};
use nexus_desktop_mcp::mcp::values;

fn server(name: &str) -> McpServer {
    serde_json::from_value(serde_json::json!({"name":name,"command":"srv","secrets":["KEY"]})).unwrap()
}

fn fixture(id: &str) -> (TempFile, Vault) {
    let file = TempFile::new(id);
    file.update(|settings| {
        settings.mcp_servers = vec![server("Nexus"), server("nexus_browser"), server("Docs")];
        Ok(())
    })
    .unwrap();
    let vault = Vault::Memory(Default::default());
    vault.set(VAULT_ACCOUNT,r#"{"Nexus":{"KEY":"one"},"nexus_browser":{"KEY":"two"},"Docs":{"KEY":"keep"},"docs":{"KEY":"wrong-case"},"new":{"KEY":"stale"}}"#).unwrap();
    (file, vault)
}

#[test]
fn rename_then_remove_preserves_unmodified_values() {
    let (file, vault) = fixture("rename-first");
    let mut rows = settings::load(file.path()).mcp_servers;
    rows[0].name = "available".into();
    file.update_with_rollback(|s| edit(s, rows.clone(), &Values::new(), &vault))
        .expect("first rename");
    assert_eq!(settings::load(file.path()).mcp_servers, rows);
    let saved = values(&vault);
    assert_eq!(saved.len(), 4);
    assert!(!saved.contains_key("available"));
    assert_eq!(saved["new"]["KEY"], "stale");
    assert_eq!(saved["docs"]["KEY"], "wrong-case");
    assert_eq!(saved["nexus_browser"]["KEY"], "two");
    assert_eq!(saved["Docs"]["KEY"], "keep");
    rows.remove(1);
    file.update_with_rollback(|s| edit(s, rows, &Values::new(), &vault))
        .expect("last removal");
    assert_eq!(values(&vault).len(), 3);
    assert!(!values(&vault).contains_key("nexus_browser"));
    assert_eq!(values(&vault)["Docs"]["KEY"], "keep");
}

#[test]
fn remove_then_rename_accepts_only_fresh_values() {
    let (file, vault) = fixture("remove-first");
    let mut rows = settings::load(file.path()).mcp_servers;
    rows.remove(0);
    file.update_with_rollback(|s| edit(s, rows.clone(), &Values::new(), &vault))
        .expect("first removal");
    rows[0].name = "available".into();
    let given = serde_json::from_str(r#"{"available":{"KEY":"fresh"}}"#).unwrap();
    file.update_with_rollback(|s| edit(s, rows, &given, &vault))
        .expect("last rename");
    assert_eq!(values(&vault)["available"]["KEY"], "fresh");
    assert!(!values(&vault).contains_key("nexus_browser"));
}

#[test]
fn recovery_rejects_substitution_and_invalid_edits_before_vault_changes() {
    let (file, vault) = fixture("invalid-recovery");
    let original = settings::load(file.path()).mcp_servers;
    let before = values(&vault);
    let mut modified = server("Nexus");
    modified.enabled = false;
    for rows in [
        vec![server("Nexus"), server("Nexus")],
        vec![modified],
        vec![server("nexus_app")],
        vec![server("bad name")],
        vec![server("Nexus"), server("Docs"), server("docs")],
    ] {
        assert!(
            file.update_with_rollback(|s| edit(s, rows.clone(), &Values::new(), &vault))
                .is_err()
        );
        assert!(file.update(|s| apply(s, rows)).is_err());
    }
    let given = serde_json::from_str(r#"{"Nexus":{"KEY":"changed"}}"#).unwrap();
    assert!(
        file.update_with_rollback(|s| edit(s, vec![server("Nexus")], &given, &vault))
            .is_err()
    );
    assert_eq!(values(&vault), before);
    assert_eq!(settings::load(file.path()).mcp_servers, original);
}

#[test]
fn last_rename_cannot_revive_a_stale_target() {
    let (file, vault) = fixture("stale-target");
    let before = std::fs::read(file.path()).expect("settings before rename");
    let original = vault.get(VAULT_ACCOUNT);
    for target in ["new", "NEW", "docs"] {
        let given = Values::from([(target.into(), [("KEY".into(), "fresh".into())].into())]);
        let result = file.update_with_rollback(|s| edit(s, vec![server(target)], &given, &vault));
        assert!(result.is_err());
        assert_eq!(std::fs::read(file.path()).expect("unchanged settings"), before);
        assert_eq!(vault.get(VAULT_ACCOUNT), original);
    }
}

#[test]
fn failed_settings_save_restores_the_original_vault() {
    let (file, vault) = fixture("failed-persist");
    let before = vault.get(VAULT_ACCOUNT);
    let result = file.update_with_rollback(|settings| {
        let change = edit(settings, vec![server("Docs")], &Values::new(), &vault)?;
        assert_ne!(vault.get(VAULT_ACCOUNT), before);
        // A directory at the destination makes the final rename fail on every platform.
        std::fs::rename(file.path(), file.path().with_extension("saved")).unwrap();
        std::fs::create_dir(file.path()).unwrap();
        Ok(change)
    });
    assert!(result.is_err());
    assert_eq!(vault.get(VAULT_ACCOUNT), before);
}

#[test]
fn failed_settings_save_removes_new_vault_entry() {
    let file = TempFile::new("failed-new");
    let vault = Vault::Memory(Default::default());
    let given = serde_json::from_str(r#"{"Docs":{"KEY":"fresh"}}"#).unwrap();
    let result = file.update_with_rollback(|settings| {
        let change = edit(settings, vec![server("Docs")], &given, &vault)?;
        std::fs::create_dir_all(file.path()).unwrap();
        Ok(change)
    });
    assert!(result.is_err());
    assert!(vault.get(VAULT_ACCOUNT).is_none());
}

#[test]
fn failed_settings_save_reports_rollback_failure() {
    let file = TempFile::new("failed-rollback");
    let path = file.path().with_extension("vault");
    let vault = Vault::File(path.clone());
    let given = serde_json::from_str(r#"{"Docs":{"KEY":"fresh"}}"#).unwrap();
    let result = file.update_with_rollback(|settings| {
        let change = edit(settings, vec![server("Docs")], &given, &vault)?;
        std::fs::create_dir_all(file.path()).unwrap();
        std::fs::rename(&path, path.with_extension("saved")).unwrap();
        std::fs::create_dir(&path).unwrap();
        Ok(change)
    });
    let error = result.unwrap_err();
    assert!(error.contains("Could not save the settings"), "{error}");
    assert!(error.contains("Could not restore MCP credentials"), "{error}");
}

fn edit<'a>(
    settings: &mut settings::Settings,
    updated: Vec<McpServer>,
    given: &Values,
    vault: &'a Vault,
) -> Result<(Values, impl FnOnce() -> Result<(), String> + use<'a>), String> {
    let expected = settings.mcp_servers.clone();
    save(settings, Change::Edit { expected, updated }, given, vault)
}

#[test]
fn concurrent_edit_cannot_prune_a_new_server_or_its_secret() {
    let file = TempFile::new("concurrent-edit");
    let vault = Vault::Memory(Default::default());
    let original = settings::load(file.path()).mcp_servers;
    let mut updated = original.clone();
    updated.push(server("editor"));
    let given = serde_json::from_str(r#"{"other":{"KEY":"concurrent"}}"#).unwrap();
    file.update_with_rollback(|s| save(s, Change::Append(vec![server("other")]), &given, &vault))
        .unwrap();
    let result = file.update_with_rollback(|s| {
        save(
            s,
            Change::Edit {
                expected: original,
                updated,
            },
            &Values::new(),
            &vault,
        )
    });
    assert!(result.is_err());
    assert_eq!(settings::load(file.path()).mcp_servers, [server("other")]);
    assert_eq!(values(&vault)["other"]["KEY"], "concurrent");
}

#[test]
fn concurrent_append_preserves_catalog_and_batch_additions() {
    let file = TempFile::new("concurrent-append");
    let vault = Vault::Memory(Default::default());
    let single = vec![server("catalog")];
    let batch = vec![server("first"), server("second")];
    let given = serde_json::from_str(r#"{"catalog":{"KEY":"fresh"}}"#).unwrap();
    file.update_with_rollback(|s| save(s, Change::Append(single), &given, &vault))
        .unwrap();
    file.update_with_rollback(|s| save(s, Change::Append(batch), &Values::new(), &vault))
        .unwrap();
    assert_eq!(
        settings::load(file.path()).mcp_servers,
        [server("catalog"), server("first"), server("second")]
    );
    assert_eq!(values(&vault)["catalog"]["KEY"], "fresh");
    let conflict = vec![server("CATALOG")];
    assert!(
        file.update_with_rollback(|s| save(s, Change::Append(conflict), &Values::new(), &vault))
            .is_err()
    );
    assert_eq!(values(&vault)["catalog"]["KEY"], "fresh");
}

#[test]
fn unrelated_append_and_edit_preserve_legacy_rows() {
    let (file, vault) = fixture("unrelated-edit");
    let mut rows = settings::load(file.path()).mcp_servers;
    rows.push(server("valid"));
    file.update_with_rollback(|s| save(s, Change::Append(vec![server("valid")]), &Values::new(), &vault))
        .expect("append");
    rows[2].enabled = false;
    file.update_with_rollback(|s| edit(s, rows.clone(), &Values::new(), &vault))
        .expect("edit");
    assert_eq!(settings::load(file.path()).mcp_servers, rows);
    assert_eq!(values(&vault)["Nexus"]["KEY"], "one");
    assert_eq!(values(&vault)["nexus_browser"]["KEY"], "two");
    assert_eq!(values(&vault)["Docs"]["KEY"], "keep");
}

#[test]
fn forged_plugin_cannot_read_settings_indicators_from_the_plugin_vault() {
    let vault = Vault::Memory(Default::default());
    vault
        .set(
            nexus_desktop_core::plugins::session::VAULT_ACCOUNT,
            r#"{"forged":{"KEY":"plugin"}}"#,
        )
        .unwrap();
    vault.set(VAULT_ACCOUNT, r#"{"Docs":{"KEY":"settings"}}"#).unwrap();
    let mut forged = server("forged");
    forged.plugin = Some("/plugin".into());
    let settings = settings::Settings {
        mcp_servers: vec![forged, server("Docs")],
        ..Default::default()
    };
    let rows = super::settings_rows(settings, &vault);
    assert!(rows[0].saved.is_empty());
    assert!(rows[1].saved.contains("KEY"));
}

#[test]
fn forged_plugin_without_secrets_is_inactive_in_settings_and_at_launch() {
    let mut forged = server("forged");
    forged.plugin = Some("/plugin".into());
    forged.secrets.clear();
    assert!(forged.enabled);
    let settings = settings::Settings {
        mcp_servers: vec![forged],
        ..Default::default()
    };
    assert!(nexus_desktop_services::mcp::settings_servers(&settings).is_empty());
    let rows = super::settings_rows(settings, &Vault::Memory(Default::default()));
    assert_eq!(rows[0].status(), super::Status::PluginOrigin);
    assert_eq!(rows[0].status().label(), "Inactive");
}

#[test]
fn held_settings_lock_prevents_vault_changes_until_retry() {
    let file = TempFile::new("locked-vault");
    let vault = Vault::Memory(Default::default());
    let given = serde_json::from_str(r#"{"Docs":{"KEY":"fresh"}}"#).unwrap();
    std::fs::create_dir_all(file.path().parent().unwrap()).unwrap();
    let lock = std::fs::File::create(file.path().with_extension("json.lock")).unwrap();
    lock.try_lock().unwrap();
    let mut entered = false;
    let result = file.update_with_rollback(|s| {
        entered = true;
        edit(s, vec![server("Docs")], &given, &vault)
    });
    assert!(!entered);
    assert!(result.unwrap_err().contains("Try again"));
    assert!(vault.get(VAULT_ACCOUNT).is_none());
    assert!(!file.path().exists());
    drop(lock);
    file.update_with_rollback(|s| edit(s, vec![server("Docs")], &given, &vault))
        .unwrap();
    assert_eq!(settings::load(file.path()).mcp_servers, [server("Docs")]);
    assert_eq!(values(&vault)["Docs"]["KEY"], "fresh");
}

#[test]
fn disabled_settings_markers_match_after_save_without_runtime_values() {
    let file = TempFile::new("disabled-markers");
    let vault = Vault::Memory(Default::default());
    let mut off = server("Docs");
    off.enabled = false;
    off.secrets.extend(["EMPTY".into(), "OTHER".into()]);
    let (settings, ()) = file
        .update(|s| {
            s.mcp_servers.push(off.clone());
            Ok(())
        })
        .unwrap();
    vault
        .set(
            VAULT_ACCOUNT,
            r#"{"Docs":{"KEY":"saved","EMPTY":"","other":"wrong","EXTRA":"unused"},"docs":{"OTHER":"wrong"}}"#,
        )
        .unwrap();
    let before = super::settings_rows(settings, &vault);
    assert_eq!(before[0].saved, ["KEY".to_string()].into());
    assert_eq!(before[0].status(), super::Status::Off);
    assert!(nexus_desktop_mcp::mcp::saved_for(&[off.clone()], &vault).is_empty());
    let (settings, kept) = file
        .update_with_rollback(|s| edit(s, vec![off], &Values::new(), &vault))
        .unwrap();
    assert_eq!(before, super::rows(settings.mcp_servers, &kept));
}

#[test]
fn invalid_disabled_and_plugin_rows_never_show_saved_markers() {
    let mut invalid = server("bad name");
    invalid.enabled = false;
    let mut forged = server("Docs");
    forged.plugin = Some("/plugin".into());
    let saved = serde_json::from_str(r#"{"bad name":{"KEY":"invalid"},"Docs":{"KEY":"saved"}}"#).unwrap();
    let rows = super::rows(vec![invalid, forged, server("Docs")], &saved);
    assert_eq!(rows[0].status().label(), "Inactive");
    assert!(rows[0].saved.is_empty());
    assert!(rows[1].saved.is_empty());
    assert!(rows[2].saved.contains("KEY"));
}

#[test]
fn malformed_credentials_stop_the_save_without_changing_either_store() {
    let (file, vault) = fixture("malformed-credentials");
    let before = std::fs::read(file.path()).unwrap();
    let malformed = r#"{"Docs":{"KEY":false}}"#;
    vault.set(VAULT_ACCOUNT, malformed).unwrap();
    let given = serde_json::from_str(r#"{"Docs":{"KEY":"replacement"}}"#).unwrap();
    let error = file
        .update_with_rollback(|s| edit(s, vec![server("Docs")], &given, &vault))
        .unwrap_err();
    assert_eq!(vault.try_get(VAULT_ACCOUNT).unwrap().as_deref(), Some(malformed));
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
    assert!(error.contains("preserve"), "{error}");
}

#[test]
fn unreadable_vault_stays_intact_when_saving_new_values() {
    let file = TempFile::new("unreadable-mcp-vault");
    file.update(|_| Ok(())).unwrap();
    let before = std::fs::read(file.path()).unwrap();
    let path = file.path().with_extension("vault");
    std::fs::write(&path, b"unreadable").unwrap();
    let vault = Vault::File(path.clone());
    let given = serde_json::from_str(r#"{"Docs":{"KEY":"replacement"}}"#).unwrap();
    let error = file
        .update_with_rollback(|s| edit(s, vec![server("Docs")], &given, &vault))
        .unwrap_err();
    assert!(error.contains("preserve"), "{error}");
    assert_eq!(std::fs::read(path).unwrap(), b"unreadable");
    assert_eq!(std::fs::read(file.path()).unwrap(), before);
}

fn forged(name: &str) -> McpServer {
    let mut row = server(name);
    row.plugin = Some("/plugin".into());
    row
}

#[test]
fn inactive_siblings_can_be_removed_in_either_order() {
    for second in [forged("second"), server("bad name")] {
        for first in [0, 1] {
            let file = TempFile::new("inactive-siblings");
            let vault = Vault::Memory(Default::default());
            let mut rows = vec![forged("first"), second.clone(), server("Docs")];
            file.update(|s| {
                s.mcp_servers = rows.clone();
                Ok(())
            })
            .unwrap();
            vault.set(VAULT_ACCOUNT, r#"{"Docs":{"KEY":"keep"}}"#).unwrap();
            let plugins = nexus_desktop_core::plugins::session::VAULT_ACCOUNT;
            vault.set(plugins, "untouched").unwrap();
            for index in [first, 0] {
                rows.remove(index);
                file.update_with_rollback(|s| edit(s, rows.clone(), &Values::new(), &vault))
                    .unwrap();
                let settings = settings::load(file.path());
                assert_eq!(settings.mcp_servers, rows);
                assert_eq!(
                    nexus_desktop_services::mcp::settings_servers(&settings),
                    [server("Docs")]
                );
                assert_eq!(values(&vault)["Docs"]["KEY"], "keep");
                assert_eq!(vault.get(plugins).as_deref(), Some("untouched"));
            }
        }
    }
}

#[test]
fn inactive_exceptions_are_exact_and_never_accept_credentials() {
    for legacy in [forged("legacy"), server("bad name")] {
        let file = TempFile::new("inactive-exceptions");
        let vault = Vault::Memory(Default::default());
        file.update(|s| {
            s.mcp_servers.push(legacy.clone());
            Ok(())
        })
        .unwrap();
        let mut changed = legacy.clone();
        changed.command = Some("other".into());
        let given = Values::from([(legacy.name.clone(), [("KEY".into(), "new".into())].into())]);
        for (rows, credentials) in [
            (vec![legacy.clone(), legacy.clone()], Values::new()),
            (vec![changed], Values::new()),
            (vec![legacy.clone()], given),
        ] {
            assert!(
                file.update_with_rollback(|s| edit(s, rows, &credentials, &vault))
                    .is_err()
            );
        }
        assert_eq!(settings::load(file.path()).mcp_servers, [legacy]);
        assert!(vault.get(VAULT_ACCOUNT).is_none());
    }
}

#[test]
fn repairing_a_plugin_origin_cannot_inherit_credentials_at_the_same_name() {
    let file = TempFile::new("plugin-repair");
    let vault = Vault::Memory(Default::default());
    file.update(|s| {
        s.mcp_servers.push(forged("Docs"));
        Ok(())
    })
    .unwrap();
    vault.set(VAULT_ACCOUNT, r#"{"Docs":{"KEY":"stale"}}"#).unwrap();
    assert!(
        file.update_with_rollback(|s| { save(s, Change::Append(vec![server("docs")]), &Values::new(), &vault) })
            .is_err()
    );
    assert_eq!(values(&vault)["Docs"]["KEY"], "stale");
    assert!(
        file.update_with_rollback(|s| edit(s, vec![server("Docs")], &Values::new(), &vault))
            .is_err()
    );
    assert_eq!(values(&vault)["Docs"]["KEY"], "stale");
    assert_eq!(settings::load(file.path()).mcp_servers, [forged("Docs")]);
}

#[test]
fn malformed_settings_stop_a_secretless_append_before_either_store_changes() {
    let (file, vault) = fixture("invalid-settings-append");
    let before = vault.try_get(VAULT_ACCOUNT).unwrap();
    let malformed = br#"{"mcpServers":"private-marker"}"#;
    std::fs::write(file.path(), malformed).unwrap();
    let mut added = server("extra");
    added.secrets.clear();
    let result = file.update_with_rollback(|s| save(s, Change::Append(vec![added]), &Values::new(), &vault));
    assert_eq!(std::fs::read(file.path()).unwrap(), malformed);
    assert_eq!(vault.try_get(VAULT_ACCOUNT).unwrap(), before);
    let error = result.unwrap_err();
    assert!(error.contains("settings") && !error.contains("private-marker"));
}

#[test]
fn missing_settings_allow_append_without_losing_unrelated_credentials() {
    let file = TempFile::new("missing-settings-append");
    let vault = Vault::Memory(Default::default());
    let original = r#"{ "lost": {"KEY":"keep"} }"#;
    vault.set(VAULT_ACCOUNT, original).unwrap();
    let conflict = file.update_with_rollback(|s| save(s, Change::Append(vec![server("lost")]), &Values::new(), &vault));
    assert!(conflict.is_err());
    assert!(!file.path().exists());
    assert_eq!(
        vault.try_get(VAULT_ACCOUNT).expect("read original entry").as_deref(),
        Some(original)
    );
    for name in ["first", "second"] {
        let mut added = server(name);
        added.secrets.clear();
        file.update_with_rollback(|s| save(s, Change::Append(vec![added]), &Values::new(), &vault))
            .unwrap();
        assert_eq!(vault.try_get(VAULT_ACCOUNT).unwrap().as_deref(), Some(original));
    }
    assert_eq!(settings::load(file.path()).mcp_servers.len(), 2);
}

#[test]
fn an_unrelated_append_cannot_release_an_orphaned_vault_name() {
    let file = TempFile::new("orphan-after-append");
    let vault = Vault::Memory(Default::default());
    let original = r#"{ "mail": {"KEY":"keep"} }"#;
    vault.set(VAULT_ACCOUNT, original).expect("seed orphan");
    let mut docs = server("docs");
    docs.secrets.clear();
    file.update_with_rollback(|s| save(s, Change::Append(vec![docs]), &Values::new(), &vault))
        .expect("append docs");
    let before = std::fs::read(file.path()).expect("saved settings");
    for target in ["mail", "Mail"] {
        let result =
            file.update_with_rollback(|s| save(s, Change::Append(vec![server(target)]), &Values::new(), &vault));
        assert!(result.is_err());
        assert_eq!(std::fs::read(file.path()).expect("unchanged settings"), before);
        assert_eq!(vault.get(VAULT_ACCOUNT).as_deref(), Some(original));
    }
}
