use super::*;

const PR: &str = "https://github.com/o/r/pull/12";

fn url(text: &str) -> WorkedPull {
    WorkedPull::Url(text.into())
}

fn number(number: u64, dir: Option<&str>) -> WorkedPull {
    WorkedPull::Number {
        number,
        dir: dir.map(str::to_string),
    }
}

#[test]
fn a_command_that_succeeded_names_the_pull_request_it_worked_on() {
    assert_eq!(worked_by(&format!("gh pr merge {PR} --squash"), "", true), [url(PR)]);
    assert_eq!(worked_by("gh pr checkout 12 -R o/r", "", true), [url(PR)]);
    assert_eq!(
        worked_by("gh pr ready --repo=ghe.example.com/o/r 7", "", true),
        [url("https://ghe.example.com/o/r/pull/7")]
    );
    assert_eq!(
        worked_by("gh pr review 12 --approve --body 'LGTM' -R o/r", "", true),
        [url(PR)],
        "past a flag's value"
    );
    assert_eq!(
        worked_by("gh pr merge 12 --auto", "", true),
        [number(12, None)],
        "in the session's folder"
    );
    assert_eq!(
        worked_by("cd nexus && cd sub && gh pr merge '#12'", "", true),
        Vec::<WorkedPull>::new(),
        "a quoted selector is text"
    );
    assert_eq!(
        worked_by("cd nexus && gh pr ready 12", "", true),
        [number(12, Some("nexus"))]
    );
    assert_eq!(
        worked_by("cd /src/r && gh pr ready 12", "", true),
        [number(12, Some("/src/r"))]
    );
}

#[test]
fn a_command_that_failed_or_names_no_number_links_nothing_from_its_words() {
    assert!(worked_by(&format!("gh pr merge {PR}"), "X Pull request is not mergeable", false).is_empty());
    assert!(worked_by("gh pr checkout feat/x", "", true).is_empty(), "a branch");
    assert!(
        worked_by("gh pr merge --auto", "", true).is_empty(),
        "the current branch's"
    );
    assert!(
        worked_by("cd \"$dir\" && gh pr merge 12", "", true).is_empty(),
        "an unknown folder"
    );
    assert!(
        worked_by("gh pr merge https://gitlab.com/g/p/-/merge_requests/3", "", true).is_empty(),
        "not GitHub's"
    );
}

#[test]
fn list_view_and_text_commands_never_count() {
    for command in [
        "gh pr list --state merged",
        "gh search prs --author @me",
        "gh pr view 12 -R o/r",
        "echo 'gh pr merge 12 -R o/r'",
        "cat merged.log",
    ] {
        assert!(
            worked_by(command, "✓ Merged pull request o/r#12 (Fix)\n", true).is_empty(),
            "{command}"
        );
    }
}

#[test]
fn gh_s_success_lines_name_the_pull_request() {
    let merged = "✓ Merged pull request o/r#12 (Fix the thing)\n✓ Deleted local branch feat\n";
    assert_eq!(
        worked_by("for n in 12 13; do gh pr merge \"$n\"; done", merged, false),
        [url(PR)]
    );
    for line in [
        "✓ Squashed and merged pull request o/r#12 (Fix)",
        "✓ Rebased and merged pull request o/r#12 (Fix)",
        "✓ Pull request o/r#12 will be automatically merged via squash when all requirements are met",
        "✓ Pull request o/r#12 will be added to the merge queue for main when ready",
        "✓ Pull request o/r#12 (Fix) is marked as \"ready for review\"",
        "! Pull request o/r#12 was already merged",
        "✓ Approved pull request o/r#12",
        "- Reviewed pull request o/r#12",
        "+ Requested changes to pull request o/r#12",
    ] {
        assert_eq!(worked_by("gh pr merge \"$n\"", line, false), [url(PR)], "{line}");
    }
    assert_eq!(
        worked_by("cd r && gh pr merge \"$n\"", "✓ Merged pull request #12 (Fix)", false),
        [number(12, Some("r"))],
        "a bare number, in the folder it ran in"
    );
    assert_eq!(
        worked_by(
            "gh pr merge \"$n\" -R ghe.example.com/o/r",
            "✓ Merged pull request o/r#12 (Fix)",
            false
        ),
        [url("https://ghe.example.com/o/r/pull/12")],
        "on the host -R named"
    );
    assert!(
        worked_by(
            "cd a && gh pr merge \"$x\"; cd ../b && gh pr merge \"$y\"",
            "✓ Merged pull request #12",
            false
        )
        .is_empty(),
        "a bare number from one of two folders"
    );
    assert!(
        worked_by("gh pr merge \"$n\"", "Pull request o/r#12 is not mergeable", false).is_empty(),
        "not a success line"
    );
}

#[test]
fn folders_follow_each_cd() {
    assert_eq!(moved(&Some(None), "a"), Some(Some("a".into())));
    assert_eq!(moved(&Some(Some("a".into())), "b/"), Some(Some("a/b/".into())));
    assert_eq!(moved(&Some(Some("a".into())), "/x"), Some(Some("/x".into())));
    assert_eq!(moved(&Some(None), "~/x"), None);
    assert_eq!(moved(&Some(None), "$HOME"), None);
    assert_eq!(moved(&None, "b"), None, "relative to an unknown folder");
}
