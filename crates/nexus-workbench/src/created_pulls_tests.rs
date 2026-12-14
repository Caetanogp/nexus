use serde_json::json;

use super::*;

const PR: &str = "https://github.com/o/r/pull/12";
const MR: &str = "https://gitlab.com/g/p/-/merge_requests/7";

/// What `gh pr create` prints: a progress line on stderr, then the new pull request's URL.
fn created(url: &str) -> String {
    format!("\nCreating pull request for feat into main in o/r\n\n{url}\n")
}

#[test]
fn a_create_command_links_the_url_it_printed() {
    assert_eq!(created_by("gh pr create --fill", &created(PR)), [PR]);
    assert_eq!(created_by("glab mr create --fill --yes", &created(MR)), [MR]);
    assert_eq!(
        created_by(
            "git push -u origin HEAD && gh pr create --base main --fill",
            &created(PR)
        ),
        [PR],
        "after a push"
    );
    assert_eq!(
        created_by(
            "GH_PROMPT_DISABLED=1 timeout 60 /usr/local/bin/gh pr create --fill",
            &created(PR)
        ),
        [PR],
        "past assignments, wrappers and a folder"
    );
    assert_eq!(
        created_by("url=$(gh pr create --fill) && echo \"$url\"", &created(PR)),
        [PR],
        "inside a command substitution"
    );
}

#[test]
fn a_body_in_a_heredoc_is_text_not_commands() {
    let command = "gh pr create --title \"Fix\" --body \"$(cat <<'EOF'\nSee gh pr list and #12.\nEOF\n)\"";
    assert_eq!(created_by(command, &created(PR)), [PR]);
    let unquoted = "cat <<EOF > body.md\ngh pr list\nEOF\ngh pr create --body-file body.md";
    assert_eq!(
        created_by(unquoted, &created(PR)),
        [PR],
        "an unquoted heredoc's body too"
    );
}

#[test]
fn codex_wraps_the_script_in_a_shell() {
    let command = "/bin/zsh -lc 'git push && gh pr create --fill'";
    assert_eq!(created_by(command, &created(PR)), [PR]);
    let pieces = "/bin/zsh -lc \"gh pr create --title \"'\"Fix it\"'\" --fill\"";
    assert_eq!(created_by(pieces, &created(PR)), [PR], "quoted in pieces");
}

#[test]
fn a_create_command_as_text_creates_nothing() {
    assert!(created_by("echo \"gh pr create\"", &created(PR)).is_empty());
    assert!(created_by("echo 'run gh pr create'", &created(PR)).is_empty());
    assert!(created_by("# gh pr create\nls", &created(PR)).is_empty());
    assert!(
        created_by("gh pr create#x", &created(PR)).is_empty(),
        "another subcommand"
    );
    assert!(created_by("gh pr view 12", &created(PR)).is_empty());
}

#[test]
fn a_url_that_existed_before_is_not_created() {
    assert!(
        created_by("gh pr create --fill || gh pr view 12", &created(PR)).is_empty(),
        "the script names its number"
    );
    assert!(
        created_by("gh pr create --fill; gh pr list", &created(PR)).is_empty(),
        "a list prints other pull requests"
    );
    assert!(
        created_by("gh pr create --fill && gh api repos/o/r/pulls", &created(PR)).is_empty(),
        "so does the API"
    );
    let two = format!("{PR}\nhttps://github.com/o/r/pull/13\n");
    assert!(
        created_by("gh pr create --fill", &two).is_empty(),
        "more URLs than create commands"
    );
}

#[test]
fn only_a_request_alone_on_its_line_of_the_host_that_ran_counts() {
    assert!(created_by("gh pr create --fill", &format!("Opened {PR}")).is_empty());
    assert!(
        created_by("gh pr create --fill", &created(MR)).is_empty(),
        "glab did not run"
    );
    assert!(created_by("gh pr create --fill", "https://github.com/o/r/issues/12\n").is_empty());
    assert!(created_by("gh pr create --fill", "https://github.com/o/r/pull/12/files\n").is_empty());
    assert!(created_by("gh pr create --fill", "a pull request already exists").is_empty());
    assert_eq!(
        created_by(
            "gh pr create --fill",
            &format!("a pull request for branch \"feat\" into branch \"main\" already exists:\n{PR}\n")
        ),
        [PR],
        "the branch's own one, opened before: it is the session's too"
    );
}

#[test]
fn a_running_session_links_when_the_create_command_s_result_comes() {
    let mut commands = Commands::default();
    let tool = |id: &str, name: &str, command: &str| WbEvent::Tool {
        id: id.into(),
        name: name.into(),
        input: json!({ "command": command }),
        parent: None,
    };
    let result = |id: &str, output: &str| WbEvent::ToolResult {
        id: id.into(),
        output: output.into(),
        images: vec![],
        is_error: false,
        truncated: false,
        parent: None,
    };
    assert!(commands.event(&tool("t1", "Bash", "gh pr create --fill")).is_empty());
    assert!(commands.event(&tool("t2", "Bash", "ls")).is_empty());
    assert_eq!(commands.0.len(), 1, "only a command that may create one is kept");
    assert!(commands.event(&result("t2", PR)).is_empty(), "ls created nothing");
    assert_eq!(commands.event(&result("t1", &created(PR))), [PR]);
    assert!(commands.0.is_empty(), "a result ends its command");
    assert!(commands.event(&result("t1", &created(PR))).is_empty(), "told once");
    assert!(commands.event(&tool("t3", "Read", "gh pr create")).is_empty());
    assert!(commands.0.is_empty(), "only the shell runs commands");
}

fn tool_call(id: &str, name: &str, input: serde_json::Value) -> WbEvent {
    WbEvent::Tool {
        id: id.into(),
        name: name.into(),
        input,
        parent: None,
    }
}

fn tool_result(id: &str, output: &str) -> WbEvent {
    WbEvent::ToolResult {
        id: id.into(),
        output: output.into(),
        images: vec![],
        is_error: false,
        truncated: false,
        parent: None,
    }
}

/// `terminal_read`'s answer (terminal/api.rs): the command's record, and a piece of what it printed.
fn terminal_read(command: &str, output: &str, kind: &str) -> String {
    json!({
        "terminal": {"id": "cmd-1", "command": command, "status": "completed", "exitCode": 0},
        "output": output,
        "next": output.len(),
        "outputKind": kind,
    })
    .to_string()
}

#[test]
fn a_shared_terminal_command_links_the_url_a_later_read_shows() {
    let mut commands = Commands::default();
    let command = "cd nexus && git push -u origin HEAD && gh pr create --fill | cat";
    let run = tool_call(
        "t1",
        "mcp__nexus_app__terminal_run",
        json!({"command": command, "request_id": "r1"}),
    );
    assert!(commands.event(&run).is_empty());
    // `terminal_run` answers with the command's record before it printed anything.
    let started = json!({"id": "cmd-1", "command": command, "status": "running", "exitCode": null}).to_string();
    assert!(commands.event(&tool_result("t1", &started)).is_empty());
    // The output comes in a read of its own, painted by the PTY, with `\r\n` line ends.
    let read = tool_call("t2", "mcp__nexus_app__terminal_read", json!({"id": "cmd-1"}));
    assert!(commands.event(&read).is_empty());
    let printed = format!("\u{1b}]11;?\u{1b}\\\u{1b}[6n\r\nCreating pull request\r\n\u{1b}[0m{PR}\u{1b}[m\r\n");
    assert_eq!(
        commands.event(&tool_result("t2", &terminal_read(command, &printed, "process_output"))),
        [PR]
    );
    assert!(commands.1.is_empty(), "a result ends its call");
}

#[test]
fn a_shared_terminal_links_a_url_after_the_cli_spinner_redraws() {
    let command = "git push -u origin HEAD && GH_PAGER=cat gh pr create --draft --fill";
    let printed = format!(
        "Creating draft pull request\r\n\r\n\u{1b}[?25l\r\u{1b}[K\r\u{1b}[36m⣾\u{1b}[0m\r\u{1b}[K\r\u{1b}[36m⣽\u{1b}[0m\u{1b}[?25h\r\u{1b}[K{PR}\r\n"
    );
    let mut commands = Commands::default();
    commands.event(&tool_call(
        "read",
        "mcp__nexus_app__terminal_read",
        json!({"id": "cmd-1"}),
    ));
    assert_eq!(
        commands.event(&tool_result(
            "read",
            &terminal_read(command, &printed, "process_output")
        )),
        [PR]
    );
    assert!(
        terminal_created(&terminal_read(command, &format!("⣾ {PR}\r\n"), "process_output")).is_empty(),
        "a URL beside other text still does not count"
    );
}

#[test]
fn a_shared_terminal_result_counts_only_for_a_create_command_s_own_output() {
    let mut commands = Commands::default();
    let read = |commands: &mut Commands, id: &str, result: String| {
        commands.event(&tool_call(id, "nexus_app.terminal_read", json!({"id": "cmd-1"})));
        commands.event(&tool_result(id, &result))
    };
    assert!(
        read(
            &mut commands,
            "t1",
            terminal_read("echo 'gh pr create'", &created(PR), "process_output")
        )
        .is_empty(),
        "the command only names it"
    );
    assert!(
        read(
            &mut commands,
            "t2",
            terminal_read("gh pr create --fill", &created(PR), "reviewed_summary")
        )
        .is_empty(),
        "a summary is not the command's output"
    );
    assert!(read(&mut commands, "t3", "not json".into()).is_empty());
    assert_eq!(
        read(
            &mut commands,
            "t4",
            terminal_read("gh pr create --fill", &created(PR), "history_only")
        ),
        [PR]
    );
    commands.event(&tool_call(
        "t5",
        "mcp__nexus_app__terminal_input",
        json!({"id": "cmd-1"}),
    ));
    assert!(commands.1.is_empty(), "only the tools that carry output are kept");
}

#[test]
fn terminal_escapes_go_and_text_stays() {
    assert_eq!(without_escapes("\u{1b}[1;37ma\u{1b}[m b"), "a b");
    assert_eq!(without_escapes("x\u{1b}]0;title\u{7}y\u{1b}]11;?\u{1b}\\z"), "xyz");
    assert_eq!(without_escapes("plain"), "plain");
}

#[test]
fn terminal_tools_are_known_by_any_agent_s_name_for_them() {
    for name in [
        "terminal_read",
        "mcp__nexus_app__terminal_run",
        "nexus_app.terminal_read",
        "nexus_app/terminal_run",
    ] {
        assert!(is_terminal_tool(name), "{name}");
    }
    for name in [
        "terminal_input",
        "mcp__nexus_app__terminal_open",
        "mcp__custom__terminal_read",
        "Bash",
        "my_terminal_run",
    ] {
        assert!(!is_terminal_tool(name), "{name}");
    }
}

#[test]
fn heredoc_stripping_keeps_a_shift_and_a_here_string() {
    assert_eq!(strip_heredocs("echo $((1<<2))"), "echo $((1<<2))");
    assert_eq!(strip_heredocs("cat <<< \"x\""), "cat <<< \"x\"");
    assert_eq!(strip_heredocs("cat <<EOF\nbody\nEOF\nls"), "cat <<EOF\nls");
}
