# Desktop releases on request

This page is the design of releases that a person starts from GitHub. A tag pushed by hand starts nothing. It is for the people
who release Nexus for desktop and for the people who set up the repository. The steps of a release are in
[RELEASE.md](RELEASE.md). The workflow is `.github/workflows/release.yml`.

## Conclusion

- Anyone in the team `eng` starts a release with "Run workflow" on `release.yml`, from `main`. Nobody needs an admin
  right or a tag.
- Nothing waits for an approval: no environment of a desktop release has a reviewer.
- Nothing runs on a schedule. Every run is a person's request.
- A request also publishes beta and stable. The `publish` job creates the tag.

| Channel | By request | By tag | Signs in | Publishes from |
| --- | --- | --- | --- | --- |
| rehearsal | yes | no | `release` | nothing; it reads the beta feed from `release` |
| beta | yes: `<version>-beta.<next N>` | no: the run makes `v<x.y.z>-beta.<N>` | `release` | `release` |
| stable | yes: the app's version | no: the run makes `v<x.y.z>` | `release` | `release` |

Every environment of a desktop release takes only the branch `main`. A run on a tag or on another branch uses that
ref's copy of the workflow, which no review checked, so it must not reach a secret or a publisher account. A run of
`main` uses the workflow that a reviewed pull request merged.

## Who can do what

| Action | Who | What limits it |
| --- | --- | --- |
| Ask for a `dry_run` or a rehearsal | Anyone in `eng` | It publishes nothing. A rehearsal signs with `release`'s secrets, as a beta would |
| Start a stable or beta release | Anyone in `eng`, by request | The same checks. The tag ruleset stops a change or deletion of a tag |
| Move a feed back | Anyone in `eng` | See "Rollback" |

No one approves a release. "Run workflow" needs write access to this repository, which every member of `eng` has. A
request builds only a commit that a pull request merged, on `main`, with a green `desktop` run. The workflow checks no
team.

## How a request runs

The inputs are the channel, the commit (`sha`) and `dry_run`. The `plan` job does these checks in order. A refused
request builds nothing.

1. The request runs from `main`. The workflow that reads a secret is always code that a pull request merged.
2. The commit is on `main`, and its `desktop` run on `main` is green. An empty `sha` takes the newest such commit.
   `main` cancels a run when the next merge lands, so the head of `main` is often not green.
3. The version comes from `apps/desktop/Cargo.toml` at that commit. A beta is `<version>-beta.<N>`, with the next `N` of its tags. Stable is `<version>`. A GitHub release of that
   version, or its tag on another commit, refuses the request: set the next version in `Cargo.toml`.
4. `dry_run` stops here. The run's summary says who asked, which commit, which version and which channel. It costs
   about one minute.
5. The builds run, then the `release` job signs in `release`. It hands the files to the `publish` job as a workflow
   artifact kept one day. The `publish` job runs in `release` too. It first creates the tag `v<version>` on the commit, with the workflow's own token, so the tag starts no second
   run. Then it uploads, creates the GitHub release and moves the feed.

A rehearsal does steps 1, 2, 3 and 5 in `release`, and publishes nothing. It signs with what `release` holds, and a
missing secret is a notice, not a failure: see [RELEASE.md](RELEASE.md), "Rehearse".

## Cost

Measured on the first rehearsal run of this workflow (2026-11-30):

| Job | Runner | Minutes |
| --- | --- | --- |
| `plan` | Linux | under 1 |
| `host` | Linux | 7.5 |
| `build`, Linux | Linux | 18 |
| `build`, Windows | Windows | 34 |
| `build`, macOS | macOS | more than 34.5 (the run was cancelled before it ended) |
| `release` | macOS | not measured yet (its limit is 60) |
| `publish` | Linux | not measured yet (its limit is 20) |

A build costs at least 95 runner minutes, plus the `release` and `publish` jobs. The cost is five runner slots for
about 40 minutes, one of them a macOS runner.

## Tags

A stable or beta release needs a `v*` tag, because a GitHub release is a tag. The ruleset "release tags" has no rule
on creations, so anyone with write access creates one. Its rules on updates, deletions and force pushes stay. The
options were, shortest first:

| Option | How the tag is made | Settings it needs |
| --- | --- | --- |
| A, removed | A person with write access pushes the tag. | Remove the rule "restrict creations" from "release tags", and `release` takes `v*` tags. |
| B, built and set | The requested run goes on from `main`. After the signing, the `publish` job creates the tag with the workflow's own token. | Remove "restrict creations", and `release` takes only the branch `main`. |
| C, rejected | A GitHub App pushes or creates the tag. | The App on this repository, a ruleset bypass for it, and its secrets in an environment. |

Option A was removed because a tag run uses the workflow at the tagged commit, on any branch. With no reviewer, a
changed workflow on a pushed tag would read the signing secrets. A check in the workflow cannot stop it: the changed
copy skips the check. Only the environment's branches can, so `release` takes only `main`.

The ruleset also covers `cli-v*`, and "mobile release tags" covers `mobile-v*`. The `cli-release` and
`mobile-release` environments have no reviewer: anyone with write access releases the CLI and the mobile app. The
mobile app releases from a run on `main`, which makes its own tag.
To change only the desktop, move `v*` to a ruleset of its own.

Option C needs the most settings. If the App pushes the tag, the run belongs to the App, not to the person who
asked.

## Rollback

The app never installs an older version than the one it runs. So a rollback has two parts.

- **Stop the spread.** Move `latest.json` back to an older version's own `latest.json`, which its folder keeps.
  People who did not update yet stay on that version. "Run workflow" with the channel and `move_back_to` does it: see
  [RELEASE.md](RELEASE.md), "Move a feed back". It waits for no approval.
- **Bring people back.** Release the last good commit again under a newer version. People who took the bad version
  then update to good code: revert on `main`, set the next version, and request the release.

## Options we rejected

- Call the services' release workflow. It promotes a container image with a GitOps commit and builds nothing, and a
  public repository cannot call a workflow of a private one.
- A team `release-desktop` and a check of the requester. GitHub already asks write access for "Run workflow". The
  check would need a GitHub App that reads teams, its secrets and one more environment.
- A full build for `dry_run`. The `rehearsal` channel does that. `dry_run` answers in one minute.
- A read of the feed's `commit` field in `plan`. It needs the bucket's identity before any build, in a job of its own.

## Settings

Each row is what a part needs. The rows on `release` and the ruleset are set.

| Setting | Value | Without it |
| --- | --- | --- |
| Ruleset "release tags" | Remove "restrict creations" | Only an admin pushes a tag, and a request stops at "Create the tag" in its `publish` job |
| `release` deployment branches | The branch `main` only, no tag | A run on a tag or another branch reads the signing secrets |
| The beta and stable publishers | The identity provider lets them sign in only from `release.yml` on `main`, in `release` | A beta or stable run, or a move back, is signed and then stops at "Sign in to the downloads bucket", before the tag and before it writes |
| Secret `RELEASE_SLACK_TOKEN` and variable `RELEASE_SLACK_CHANNEL_ID`, in `release` | A Slack app with `chat:write` only, invited to the release channel only, and that channel's id | A beta or stable run posts no notice, and says so |
| Reviewers of `release` | None | A release waits for a reviewer before its `release` job |
