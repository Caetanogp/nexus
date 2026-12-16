use super::{SessionAgent, reading_here_is_ours, remote};

#[test]
fn a_machine_is_asked_only_when_its_host_answers_plans() {
    let answering = |id: &str| id == "cloud-new";
    // A listed cloud machine or server whose host names the feature reads its own sign-in.
    assert_eq!(
        remote(Some("cloud-new".into()), answering).as_deref(),
        Some("cloud-new")
    );
    // An older host, a sleeping machine, or a machine the app does not list yet: read on this computer.
    assert_eq!(remote(Some("cloud-old".into()), answering), None);
    assert_eq!(remote(Some("not-listed-yet".into()), answering), None);
}

#[test]
fn local_needs_no_machine_lookup() {
    assert_eq!(remote(None, |_| unreachable!()), None);
}

#[test]
fn a_session_that_reports_its_account_needs_the_local_plans() {
    let ours = Some("a@example.org");
    for on_server in [true, false] {
        for here in [true, false] {
            let read = |local| reading_here_is_ours(on_server, SessionAgent::Claude, ours, local, here);
            assert!(read(Some("A@example.org")));
            assert!(
                !read(Some("b@example.org")),
                "another account, whatever sign-in this computer gave"
            );
            assert!(!read(None));
        }
    }
    assert!(!reading_here_is_ours(
        false,
        SessionAgent::Claude,
        Some(""),
        Some(""),
        false
    ));
}

#[test]
fn a_silent_cloud_session_reads_here_only_on_this_computers_claude_sign_in() {
    let local = Some("a@example.org");
    let cloud = |agent, reported, local, here| reading_here_is_ours(false, agent, reported, local, here);
    assert!(cloud(SessionAgent::Claude, None, local, true));
    assert!(cloud(SessionAgent::Claude, Some(" "), local, true));
    assert!(cloud(SessionAgent::Claude, None, None, true));
    // Another device's machine: this computer saved no Claude sign-in, so the machine kept that device's.
    assert!(!cloud(SessionAgent::Claude, None, local, false));
    // The sign-in this computer gives cloud machines is Claude's only.
    assert!(!cloud(SessionAgent::Codex, None, local, true));
}

#[test]
fn a_silent_server_session_never_shows_this_computers_plan() {
    // The server runs on its own login, whatever this computer gives cloud machines.
    assert!(!reading_here_is_ours(
        true,
        SessionAgent::Claude,
        None,
        Some("a@example.org"),
        true
    ));
}
