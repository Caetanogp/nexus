use super::*;
use serde_json::json;

const SERVERS: &[&str] = &["nexus", "nexus_app", "nexus_browser"];

#[test]
fn remove_only_deletes_the_reviewed_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.json");
    let desired = ["mcp(nexus_app/list_sessions)".to_string()];
    let other = [
        "mcp(nexus/createPage)",
        "mcp(nexus_app/terminal_run)",
        "mcp(nexus_browser/old-read)",
    ];
    let kept = [
        "mcp(nexus/*)",
        "mcp(nexus_app/terminal_*)",
        "mcp(custom/oldRead)",
        "command(rg)",
    ];
    let allow: Vec<_> = [desired[0].as_str()].into_iter().chain(other).chain(kept).collect();
    let mut config = json!({
        "userSettings": {
            "globalPermissionGrants": {
                "allow": allow,
                "ask": [other[0]],
                "deny": [other[1]]
            }
        }
    });
    fs::write(&path, config.to_string()).expect("write");
    let status = inspect(&path, &desired, SERVERS).expect("inspect");
    assert_eq!(status.other, other);
    assert_eq!(status.present, desired);

    let reviewed: Vec<_> = status.present.iter().chain(&status.other).cloned().collect();
    let after = remove(&path, &desired, SERVERS, GrantGroup::ReadOnly, &reviewed).expect("remove current");
    assert!(after.present.is_empty());
    assert_eq!(after.other, other);

    add(&path, &desired, SERVERS).expect("restore current");
    let after = remove(&path, &desired, SERVERS, GrantGroup::Other, &reviewed).expect("remove other");
    assert!(after.other.is_empty());
    assert_eq!(after.present, desired);
    let remaining: Vec<_> = kept.into_iter().chain([desired[0].as_str()]).collect();
    config["userSettings"]["globalPermissionGrants"]["allow"] = json!(remaining);
    assert_eq!(read_doc(&path).expect("read"), config);
}

#[test]
fn remove_preserves_other_rules_added_after_the_preview() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.json");
    let reviewed = ["mcp(nexus_app/oldRead)".to_string()];
    let newly_saved = "mcp(nexus_browser/anotherRead)";
    let config = json!({
        "userSettings": {
            "globalPermissionGrants": {"allow": [reviewed[0], newly_saved]}
        }
    });
    fs::write(&path, config.to_string()).expect("write");

    let after = remove(&path, &[], SERVERS, GrantGroup::Other, &reviewed).expect("remove");
    assert_eq!(after.other, [newly_saved]);
}

#[test]
fn writing_grants_preserves_config_key_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.json");
    let original = r#"{
  "zeta": true,
  "userSettings": {
    "theme": "dark",
    "globalPermissionGrants": {
      "deny": [],
      "allow": [
        "command(rg)"
      ],
      "ask": []
    },
    "language": "en"
  },
  "alpha": false
}
"#;
    fs::write(&path, original).expect("write");
    let desired = ["mcp(nexus/recall)".to_string()];

    add(&path, &desired, SERVERS).expect("add");
    assert_eq!(
        fs::read_to_string(&path).expect("read after add"),
        original.replace(r#""command(rg)""#, "\"command(rg)\",\n        \"mcp(nexus/recall)\"")
    );

    remove(&path, &desired, SERVERS, GrantGroup::ReadOnly, &desired).expect("remove");
    assert_eq!(fs::read_to_string(&path).expect("read after remove"), original);
}
