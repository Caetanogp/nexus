use super::*;

fn branch(host: &str, repository: &str, name: &str) -> PushedBranch {
    PushedBranch {
        host: host.into(),
        repository: repository.into(),
        branch: name.into(),
    }
}

/// `wb_pushed_branches` answers each branch flat, with its time, as contract.ts declares it.
#[test]
fn a_machines_pushed_branches_cross_the_wire_flat() {
    let pushed = Pushed {
        branch: branch("github.com", "o/r", "feat"),
        at: 7,
    };
    let wire = serde_json::to_value(vec![pushed.clone()]).expect("pushed branches serialize");
    assert_eq!(
        wire,
        serde_json::json!([{ "host": "github.com", "repository": "o/r", "branch": "feat", "at": 7 }])
    );
    let read: Vec<Pushed> = serde_json::from_value(wire).expect("the answer reads back");
    assert_eq!(Pushed::pairs(read), [(branch("github.com", "o/r", "feat"), 7)]);
}

/// What `git push -u origin feat` prints for a new branch on GitHub.
const NEW_BRANCH: &str = "Enumerating objects: 5, done.
remote:
remote: Create a pull request for 'feat/x' on GitHub by visiting:
remote:      https://github.com/o/r/pull/new/feat/x
remote:
To github.com:o/r.git
 * [new branch]      feat/x -> feat/x
branch 'feat/x' set up to track 'origin/feat/x'.
";

#[test]
fn a_new_branch_is_read_from_the_hint_and_the_ref_line() {
    assert_eq!(pushed_in(NEW_BRANCH), [branch("github.com", "o/r", "feat/x")]);
}

#[test]
fn updated_and_forced_branches_count() {
    let output = "To https://github.com/o/r.git\n   a1b2c3d..e4f5a6b  feat -> feat\n \
                  + 0123abc...4567def HEAD -> refs/heads/other (forced update)\n";
    assert_eq!(
        pushed_in(output),
        [
            branch("github.com", "o/r", "feat"),
            branch("github.com", "o/r", "other")
        ]
    );
}

#[test]
fn rejected_deleted_tags_and_up_to_date_refs_do_not_count() {
    let output = "To github.com:o/r.git\n ! [rejected]        main -> main (fetch first)\n \
                  - [deleted]         old\n * [new tag]         v1 -> v1\n = [up to date]      feat -> feat\n\
                  Everything up-to-date\n";
    assert!(pushed_in(output).is_empty());
    assert!(
        pushed_in(" * [new branch]      feat -> feat\n").is_empty(),
        "no remote named"
    );
    assert!(
        pushed_in("To /srv/git/r.git\n * [new branch]      feat -> feat\n").is_empty(),
        "a local remote"
    );
}

#[test]
fn several_remotes_each_name_their_branches() {
    let output = "To github.com:o/r.git\n * [new branch]      a -> a\nTo https://gitlab.example.com/g/p.git\n \
                  * [new branch]      b -> b\n";
    assert_eq!(
        pushed_in(output),
        [
            branch("github.com", "o/r", "a"),
            branch("gitlab.example.com", "g/p", "b")
        ]
    );
}

#[test]
fn remote_urls_name_their_host_and_repository() {
    let repo = |host: &str, path: &str| Some((host.to_string(), path.to_string()));
    assert_eq!(repository_of("https://github.com/o/r.git"), repo("github.com", "o/r"));
    assert_eq!(
        repository_of("https://x-access-token@github.com/o/r"),
        repo("github.com", "o/r")
    );
    assert_eq!(repository_of("git@github.com:o/r.git"), repo("github.com", "o/r"));
    assert_eq!(
        repository_of("ssh://git@GitHub.com:22/o/r.git"),
        repo("github.com", "o/r")
    );
    assert_eq!(repository_of("github.com:o/r.git"), repo("github.com", "o/r"));
    assert_eq!(repository_of("/srv/git/r.git"), None);
    assert_eq!(repository_of("C:/repos/r"), None);
    assert_eq!(repository_of("https://github.com/o"), None);
    assert_eq!(
        repository_of("https://gitlab.com/g/sub/p.git"),
        None,
        "a GitLab subgroup is not looked up"
    );
}
