# Leak gate

Every pull request runs `.github/workflows/leak-gate.yml`, which runs `.github/scripts/leak_gate.py tree` on every
tracked file:

| Tool | Config | On a finding |
| --- | --- | --- |
| gitleaks 8.30.1 | `gitleaks.toml` (gitleaks' default rules plus the allowlists here) | fails |
| semgrep 1.186.0 | `semgrep.yml`, tested against `semgrep.rs` and `semgrep.ts` | fails |
| trufflehog 3.100.0 | none, verified findings only | fails |
| gitleaks | `blocklist.toml` (internal ticket ids, links, staff addresses, private repository paths and names, the phone app's store accounts, app hosts) | fails |
| semgrep 1.186.0 | `permissive.yml` (permissive defaults), tested against `permissive.rs` and `permissive.ts` | fails |

It then runs `leak_gate.py commits <base> <head>`: gitleaks with `gitleaks.toml` and `blocklist.toml` on the lines each
of the pull request's commits adds. A secret that one commit adds and a later one removes is still in the history, so
it fails too. The same two configs scan each commit's message, author, committer and trailers: a ticket id, a private
link or a private path there fails.

Last, `leak_gate.py text pr` scans the pull request's title and description the same way. The job runs again when
either is edited.

In commit metadata and in the title and description, the `staff-email` and `personal-email` rules only warn. A
contributor's own address is theirs to publish. Use your GitHub noreply address if you want to keep it private (see
CONTRIBUTING.md).

The same job runs `cargo deny --locked check advisories` (`deny.toml`), which fails on a crate RustSec flags or
a yanked crate. It also runs `npm audit --omit=dev` in `apps/mobile` and `.github/tools/eas-cli`, as a warning
only.

A finding names the tool, the rule, the file and the line. It never prints the matched value.

## Run it locally

Install the three tools, then:

```sh
python3 .github/scripts/leak_gate.py tree                                       # the whole tree, as CI does
python3 .github/scripts/leak_gate.py commits $(git rev-parse origin/main HEAD)  # your branch's commits, as CI does
python3 .github/scripts/leak_gate.py staged                                     # only what you are about to commit
gh pr view --json title,body -q '.title + "\n\n" + .body' | python3 .github/scripts/leak_gate.py text pr  # the PR text
```

`pre-commit install` wires the staged scan into `git commit` (`.pre-commit-config.yaml`).

## Adding an exception

Never allowlist a value. Name the file and the rule, and write in the entry's `description` what the matched text
is and why it is not a secret. A test fake is better named as one (`fake_`, `test_`, `dummy_`) than allowlisted.
A secret trufflehog confirmed live is rotated, never allowlisted.

## Permissive defaults

`permissive.yml` fails a default that grants access when a value is missing or unreadable:

- `unwrap_or(true)` or `unwrap_or_default()` on a permission, policy, trust or control value;
- `None | Some("off") =>` and other arms that give a missing mode a permissive one;
- a test named for a relaxation (`no_opt_in`, `without_consent`, `auto_approve`, `trust_all`).

Take the restrictive value. A reviewer approves each exception. For a safe default, mark the line, or the line before
it, with the reason: `// nosemgrep: rust-permissive-default -- <why this default is safe>`. A marker with no reason
fails. A test named for a relaxation needs an entry in its rule's allowlist, with the reason.
