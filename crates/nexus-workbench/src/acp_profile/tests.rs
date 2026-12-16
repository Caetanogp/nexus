use super::*;
use serde_json::json;

fn scope() -> LocalScope {
    LocalScope {
        installation: Uuid::new_v4(),
        user: Uuid::new_v4(),
    }
}

fn request() -> serde_json::Value {
    let command = if cfg!(windows) {
        r"C:\bin\agent.exe"
    } else {
        "/opt/agent"
    };
    json!({"version":1,"name":"One","protocol":"acp","command":command})
}

#[test]
fn portable_boundary_is_closed_and_redacts_values() {
    assert!(Profile::parse(r#"[1,"One","acp","/opt/agent",[],[],[]]"#).is_err());
    let base = request();
    for extra in [
        json!({"version":2}),
        json!({"protocol":"http"}),
        json!({"name":""}),
        json!({"args":["$(private-value)"]}),
        json!({"args":["x; echo private-value"]}),
        json!({"env":{"X":"private-value"}}),
        json!({"env":[{"name":"private-value"}]}),
        json!({"nexusTools":[{"terminal":null}]}),
        json!({"nexusTools":["private-value"]}),
        json!({"nexusTools":["app","app"]}),
        json!({"id":"private-value"}),
        json!({"approval":true}),
        json!({"scope":"project"}),
        json!({"usage":true}),
    ] {
        let mut value = base.clone();
        value
            .as_object_mut()
            .expect("fixture object")
            .extend(extra.as_object().expect("fixture object").clone());
        let error = Profile::parse(&value.to_string()).err().expect("must reject");
        assert!(!error.contains("private-value"));
    }
    for key in ["hooks", "mcpServers"] {
        let mut unknown = base.clone();
        unknown[key] = json!("private-value");
        let error = Profile::parse(&unknown.to_string()).err().expect("unknown key");
        assert!(error.contains(key) && !error.contains("private-value"));
    }
    assert!(Profile::parse(&base.to_string().replace("{", r#"{"version":1,"#)).is_err());
}

#[test]
fn environment_is_local_and_explicit() {
    let mut value = request();
    for key in [
        "PATH",
        "ELECTRON_RUN_AS_NODE",
        "GLIBC_TUNABLES",
        "Ld_PRELOAD",
        "LD_AUDIT",
        "DYLD_INSERT_LIBRARIES",
        "node_options",
        "NODE_PATH",
        "PYTHONPATH",
        "BASH_ENV",
        "A=B",
        "1A",
        "",
    ] {
        value["env"] = json!([key]);
        assert!(Profile::parse(&value.to_string()).is_err());
    }
    value["env"] = json!(["MODE", "mode"]);
    assert!(Profile::parse(&value.to_string()).is_err());
    value["env"] = json!(["MODE"]);
    let parse = || Profile::parse(&value.to_string()).expect("valid profile fixture");
    assert!(LocalProfile::new(parse(), BTreeMap::new()).is_err());
    assert!(LocalProfile::new(parse(), BTreeMap::from([("OTHER".into(), "x".into())])).is_err());
    let local = LocalProfile::new(parse(), BTreeMap::from([("MODE".into(), "local-only".into())]))
        .expect("valid profile fixture");
    let exported = local.profile().portable_json();
    assert!(!exported.contains("local-only"));
    assert_eq!(
        Profile::parse(&exported)
            .expect("valid profile fixture")
            .environment_names(),
        &["MODE"]
    );
}

#[test]
fn ids_are_local_and_unique() {
    for id in [
        "claude",
        "codex",
        "grok",
        "opencode",
        "antigravity",
        "nexus",
        "local-invalid",
    ] {
        assert!(ProfileId::parse(id).is_none());
    }
    let id = ProfileId::generate();
    assert_eq!(ProfileId::parse(&id.to_string()), Some(id));
    let local = || {
        LocalProfile::new(
            Profile::parse(&request().to_string()).expect("valid profile fixture"),
            BTreeMap::new(),
        )
        .expect("valid profile fixture")
    };
    let owner = scope();
    assert!(
        Profiles::new(LocalScope {
            user: Uuid::nil(),
            ..owner
        })
        .is_err()
    );
    assert!(
        Profiles::new(LocalScope {
            installation: Uuid::nil(),
            ..owner
        })
        .is_err()
    );
    let mut profiles = Profiles::new(owner).expect("registry");
    profiles.insert(id, owner, local()).expect("unique profile");
    assert!(profiles.insert(id, owner, local()).is_err());
}

#[test]
fn no_path_lookup_or_generic_launchers() {
    let mut value = request();
    for path in [
        "agent",
        "./agent",
        "../bin/agent",
        "/lib/ld-linux-x86-64.so.2",
        "/bin/bash",
        "/bin/sh",
        "/bin/env",
        "/bin/python3.12",
        "/bin/node",
        "/bin/npm",
        "/bin/npx",
        "/bin/uvx",
        "/bin/bunx",
        "/bin/pwsh.exe",
        "/bin/$AGENT",
        "/bin/agent --x; sh",
    ] {
        value["command"] = json!(path);
        assert!(Profile::parse(&value.to_string()).is_err());
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir()
                .canonicalize()
                .expect("temporary directory")
                .join(Uuid::new_v4().to_string());
            fs::create_dir(&dir).expect("fixture filesystem");
            for name in ["agent", "other", "bash"] {
                let file = dir.join(name);
                fs::write(&file, "fixture").expect("fixture filesystem");
                fs::set_permissions(file, fs::Permissions::from_mode(0o700)).expect("set fixture permissions");
            }
            Self(dir)
        }

        fn local(&self, command: &str, args: &str, mode: &str, tools: &[&str]) -> LocalProfile {
            let mut value = request();
            value["command"] = json!(self.0.join(command));
            value["args"] = json!([args]);
            value["env"] = json!(["MODE"]);
            value["nexusTools"] = json!({"enabled":true,"groups":tools});
            LocalProfile::new(
                Profile::parse(&value.to_string()).expect("valid profile fixture"),
                BTreeMap::from([("MODE".into(), mode.into())]),
            )
            .expect("valid profile fixture")
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn imported_tool_requests_need_local_approval() {
        let f = Fixture::new();
        let owner = scope();
        let mut registry = Profiles::new(owner).expect("registry");

        for enabled in [false, true] {
            let mut value = request();
            value["command"] = json!(f.0.join("agent"));
            value["nexusTools"] = json!({"enabled":enabled,"groups":["terminal","app"]});
            let profile = Profile::parse(&value.to_string()).expect("valid import");
            let local = LocalProfile::new(profile, BTreeMap::new()).expect("no environment");
            let id = ProfileId::generate();
            registry.insert(id, owner, local).expect("insert");
            let reviewed = registry.review(id, owner).expect("review");
            assert!(registry.authorized(id, owner).is_none());
            registry.approve(id, owner, reviewed).expect("approve");
            let launch = registry.authorized(id, owner).expect("approved");
            let expected = if enabled {
                BTreeSet::from([ToolGroup::Terminal, ToolGroup::App])
            } else {
                BTreeSet::new()
            };
            assert_eq!(launch.tools, expected);
        }
    }

    #[test]
    fn stale_approval_and_transient_io_preserve_current_grant() {
        let f = Fixture::new();
        let owner = scope();
        let mut registry = Profiles::new(owner).expect("registry");
        let id = ProfileId::generate();
        let local = f.local("agent", "--acp", "a", &[]);

        registry.insert(id, owner, local).expect("insert");
        let reviewed = registry.review(id, owner).expect("review");
        let stale = registry.review(id, owner).expect("second dialog");
        registry.approve(id, owner, reviewed).expect("approve");
        assert!(registry.approve(id, owner, stale).is_err());
        assert!(registry.authorized(id, owner).is_some());
        let path = f.0.join("agent");
        let away = f.0.join("away");
        fs::rename(&path, &away).expect("temporarily move");
        assert!(registry.authorized(id, owner).is_none());
        fs::rename(&away, &path).expect("restore");
        assert!(registry.authorized(id, owner).is_some());
        registry.remove(id, owner).expect("remove");
        assert!(registry.get(id, owner).is_none());
        assert!(registry.authorized(id, owner).is_none());
    }

    #[test]
    fn stale_review_cannot_toggle_empty_tool_request() {
        let f = Fixture::new();
        let owner = scope();
        let mut registry = Profiles::new(owner).expect("registry");
        let id = ProfileId::generate();
        let mut local = f.local("agent", "--acp", "a", &[]);
        registry
            .insert(id, owner, f.local("agent", "--acp", "a", &[]))
            .expect("insert");
        let reviewed = registry.review(id, owner).expect("review");
        local.profile.0.nexus_tools.enabled = false;
        assert!(reviewed.declaration() != &local.declaration().expect("changed declaration"));
        registry.edit(id, owner, local).expect("edit");
        assert!(registry.approve(id, owner, reviewed).is_err());
        assert!(registry.authorized(id, owner).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owner_cannot_use_other_execute_bit() {
        if nix::unistd::Uid::effective().is_root() {
            return;
        }
        let f = Fixture::new();
        let path = f.0.join("agent");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o601)).expect("set other execute only");
        assert!(policy::executable(&path).is_err());
    }

    #[test]
    fn review_matches_every_launch_setting() {
        let f = Fixture::new();
        let owner = scope();
        let mut registry = Profiles::new(owner).expect("registry");
        let id = ProfileId::generate();

        let original = || f.local("agent", "one argument", "a", &[]);
        registry.insert(id, owner, original()).expect("unique profile");
        for replacement in [
            f.local("other", "one argument", "a", &[]),
            f.local("agent", "two", "a", &[]),
            f.local("agent", "one argument", "b", &[]),
            f.local("agent", "one argument", "a", &["terminal"]),
        ] {
            assert!(original().declaration().expect("original") != replacement.declaration().expect("replacement"));
            let handle = registry.review(id, owner).expect("review");
            registry.approve(id, owner, handle).expect("approve");
            let launch = registry.authorized(id, owner).expect("approved profile");
            assert_eq!(launch.args, ["one argument"]);
            assert_eq!(launch.environment["MODE"], "a");
            assert!(launch.tools.is_empty());
            let stale = registry.review(id, owner).expect("open dialog");
            registry.edit(id, owner, replacement).expect("edit profile");
            assert!(registry.authorized(id, owner).is_none());
            assert!(registry.approve(id, owner, stale).is_err());
            registry.edit(id, owner, original()).expect("edit profile");
        }
        for wrong in [
            LocalScope {
                user: Uuid::new_v4(),
                ..owner
            },
            LocalScope {
                installation: Uuid::new_v4(),
                ..owner
            },
        ] {
            let handle = registry.review(id, owner).expect("review");
            registry.approve(id, owner, handle).expect("approve");
            assert!(registry.get(id, wrong).is_none());
            assert!(registry.insert(ProfileId::generate(), wrong, original()).is_err());
            assert!(registry.edit(id, wrong, original()).is_err());
            assert!(registry.review(id, wrong).is_err());
            let handle = registry.review(id, owner).expect("owner review");
            assert!(registry.approve(id, wrong, handle).is_err());
            assert!(registry.revoke(id, wrong).is_err());
            assert!(registry.remove(id, wrong).is_err());
            assert!(registry.authorized(id, wrong).is_none());
            assert!(registry.authorized(id, owner).is_some());
        }
        let handle = registry.review(id, owner).expect("review");
        registry.approve(id, owner, handle).expect("approve");
        registry.revoke(id, owner).expect("revoke");
        assert!(registry.authorized(id, owner).is_none());
    }

    #[test]
    fn rename_keeps_identity_and_absolute_path_ignores_shadow() {
        let f = Fixture::new();
        let shadow = Fixture::new();
        let owner = scope();
        let mut registry = Profiles::new(owner).expect("registry");
        let id = ProfileId::generate();
        let original = f.local("agent", "--acp", "a", &[]);
        let mut value: serde_json::Value =
            serde_json::from_str(&original.profile().portable_json()).expect("portable JSON");
        value["name"] = json!("Renamed");
        registry.insert(id, owner, original).expect("unique profile");
        let renamed = LocalProfile::new(
            Profile::parse(&value.to_string()).expect("valid profile fixture"),
            BTreeMap::from([("MODE".into(), "a".into())]),
        )
        .expect("valid profile fixture");
        registry.edit(id, owner, renamed).expect("edit profile");
        let entry = registry.get(id, owner).expect("registered profile");
        assert_eq!(entry.profile().name(), "Renamed");
        assert_eq!(
            registry
                .review(id, owner)
                .expect("review executable")
                .declaration()
                .resolved,
            f.0.join("agent")
        );
        assert_ne!(
            registry
                .review(id, owner)
                .expect("review executable")
                .declaration()
                .resolved,
            shadow.0.join("agent")
        );
        fs::set_permissions(f.0.join("agent"), fs::Permissions::from_mode(0o600)).expect("set fixture permissions");
        assert!(registry.review(id, owner).is_err());
    }

    #[test]
    fn review_is_bound_to_registry_profile_and_revision() {
        let f = Fixture::new();
        let local = || f.local("agent", "--acp", "a", &[]);
        let owner = scope();
        let mut registry = Profiles::new(owner).expect("registry");
        let id = ProfileId::generate();
        let other = ProfileId::generate();
        registry.insert(id, owner, local()).expect("insert");
        registry.insert(other, owner, local()).expect("identical profile");
        let review = registry.review(id, owner).expect("review");
        assert!(registry.approve(other, owner, review).is_err());
        for scope in [owner, scope()] {
            let mut second = Profiles::new(scope).expect("second registry");
            second.insert(id, scope, local()).expect("same id");
            let review = registry.review(id, owner).expect("review");
            assert!(second.approve(id, scope, review).is_err());
            assert!(second.authorized(id, scope).is_none());
        }
        let review = registry.review(id, owner).expect("review");
        registry.edit(id, owner, local()).expect("identical edit");
        assert!(registry.approve(id, owner, review).is_err());
        let review = registry.review(id, owner).expect("review");
        registry.remove(id, owner).expect("remove");
        registry.insert(id, owner, local()).expect("restore");
        assert!(registry.approve(id, owner, review).is_err());
        let review = registry.review(id, owner).expect("review");
        registry.approve(id, owner, review).expect("approve");
        let review = registry.review(id, owner).expect("review");
        registry.revoke(id, owner).expect("revoke");
        assert!(registry.approve(id, owner, review).is_err());
        assert!(registry.authorized(id, owner).is_none());
    }

    #[test]
    fn symlink_change_invalidates_approval_even_after_restore() {
        let f = Fixture::new();
        let link = f.0.join("link");
        let local = f.local("link", "--acp", "a", &["app"]);
        let id = ProfileId::generate();
        let owner = scope();
        let mut registry = Profiles::new(owner).expect("registry");
        registry.insert(id, owner, local).expect("insert");
        assert!(registry.review(id, owner).is_err());
        symlink("bash", &link).expect("create link");
        assert!(registry.review(id, owner).is_err());
        fs::remove_file(&link).expect("unlink fixture");
        symlink("agent", &link).expect("create link");
        let reviewed = registry.review(id, owner).expect("review");
        fs::remove_file(&link).expect("unlink fixture");
        symlink("other", &link).expect("retarget");
        registry.review(id, owner).expect("observe change");
        fs::remove_file(&link).expect("unlink fixture");
        symlink("agent", &link).expect("restore");
        assert!(registry.approve(id, owner, reviewed).is_err());
        let reviewed = registry.review(id, owner).expect("review again");
        assert_eq!(reviewed.declaration().resolved, f.0.join("agent"));
        assert!(reviewed.declaration().tools.contains(&ToolGroup::App));
        registry.approve(id, owner, reviewed).expect("approve reviewed profile");
        for target in ["other", "agent"] {
            fs::remove_file(&link).expect("unlink fixture");
            symlink(target, &link).expect("create link");
            assert!(registry.authorized(id, owner).is_none());
        }
    }
}

#[cfg(unix)]
#[test]
fn portable_acp_example_round_trips() {
    let sample = r#"{"version":1,"name":"Acme Code","protocol":"acp","command":"/opt/acme/bin/acme-code","args":["acp"],"env":["ACME_APPROVAL_MODE"],"nexusTools":{"enabled":true,"groups":["subsessions","memory"]}}"#;
    let profile = Profile::parse(sample).expect("portable ACP profile");
    assert_eq!(
        profile.0.nexus_tools.effective(),
        BTreeSet::from([ToolGroup::Subsessions, ToolGroup::Memory])
    );
    let parsed = |text: &str| serde_json::from_str::<serde_json::Value>(text).expect("valid JSON");
    assert_eq!(parsed(&profile.portable_json()), parsed(sample));
}

#[test]
fn minimal_profile_requests_nothing() {
    let profile = Profile::parse(&request().to_string()).expect("minimal profile");
    assert!(profile.environment_names().is_empty());
    assert!(profile.0.args.is_empty());
    assert!(profile.0.nexus_tools.effective().is_empty());
}

#[test]
fn tool_requests_reject_unknown_and_duplicate_fields_and_groups() {
    let mut value = request();
    for name in ["crew", "report", "bots", "browser", "unknown", "Memory"] {
        value["nexusTools"] = json!({"enabled":false,"groups":[name]});
        let error = Profile::parse(&value.to_string()).err().expect("unknown tool");
        assert!(!error.contains(name));
    }
    for tools in [
        json!({"enabled":true,"groups":[],"scope":"all"}),
        json!({"enabled":true,"groups":["app","app"]}),
        json!({"enabled":true,"groups":[{"terminal":null}]}),
        json!({"enabled":true,"groups":"memory"}),
        json!({"groups":["app"]}),
        json!(null),
        json!([true, ["terminal"]]),
        json!([true, []]),
        json!({"enabled":true,"groups":[{"memory":null}]}),
    ] {
        value["nexusTools"] = tools;
        assert!(Profile::parse(&value.to_string()).is_err());
    }
    for duplicate in [
        r#"{"enabled":true,"enabled":false}"#,
        r#"{"enabled":true,"groups":[],"groups":[]}"#,
    ] {
        let raw = request()
            .to_string()
            .replace('{', &format!("{{\"nexusTools\":{duplicate},"));
        assert!(Profile::parse(&raw).is_err());
    }
}

#[cfg(windows)]
#[test]
fn only_local_drive_commands_reach_resolution() {
    for path in [
        r"\/server\share\agent.exe",
        r"/\server\share\agent.exe",
        r"\\server\share\agent.exe",
        r"\\.\C:\agent.exe",
        r"\\?\UNC\server\share\agent.exe",
        r"//?/C:/agent.exe",
        r"C:agent.exe",
        r"C:\bin\NuL.exe",
        r"C:\aux .bin\agent.exe",
    ] {
        assert!(policy::command(Path::new(path)).is_err());
    }
    assert!(policy::command(Path::new(r"C:\bin\agent.exe")).is_ok());
}

#[test]
fn literal_arguments_and_visible_bounded_names() {
    let mut value = request();
    value["args"] = json!(["https://example.invalid/?x=%20&y=%21", "*.rs"]);
    let profile = Profile::parse(&value.to_string()).expect("literal arguments");
    assert_eq!(json!(profile.0.args), value["args"]);
    for name in ["safe\u{202e}txt".to_owned(), "x".repeat(129), "z".repeat(65536)] {
        value["name"] = json!(name);
        assert!(Profile::parse(&value.to_string()).is_err());
    }
}
