use super::*;

#[test]
fn changing_account_state_or_credentials_invalidates_quota_without_reprobing() {
    let f = Fixture::new();
    let state = f.root.join("home/.claude.json");
    let credentials = f.root.join("home/.claude/.credentials.json");
    let write_state = |account, cache| {
        fs::write(
            &state,
            json!({
                "oauthAccount": {"accountUuid": account, "emailAddress": "usage-person@example.invalid"},
                "cachedUsageUtilization": {"fetchedAtMs": cache},
            })
            .to_string(),
        )
        .expect("Claude state");
    };
    write_state("opaque-account-a", 1);
    fs::write(&credentials, "sk-test-placeholder").expect("fake credentials");
    fs::set_permissions(&credentials, fs::Permissions::from_mode(0o000)).expect("unreadable credentials");
    let first = f.json(&["claude"]);
    assert_eq!(agent(&first, "claude")["left_percent"], 75.0);

    write_state("opaque-account-a", 2);
    fs::write(f.root.join("home/.claude/usage-cache.json"), "{}").expect("unrelated cache");
    let next = f.json(&["claude"]);
    assert_eq!(agent(&next, "claude")["left_percent"], 75.0);
    assert_eq!(next["checked_at"], first["checked_at"]);

    write_state("opaque-account-b", 2);
    let changed = f.json(&["claude"]);
    assert_eq!(agent(&changed, "claude")["reason"], "not_read");
    assert_eq!(changed["checked_at"], first["checked_at"]);

    write_state("opaque-account-a", 2);
    fs::set_permissions(&credentials, fs::Permissions::from_mode(0o600)).expect("restore fixture permissions");
    fs::write(&credentials, "new-credential-revision").expect("update credentials in place");
    let changed = f.json(&["claude"]);
    assert_eq!(agent(&changed, "claude")["reason"], "not_read");
    assert_eq!(f.calls("claude"), 1);

    let cache = fs::read_to_string(f.cache()).expect("cached round");
    assert_private(&cache, &f.root);
    assert_private(&changed.to_string(), &f.root);
    assert!(!cache.contains("opaque-account") && !cache.contains("new-credential-revision"));
}

#[test]
#[cfg(target_os = "linux")]
fn a_link_changed_during_lock_wait_does_not_reuse_the_original_quota() {
    let f = Fixture::new();
    let accounts = f.data().join("accounts/claude");
    fs::create_dir_all(&accounts).expect("account root");
    let old = f.root.join("linked-profile");
    let new = f.root.join("other-profile");
    fs::create_dir(&old).expect("old profile");
    fs::create_dir(&new).expect("new profile");
    let link = accounts.join("a_123.link");
    let pointer = f.root.join("profile-pointer");
    symlink(&old, &pointer).expect("profile symlink");
    fs::write(&link, pointer.to_str().expect("absolute profile link")).expect("saved account link");

    let first = f.json(&["claude"]);
    assert_eq!(rows(&first)[1]["left_percent"], 10.0);
    let lock_path = f.data().join("usage/round.lock");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)
        .expect("round lock");
    lock.lock().expect("hold the round lock");
    let child = f
        .cli(&["claude", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("waiting CLI");
    let fds = PathBuf::from(format!("/proc/{}/fd", child.id()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if fs::read_dir(&fds).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| fs::read_link(entry.path()).is_ok_and(|target| target == lock_path))
        }) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "CLI did not open the held lock");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let staged = f.root.join("new-profile-pointer");
    symlink(&new, &staged).expect("new profile symlink");
    fs::rename(staged, pointer).expect("replace the target atomically");
    lock.unlock().expect("release the round lock");
    let next = read_json(child.wait_with_output().expect("waiting report"));
    assert_eq!(next["checked_at"], first["checked_at"]);
    assert_eq!(rows(&next)[1]["account"], "a_123");
    assert_eq!(rows(&next)[1]["reason"], "not_read");
    assert_eq!(f.calls("claude"), 2);
}

#[test]
fn agy_suppresses_browser_lookup_without_writing_launchers() {
    let f = Fixture::new();
    let browser = f.root.join("bin/xdg-open");
    fs::write(
        &browser,
        "#!/bin/sh\nprintf launched > \"$USAGE_TEST_BROWSER_LAUNCHED\"\n",
    )
    .expect("fake browser");
    fs::set_permissions(&browser, fs::Permissions::from_mode(0o700)).expect("fake browser executable");
    symlink(&browser, f.root.join("bin/open")).expect("fake open");
    let cache = f.data().join("usage");
    let outside = f.root.join("no-launchers");
    fs::create_dir_all(&cache).expect("usage cache");
    fs::create_dir(&outside).expect("outside cache");
    symlink(&outside, cache.join("nexus")).expect("planted cache link");
    let launched = f.root.join("browser-launched");
    let report = read_json(
        f.cli(&["agy", "--json"])
            .env("USAGE_TEST_TRY_BROWSER", "1")
            .env("USAGE_TEST_BROWSER_LAUNCHED", &launched)
            .env("BROWSER", &browser)
            .env("DISPLAY", "fixture")
            .env("WAYLAND_DISPLAY", "fixture")
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/fake/keyring")
            .output()
            .expect("an agy quota read"),
    );
    assert_eq!(agent(&report, "antigravity")["left_percent"], 80.0);
    assert!(!launched.exists());
    assert_eq!(fs::read_dir(outside).expect("outside directory").count(), 0);
    assert_eq!(fs::read_dir(cache).expect("usage cache").count(), 3);
}

#[test]
fn agy_wrapper_requiring_path_reports_unavailable_without_retry() {
    let f = Fixture::new();
    let wrapper = f.root.join("bin/agy");
    let marker = f.root.join("wrapper-ran");
    fs::write(
        &wrapper,
        "#!/usr/bin/env sh\nprintf ran > \"$USAGE_TEST_WRAPPER_RAN\"\n",
    )
    .expect("wrapper fixture");
    let report = read_json(
        f.cli(&["agy", "--json"])
            .env("USAGE_TEST_WRAPPER_RAN", &marker)
            .output()
            .expect("wrapper result"),
    );
    assert_eq!(agent(&report, "antigravity")["reason"], "unavailable");
    assert!(!marker.exists());
    assert!(!f.data().join("usage/nexus").exists());
}

#[test]
fn arbitrary_quota_names_stay_private_and_keep_their_model_scopes() {
    let f = Fixture::new();
    let answer = f.root.join("agy-answer.json");
    let payload = json!({
        "status": "SUCCESS", "num_turns": 0,
        "command": {"name": "usage", "data": {"groups": [
            {
                "name": "project-test-placeholder",
                "description": "Models within this group: Gemini 4 Neon, sk-test-placeholder",
                "buckets": [{"window": "project-test-placeholder", "remaining_fraction": 0.21}]
            },
            {
                "name": "Gemini Models",
                "description": "Models within this group: Gemini 4 Carbon",
                "buckets": [{"window": "weekly", "remaining_fraction": 0.79}]
            }
        ]}}
    });
    fs::write(&answer, payload.to_string()).expect("fake quota");
    let fresh = read_json(
        f.cli(&["agy", "--model=Gemini 4 Neon", "--json"])
            .env("USAGE_TEST_AGY_ANSWER", &answer)
            .output()
            .expect("first filtered report"),
    );
    assert_eq!(agent(&fresh, "antigravity")["left_percent"], 21.0);
    assert_private(&fresh.to_string(), &f.root);
    let opaque = f.json(&["agy", "--model=sk-test-placeholder"]);
    assert_eq!(agent(&opaque, "antigravity")["left_percent"], 21.0);
    assert_private(&opaque.to_string(), &f.root);
    let second = f.json(&["agy", "--model=gemini-4-carbon-thinking"]);
    assert_eq!(agent(&second, "antigravity")["left_percent"], 79.0);
    let unmatched = f.json(&["agy", "--model=unmatched"]);
    assert_eq!(agent(&unmatched, "antigravity")["reason"], "model_unmatched");
    let all = f.json(&["agy"]);
    assert_eq!(agent(&all, "antigravity")["left_percent"], 79.0);
    assert_eq!(
        agent(&all, "antigravity")["limits"]
            .as_array()
            .expect("quota groups")
            .len(),
        2
    );
    let human = f.cli(&["agy"]).output().expect("human quota");
    assert!(human.status.success());
    let human = String::from_utf8(human.stdout).expect("human text");
    assert!(human.contains("Gemini 4 Neon"));
    assert_private(&human, &f.root);
    assert_private(&all.to_string(), &f.root);
    assert_private(&fs::read_to_string(f.cache()).expect("usage cache"), &f.root);
    assert_eq!(f.calls("agy"), 1);
}

#[test]
fn claude_model_windows_stay_scoped_when_their_names_are_hidden() {
    let f = Fixture::new();
    let fresh = read_json(
        f.cli(&["claude", "--model=claude-fable-5", "--json"])
            .env("USAGE_TEST_CLAUDE_SCOPES", "1")
            .output()
            .expect("first Claude model report"),
    );
    assert_eq!(agent(&fresh, "claude")["left_percent"], 5.0);
    assert_eq!(agent(&fresh, "claude")["limits"][1]["label"], "Weekly · Fable");
    let private = f.json(&["claude", "--model=project-test-placeholder"]);
    assert_eq!(agent(&private, "claude")["left_percent"], 1.0);
    assert_private(&private.to_string(), &f.root);
    let all = f.json(&["claude"]);
    assert_eq!(agent(&all, "claude")["left_percent"], 75.0);
    assert_eq!(
        agent(&all, "claude")["limits"]
            .as_array()
            .expect("unscoped limits")
            .len(),
        1
    );
    assert_private(&fs::read_to_string(f.cache()).expect("usage cache"), &f.root);
    assert_eq!(f.calls("claude"), 1);
}

#[test]
fn an_own_login_change_keeps_the_unread_row_ahead_of_a_cached_extra() {
    let f = Fixture::new();
    fs::create_dir_all(f.data().join("accounts/claude/a_123")).expect("extra account");
    let first = f.json(&["claude"]);
    assert_eq!(rows(&first)[0]["left_percent"], 75.0);
    assert_eq!(rows(&first)[1]["left_percent"], 10.0);

    fs::write(f.root.join("home/.claude/.credentials.json"), "fixture-account-change").expect("replace login");
    let next = f.json(&["claude"]);
    assert_eq!(rows(&next)[0]["account"], "own");
    assert_eq!(rows(&next)[0]["reason"], "not_read");
    assert_eq!(rows(&next)[1]["account"], "a_123");
    assert_eq!(rows(&next)[1]["left_percent"], 10.0);
    assert_eq!(f.calls("claude"), 2);
}

#[test]
fn a_relative_data_path_falls_back_to_the_absolute_home() {
    let f = Fixture::new();
    let report = read_json(
        f.cli(&["claude", "--json"])
            .env("XDG_DATA_HOME", "relative-data")
            .output()
            .expect("usage with a relative data path"),
    );
    assert_eq!(agent(&report, "claude")["left_percent"], 75.0);
    let home = f.root.join("home");
    let data = nexus_workbench::accounts::desktop_data_dir(Some(&home), &|_| None).expect("home data");
    assert!(data.join("usage/round-v1.json").is_file());
    assert!(!f.root.join("relative-data").exists());
}

#[test]
fn report_prints_login_notes_with_their_row_and_shared_notes_once() {
    let f = Fixture::new();
    let _ = f.json(&[]);
    let output = f.cli(&[]).output().expect("human report");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).expect("human text");
    assert_eq!(text.matches("Desktop accounts are unavailable").count(), 1);
    assert_eq!(text.matches("This report uses the last quota check").count(), 1);
    let lines: Vec<_> = text.lines().collect();
    let antigravity = lines
        .iter()
        .position(|line| line.starts_with("antigravity / own"))
        .expect("agy row");
    let local_note = lines
        .iter()
        .position(|line| line.starts_with("  Status uses the quota group"))
        .expect("agy note");
    let shared_note = lines
        .iter()
        .position(|line| line.starts_with("This report uses"))
        .expect("shared note");
    assert!(antigravity < local_note && local_note < shared_note);
    let json = f.json(&[]);
    let note = agent(&json, "antigravity")["note"].as_str().expect("JSON note");
    assert!(note.contains("Status uses the quota group") && note.contains("Desktop accounts"));
}

#[test]
fn top_level_help_lists_usage_in_the_agents_group() {
    let f = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_nexus"))
        .current_dir(&f.root)
        .env_clear()
        .env("HOME", f.root.join("home"))
        .env("PATH", f.root.join("bin"))
        .args(["help", "--no-color"])
        .output()
        .expect("CLI help");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).expect("help text");
    let lines: Vec<_> = text.lines().collect();
    let agents = lines
        .iter()
        .position(|line| line.trim() == "Agents")
        .expect("Agents help group");
    let usage = lines
        .iter()
        .position(|line| line.contains("usage [agent] [--model M]"))
        .expect("usage help row");
    let memory = lines
        .iter()
        .position(|line| line.contains("memory <command>"))
        .expect("memory help row");
    assert!(agents < usage && usage < memory);
}
