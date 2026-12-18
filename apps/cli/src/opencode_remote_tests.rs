use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| arg.to_string()).collect()
}

#[test]
fn only_a_tui_run_gets_the_run_s_server() {
    assert!(starts_tui(&args(&[])));
    assert!(
        starts_tui(&args(&["--prompt", "run", "src"])),
        "a folder, after a flag's value"
    );
    assert!(starts_tui(&args(&["-s", "ses_1", "--auto"])));
    for other in [
        &["run", "hello"][..],
        &["auth", "list"],
        &["--server", "http://127.0.0.1:4096"],
        &["--standalone"],
        &["--version"],
    ] {
        assert!(!starts_tui(&args(other)), "{other:?}");
    }
}

#[test]
fn a_new_tui_run_gets_a_session_id_the_cli_picks() {
    let Conversation::New(id) = conversation(&args(&["--auto"])) else {
        panic!("a new session");
    };
    assert!(api::is_id(&id, "ses_"), "{id}");
    assert_eq!(
        conversation(&args(&["--session", "ses_abc"])),
        Conversation::Known("ses_abc".into())
    );
    assert_eq!(
        conversation(&args(&["--session=ses_abc"])),
        Conversation::Known("ses_abc".into())
    );
    assert_eq!(conversation(&args(&["-c"])), Conversation::Unknown);
    assert_eq!(conversation(&args(&["run", "hi"])), Conversation::Unknown);
}

#[test]
fn continue_names_the_session_it_continues() {
    let run = args(&["--auto", "-c", "src"]);
    assert!(continues(&run));
    assert_eq!(
        continue_session(&run, "ses_1"),
        args(&["--auto", "--session", "ses_1", "src"])
    );
    assert!(!continues(&args(&["run", "-c", "hi"])));
    assert_eq!(
        tui_args(Some("http://127.0.0.1:5"), &run)[..2],
        args(&["--server", "http://127.0.0.1:5"])
    );
    assert_eq!(tui_args(None, &run)[0], "--standalone");
}

#[test]
fn the_server_s_address_is_read_from_its_first_line() {
    assert_eq!(
        listening_url("server listening on http://127.0.0.1:62988"),
        Some("http://127.0.0.1:62988".into())
    );
    assert_eq!(listening_url("server listening on http://127.0.0.1:"), None);
    assert_eq!(listening_url("server listening on http://0.0.0.0:4096"), None);
}
