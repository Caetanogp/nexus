use super::*;
use nexus_workbench::app_actions::mcp::Endpoint;

fn definition() -> Definition {
    Definition {
        name: "docs".into(),
        endpoint: Endpoint::Http {
            url: "https://example.com/mcp".into(),
            header_names: vec!["Authorization".into()],
        },
    }
}

#[test]
fn writes_only_the_disabled_definition() {
    let vault = Vault::Memory(Default::default());
    let original = r#"{"another-server":{"Authorization":"test-value"}}"#;
    vault.set(mcp::VAULT_ACCOUNT, original).expect("seed orphan");
    let mut settings = Settings::default();
    let expected = revision(&settings).expect("revision");
    append_disabled(&mut settings, &definition(), &vault, |current| {
        assert!(revision(current).expect("revision") == expected);
        Ok(())
    })
    .expect("saved");
    let [server] = settings.mcp_servers.as_slice() else {
        panic!("expected one saved server")
    };
    assert!(!server.enabled);
    assert_eq!(server.url.as_deref(), Some("https://example.com/mcp"));
    assert_eq!(server.secrets, ["Authorization"]);
    assert_eq!(vault.get(mcp::VAULT_ACCOUNT).as_deref(), Some(original));
}

#[test]
fn conflicts_and_failed_rechecks_leave_settings_and_vault_alone() {
    let vault = Vault::Memory(Default::default());
    let original = r#"{"DOCS":{"Authorization":"test-value"}}"#;
    let mut settings = Settings::default();
    vault.set(mcp::VAULT_ACCOUNT, original).expect("seed orphan");
    assert_eq!(
        append_disabled(&mut settings, &definition(), &vault, |_| panic!("orphan")),
        Err(Error::Conflict)
    );
    assert!(settings.mcp_servers.is_empty());
    assert_eq!(vault.get(mcp::VAULT_ACCOUNT).as_deref(), Some(original));
    vault.delete(mcp::VAULT_ACCOUNT).expect("remove test value");
    assert_eq!(
        append_disabled(&mut settings, &definition(), &vault, |_| Err(Error::Unavailable)),
        Err(Error::Unavailable)
    );
    assert!(settings.mcp_servers.is_empty());
    assert_eq!(vault.get(mcp::VAULT_ACCOUNT), None);
    append_disabled(&mut settings, &definition(), &vault, |_| Ok(())).expect("file admits a new name");
    assert_eq!(
        append_disabled(&mut settings, &definition(), &vault, |_| panic!("collision")),
        Err(Error::Conflict)
    );
    assert_eq!(settings.mcp_servers.len(), 1);
}

#[test]
fn strict_save_persists_disabled_and_preserves_malformed_settings() {
    let dir = tempfile::tempdir().expect("temporary settings folder");
    let file = dir.path().join("settings.json");
    let vault = Vault::Memory(Default::default());
    std::fs::write(&file, b"{ bad settings").expect("malformed fixture");
    assert_eq!(
        save_disabled_at(&file, true, &vault, &definition(), |_| panic!("unreadable settings")),
        Err(Error::Unavailable)
    );
    assert_eq!(std::fs::read(&file).expect("original file"), b"{ bad settings");
    settings::save(&file, &Settings::default()).expect("valid settings");
    let expected = revision(&settings::read_for_update(&file).expect("read settings")).expect("revision");
    save_disabled_at(&file, true, &vault, &definition(), |current| {
        assert!(revision(current).expect("revision") == expected);
        Ok(())
    })
    .expect("strict save");
    let saved = settings::read_for_update(&file).expect("read committed settings");
    assert_eq!(saved.mcp_servers.len(), 1);
    assert!(!saved.mcp_servers[0].enabled);
    assert_eq!(vault.get(mcp::VAULT_ACCOUNT), None);
}
