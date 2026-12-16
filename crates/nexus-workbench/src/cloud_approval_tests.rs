use futures::StreamExt;

use super::*;

const TOKEN: &str = "sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWxYz_0123456789-xyz";

#[test]
fn finds_the_token_when_the_screen_draws_spaces_as_cursor_moves() {
    // As Claude Code draws it: words joined by cursor moves, colors, and the token on its own line.
    let screen = format!(
        "\u{1b}[1C\u{1b}[32m✓\u{1b}[39m\u{1b}[1CLong-lived\u{1b}[1Ctoken\u{1b}[1Ccreated\r\n\r\n{TOKEN}\u{1b}[1CStore\u{1b}[1Cthis\r\n"
    );
    assert_eq!(scan(&screen).token.as_deref(), Some(TOKEN));
}

#[test]
fn finds_no_token_in_a_partial_or_foreign_one() {
    assert_eq!(scan("sk-ant-oat01-short").token, None, "cut off mid-read");
    assert_eq!(
        scan("sk-ant-api03-AbCdEfGhIjKlMnOpQrStUvWxYz").token,
        None,
        "an API key"
    );
    assert_eq!(scan("Opening browser to sign in…").token, None);
}

#[test]
fn offers_only_claudes_own_approval_page() {
    let screen = "Browser didn't open? Use the URL below\r\n\u{1b}]8;id=1;https://claude.ai/oauth/authorize?a=b\u{7}https://claude.ai/oauth/authorize?a=b\u{1b}]8;;\u{7}\r\n";
    assert_eq!(
        scan(screen).link.as_deref(),
        Some("https://claude.ai/oauth/authorize?a=b")
    );
    assert_eq!(scan("https://claude.ai.evil.dev/oauth/x").link, None);
    assert_eq!(scan("http://claude.ai/oauth/x").link, None);
    assert_eq!(scan("https://claude.ai/settings").link, None, "not a sign-in page");
}

#[test]
fn an_event_never_prints_its_token() {
    assert_eq!(format!("{:?}", Event::Approved(TOKEN.into())), "Approved(…)");
}

/// A fake `claude` through `/bin/sh`: `script` is what it does when called as `claude setup-token`.
#[cfg(unix)]
fn fake(script: &str, deadline: Duration) -> Request {
    Request {
        program: "/bin/sh".into(),
        program_args: vec![
            "-c".into(),
            format!("[ \"$1\" = setup-token ] || exit 9; {script}"),
            "claude".into(),
        ],
        env: std::env::vars().filter(|(key, _)| key == "PATH").collect(),
        cwd: std::env::temp_dir(),
        deadline,
    }
}

#[cfg(unix)]
fn events(request: Request) -> Vec<Event> {
    let (_approval, received) = start(request);
    futures::executor::block_on(received.collect())
}

#[cfg(unix)]
#[test]
fn a_terminal_approval_hands_over_its_link_then_its_token() {
    let script = format!(
        "[ -t 0 ] || exit 3; echo 'https://claude.com/cai/oauth/authorize?code=true'; sleep 0.3; printf '\\033[1Ctoken\\r\\n{TOKEN}\\r\\n'; sleep 5"
    );
    let got = events(fake(&script, Duration::from_secs(20)));
    assert_eq!(
        got,
        vec![
            Event::Link("https://claude.com/cai/oauth/authorize?code=true".into()),
            Event::Approved(TOKEN.into())
        ],
        "it runs in a terminal, and stops waiting once the token shows"
    );
}

#[cfg(unix)]
#[test]
fn an_approval_that_ends_without_a_token_failed() {
    assert_eq!(
        events(fake("echo declined; exit 1", Duration::from_secs(20))),
        vec![Event::Ended(End::Failed)]
    );
}

#[cfg(unix)]
#[test]
fn an_approval_stops_at_its_deadline() {
    assert_eq!(
        events(fake("sleep 30", Duration::from_millis(500))),
        vec![Event::Ended(End::TimedOut)]
    );
}

#[cfg(unix)]
#[test]
fn a_dropped_approval_is_cancelled() {
    let (approval, received) = start(fake("sleep 30", Duration::from_secs(20)));
    drop(approval);
    let got: Vec<Event> = futures::executor::block_on(received.collect());
    assert_eq!(got, vec![Event::Ended(End::Cancelled)]);
}
