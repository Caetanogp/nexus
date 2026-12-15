use serde_json::json;

use super::*;

impl Commands {
    /// The URLs an event's command created.
    fn urls(&mut self, event: &WbEvent) -> Vec<String> {
        self.event(event).created
    }
}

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
    assert!(commands.urls(&tool("t1", "Bash", "gh pr create --fill")).is_empty());
    assert!(commands.urls(&tool("t2", "Bash", "ls")).is_empty());
    assert_eq!(commands.shell.len(), 1, "only a command that may create one is kept");
    assert!(commands.urls(&result("t2", PR)).is_empty(), "ls created nothing");
    assert_eq!(commands.urls(&result("t1", &created(PR))), [PR]);
    assert!(commands.shell.is_empty(), "a result ends its command");
    assert!(commands.urls(&result("t1", &created(PR))).is_empty(), "told once");
    assert!(commands.urls(&tool("t3", "Read", "gh pr create")).is_empty());
    assert!(commands.shell.is_empty(), "only the shell runs commands");
}

/// A sub-agent's calls carry the id of the tool call that started it (Claude Code's `parent_tool_use_id`). The
/// pull requests it opens are the session's too.
#[test]
fn a_sub_agent_s_create_command_links_its_url() {
    let in_sub_agent = |mut event: WbEvent| {
        match &mut event {
            WbEvent::Tool { parent, .. } | WbEvent::ToolResult { parent, .. } => *parent = Some("task-1".into()),
            _ => unreachable!("a tool call or its result"),
        }
        event
    };
    let mut commands = Commands::default();
    let shell = json!({"command": "git push -u origin HEAD && gh pr create --fill"});
    assert!(commands.urls(&in_sub_agent(tool_call("t1", "Bash", shell))).is_empty());
    assert_eq!(commands.urls(&in_sub_agent(tool_result("t1", &created(PR)))), [PR]);

    let command = "gh pr create --fill | cat";
    let run = tool_call(
        "t2",
        "mcp__nexus_app__terminal_run",
        json!({"command": command, "request_id": "r1"}),
    );
    assert!(commands.urls(&in_sub_agent(run)).is_empty());
    let started = json!({"id": "cmd-1", "command": command, "status": "running", "exitCode": null}).to_string();
    assert!(commands.urls(&in_sub_agent(tool_result("t2", &started))).is_empty());
    let read = tool_call("t3", "mcp__nexus_app__terminal_read", json!({"id": "cmd-1"}));
    assert!(commands.urls(&in_sub_agent(read)).is_empty());
    let printed = format!("Creating pull request\r\n{PR13}\r\n");
    assert_eq!(
        commands.urls(&in_sub_agent(tool_result(
            "t3",
            &terminal_read(command, &printed, "process_output")
        ))),
        [PR13],
        "in the shared terminal too"
    );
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
    assert!(commands.urls(&run).is_empty());
    // `terminal_run` answers with the command's record before it printed anything.
    let started = json!({"id": "cmd-1", "command": command, "status": "running", "exitCode": null}).to_string();
    assert!(commands.urls(&tool_result("t1", &started)).is_empty());
    // The output comes in a read of its own, painted by the PTY, with `\r\n` line ends.
    let read = tool_call("t2", "mcp__nexus_app__terminal_read", json!({"id": "cmd-1"}));
    assert!(commands.urls(&read).is_empty());
    let printed = format!("\u{1b}]11;?\u{1b}\\\u{1b}[6n\r\nCreating pull request\r\n\u{1b}[0m{PR}\u{1b}[m\r\n");
    assert_eq!(
        commands.urls(&tool_result("t2", &terminal_read(command, &printed, "process_output"))),
        [PR]
    );
    assert!(commands.terminal.is_empty(), "a result ends its call");
}

#[test]
fn a_shared_terminal_links_a_url_after_the_cli_spinner_redraws() {
    let command = "git push -u origin HEAD && GH_PAGER=cat gh pr create --draft --fill";
    let printed = format!(
        "Creating draft pull request\r\n\r\n\u{1b}[?25l\r\u{1b}[K\r\u{1b}[36m⣾\u{1b}[0m\r\u{1b}[K\r\u{1b}[36m⣽\u{1b}[0m\u{1b}[?25h\r\u{1b}[K{PR}\r\n"
    );
    let mut commands = Commands::default();
    commands.urls(&tool_call(
        "read",
        "mcp__nexus_app__terminal_read",
        json!({"id": "cmd-1"}),
    ));
    assert_eq!(
        commands.urls(&tool_result(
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
        commands.urls(&tool_call(id, "nexus_app.terminal_read", json!({"id": "cmd-1"})));
        commands.urls(&tool_result(id, &result))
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
    commands.urls(&tool_call(
        "t5",
        "mcp__nexus_app__terminal_input",
        json!({"id": "cmd-1"}),
    ));
    assert!(
        commands.terminal.is_empty(),
        "only the tools that carry output are kept"
    );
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

const PR13: &str = "https://github.com/o/r/pull/13";
const PR14: &str = "https://github.com/o/r/pull/14";

fn printed(urls: &[&str]) -> String {
    urls.iter().map(|url| created(url)).collect()
}

#[test]
fn a_create_in_a_loop_links_every_url_it_printed() {
    let output = printed(&[PR, PR13, PR14]);
    assert_eq!(
        created_by("for b in a b c; do gh pr create --head \"$b\" --fill; done", &output),
        [PR, PR13, PR14]
    );
    assert_eq!(
        created_by(
            "for b in a b c\ndo\n  git push origin \"$b\"\n  gh pr create --head \"$b\" --fill\ndone",
            &output
        ),
        [PR, PR13, PR14],
        "a loop over lines"
    );
    assert_eq!(
        created_by(
            "git branch --list 'feat/*' | while read b; do gh pr create --head \"$b\" --fill; done",
            &output
        ),
        [PR, PR13, PR14],
        "a while loop"
    );
    assert!(
        created_by(
            "for b in a b c; do gh pr create --head \"$b\"; done; gh pr list",
            &output
        )
        .is_empty(),
        "a list beside the loop still drops every URL"
    );
    assert!(
        created_by(
            "for b in a b c; do gh pr list --head \"$b\"; gh pr create --head \"$b\"; done",
            &output
        )
        .is_empty(),
        "so does a list inside it"
    );
    assert!(
        created_by("for b in a b c; do echo \"$b\"; done; gh pr create --fill", &output).is_empty(),
        "a create after the loop ran once"
    );
    assert!(
        created_by("for b in a b; do gh pr create --head \"$b\"; done", &created(MR)).is_empty(),
        "only the looped host's URLs"
    );
}

#[test]
fn a_gh_api_write_beside_a_create_keeps_its_url() {
    let command = "gh pr create --fill && gh api repos/o/r/pulls/$n/requested_reviewers -f 'reviewers[]=bot'";
    assert_eq!(created_by(command, &created(PR)), [PR]);
    for write in [
        "gh api -X POST repos/o/r/issues/1/labels --input labels.json",
        "gh api --method PATCH repos/o/r/pulls/$n -F draft=false",
        "gh api --method=DELETE repos/o/r/git/refs/heads/x",
        "gh api -XPUT repos/o/r/pulls/$n/merge",
        "gh api repos/o/r/issues/$n/comments --raw-field body=done",
    ] {
        assert_eq!(
            created_by(&format!("gh pr create --fill; {write}"), &created(PR)),
            [PR],
            "{write}"
        );
    }
    for read in [
        "gh api repos/o/r/pulls",
        "gh api -X GET repos/o/r/pulls -f state=all",
        "gh api --method get repos/o/r/pulls",
        "gh api -X 'POST' repos/o/r/pulls",
        "gh api graphql -f query='{ viewer { login } }'",
        "glab api projects/1/merge_requests",
    ] {
        assert!(
            created_by(&format!("gh pr create --fill; {read}"), &created(PR)).is_empty(),
            "{read}"
        );
    }
}

#[test]
fn a_gh_api_post_to_pulls_is_a_create() {
    let jq = "gh api repos/o/r/pulls -f title=Fix -f head=feat -f base=main --jq .html_url";
    assert_eq!(created_by(jq, &format!("{PR}\n")), [PR]);
    let json = format!(
        "{{\"url\":\"https://api.github.com/repos/o/r/pulls/12\",\"html_url\":\"{PR}\",\"number\":12,\
         \"head\":{{\"repo\":{{\"html_url\":\"https://github.com/o/r\"}}}}}}"
    );
    assert_eq!(
        created_by("gh api -X POST /repos/o/r/pulls --input pr.json", &json),
        [PR],
        "its JSON's html_url"
    );
    let pretty = format!("{{\n  \"html_url\": \"{PR}\",\n  \"number\": 12\n}}\n");
    assert_eq!(
        created_by("gh api --method POST repos/o/r/pulls -f title=x", &pretty),
        [PR],
        "pretty JSON"
    );
    assert_eq!(
        created_by(
            "glab api --method POST projects/42/merge_requests -f title=x",
            &format!("{{\"web_url\":\"{MR}\"}}")
        ),
        [MR],
        "GitLab's web_url"
    );
    for not_a_create in [
        "gh api repos/o/r/pulls/12/reviews -f event=APPROVE",
        "gh api -X PATCH repos/o/r/pulls -f title=x",
        "gh api repos/o/r/issues -f title=x",
    ] {
        assert!(created_by(not_a_create, &json).is_empty(), "{not_a_create}");
    }
    assert!(
        created_by("gh pr create --fill", &json).is_empty(),
        "JSON counts only for an API create"
    );
}

/// What Claude Code answers a background command with.
fn started_in_background(id: &str) -> String {
    format!(
        "Command running in background with ID: {id}. Output is being written to: /tmp/claude-0/x/tasks/{id}.output. \
         If it is still running after 30m in the background, it will be stopped and you will be notified."
    )
}

#[test]
fn a_background_command_links_when_its_output_is_read() {
    let mut commands = Commands::default();
    let command = "for b in a b; do gh pr create --head \"$b\" --fill; done";
    commands.urls(&tool_call(
        "t1",
        "Bash",
        json!({"command": command, "run_in_background": true}),
    ));
    assert!(
        commands
            .event(&tool_result("t1", &started_in_background("b1")))
            .is_empty()
    );
    commands.urls(&tool_call("t2", "TaskOutput", json!({"task_id": "b1", "block": true})));
    let output = format!(
        "<retrieval_status>success</retrieval_status>\n\n<task_id>b1</task_id>\n\n<status>completed</status>\n\n\
         <exit_code>0</exit_code>\n\n<output>\n{}</output>",
        printed(&[PR, PR13])
    );
    assert_eq!(commands.urls(&tool_result("t2", &output)), [PR, PR13]);

    commands.urls(&tool_call("t3", "BashOutput", json!({"bash_id": "b1"})));
    assert_eq!(
        commands.urls(&tool_result("t3", &format!("<stdout>\n{PR14}\n</stdout>"))),
        [PR14],
        "BashOutput, Claude Code's older reader"
    );

    let file = "/tmp/claude-0/x/tasks/b1.output";
    commands.urls(&tool_call("t4", "Read", json!({"file_path": file})));
    assert_eq!(
        commands.urls(&tool_result("t4", &format!("     1\tCreating\n     2→{PR}\n"))),
        [PR],
        "Read on its output file"
    );
    commands.urls(&tool_call(
        "t5",
        "Bash",
        json!({"command": format!("tail -n 20 {file}")}),
    ));
    assert_eq!(
        commands.urls(&tool_result("t5", &created(PR13))),
        [PR13],
        "tail on its output file"
    );
}

#[test]
fn a_background_read_counts_only_for_a_create_command() {
    let mut commands = Commands::default();
    commands.urls(&tool_call("t1", "Bash", json!({"command": "gh pr list"})));
    assert!(
        commands
            .event(&tool_result("t1", &started_in_background("b1")))
            .is_empty()
    );
    commands.urls(&tool_call("t2", "TaskOutput", json!({"task_id": "b1"})));
    assert!(
        commands.urls(&tool_result("t2", &created(PR))).is_empty(),
        "a list is never kept"
    );
    commands.urls(&tool_call(
        "t3",
        "Bash",
        json!({"command": "gh pr create --fill; gh pr list"}),
    ));
    commands.urls(&tool_result("t3", &started_in_background("b2")));
    commands.urls(&tool_call("t4", "TaskOutput", json!({"task_id": "b2"})));
    assert!(
        commands.urls(&tool_result("t4", &created(PR))).is_empty(),
        "its own rules still hold"
    );
    commands.urls(&tool_call("t5", "TaskOutput", json!({"task_id": "unknown"})));
    assert!(commands.urls(&tool_result("t5", &created(PR))).is_empty());
    let moved = "Command was manually backgrounded by user with ID: b3. Output is being written to: /tmp/b3.output.";
    commands.urls(&tool_call("t6", "Bash", json!({"command": "gh pr create --fill"})));
    assert!(commands.urls(&tool_result("t6", moved)).is_empty());
    commands.urls(&tool_call("t7", "Read", json!({"file_path": "/tmp/b3.output"})));
    assert_eq!(
        commands.urls(&tool_result("t7", &created(PR))),
        [PR],
        "a command the person moved to the background"
    );
}

const PUSHED: &str =
    "remote:      https://github.com/o/r/pull/new/feat\nTo github.com:o/r.git\n * [new branch]      feat -> feat\n";

fn feat() -> PushedBranch {
    PushedBranch {
        host: "github.com".into(),
        repository: "o/r".into(),
        branch: "feat".into(),
    }
}

#[test]
fn a_push_names_the_branches_it_pushed() {
    for command in [
        "git push -u origin HEAD",
        "git -C ../repo push origin feat",
        "cd x && git -c core.sshCommand=ssh push --force-with-lease",
        "/bin/zsh -lc 'git push origin feat && gh pr create --fill'",
        "for b in a b; do git push origin \"$b\"; done",
    ] {
        assert_eq!(found(command, PUSHED, true).pushed, [feat()], "{command}");
    }
    for command in [
        "echo 'git push origin feat'",
        "git log --grep push",
        "cat push.log",
        "git pushx",
    ] {
        assert!(found(command, PUSHED, true).pushed.is_empty(), "{command}");
    }
}

#[test]
fn a_running_session_finds_pushes_in_every_kind_of_result() {
    let mut commands = Commands::default();
    commands.event(&tool_call("t1", "Bash", json!({"command": "git push -u origin feat"})));
    assert_eq!(commands.event(&tool_result("t1", PUSHED)).pushed, [feat()]);

    commands.event(&tool_call(
        "t2",
        "mcp__nexus_app__terminal_read",
        json!({"id": "cmd-1"}),
    ));
    let read = terminal_read(
        "git push -u origin feat",
        &PUSHED.replace('\n', "\r\n"),
        "process_output",
    );
    assert_eq!(
        commands.event(&tool_result("t2", &read)).pushed,
        [feat()],
        "the shared terminal"
    );

    commands.event(&tool_call(
        "t3",
        "Bash",
        json!({"command": "./push-all.sh && git push origin feat", "run_in_background": true}),
    ));
    commands.event(&tool_result("t3", &started_in_background("b9")));
    commands.event(&tool_call("t4", "TaskOutput", json!({"task_id": "b9"})));
    assert_eq!(
        commands.event(&tool_result("t4", PUSHED)).pushed,
        [feat()],
        "a background push"
    );
}

#[test]
fn line_numbers_go_and_text_stays() {
    assert_eq!(without_line_numbers("     1\ta\n    12→b\nc 1\t2"), "a\nb\nc 1\t2");
}

#[test]
fn heredoc_stripping_keeps_a_shift_and_a_here_string() {
    assert_eq!(strip_heredocs("echo $((1<<2))"), "echo $((1<<2))");
    assert_eq!(strip_heredocs("cat <<< \"x\""), "cat <<< \"x\"");
    assert_eq!(strip_heredocs("cat <<EOF\nbody\nEOF\nls"), "cat <<EOF\nls");
}
