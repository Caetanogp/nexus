# Contributing to Nexus

Thanks for helping. This guide is for anyone who wants to change the desktop app, the `nexus` command line, the
phone app or the shared crates. It says how to set up, what we expect in a pull request, and how to sign your work.
By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Who opens and who merges

- Anyone may open a pull request. You do not need to be a member of Nexus or to ask first.
- Only members of Nexus (the [nexus-xyz](https://github.com/nexus-xyz) organization on GitHub) merge them.
  A member reviews your pull request, and a member merges it once it is approved and its checks pass.
- When the reviews and required checks pass, a member adds the pull request to the queue for `main`.
  Select **Merge when ready** on GitHub. The queue runs the required checks on the pull request with `main`
  and the pull requests ahead of it. If they pass, the queue squash-merges the pull request.
  If they fail, the pull request leaves the queue.
- The `main` ruleset lets designated maintainers and integrations bypass the queue on a pull request.
  A bypass omits the queue's check run on the combined changes. Use the queue for normal merges.

## Before you start

- Search the [issues](https://github.com/nexus-xyz/nexus/issues) first. Someone may have reported it already.
- For a bug, open an issue with steps to reproduce, your platform and the app version.
- For a large change or a new feature, open an issue and agree on the approach before you write code.
- For a security problem, do not open an issue. Follow [SECURITY.md](SECURITY.md).
- For a question, ask in the [Q&A category of Discussions](https://github.com/nexus-xyz/nexus/discussions/categories/q-a).

### Find something to work on

- [`good first issue`](https://github.com/nexus-xyz/nexus/issues?q=is%3Aissue%20state%3Aopen%20label%3A%22good%20first%20issue%22)
  lists small, well-scoped issues for a first contribution.
- [`help wanted`](https://github.com/nexus-xyz/nexus/issues?q=is%3Aissue%20state%3Aopen%20label%3A%22help%20wanted%22)
  lists issues where maintainers would welcome a pull request. You do not need to ask first.
- Comment on the issue to say that you are working on it, so two people do not do the same work.
- If both lists are empty, ask in Discussions. A maintainer will suggest something.

### What we will probably not merge

- A new feature or a large refactor with no issue that agreed on the approach.
- A change without tests, unless the pull request says why it cannot be tested.
- A change that only restyles code. Fixes, tests and clearer names are welcome.
- Several unrelated changes in one pull request. Send them as separate pull requests.

## Set up

Follow "Build from source" in the [README](README.md). Then run the app in the `fast` profile:

```sh
cargo run -p nexus-desktop-gpui --locked --profile fast
```

rustup installs the Rust version that `rust-toolchain.toml` pins on first use.
The `.devcontainer/` folder builds a Linux box with the toolchain and the system packages, if you prefer a container.

These settings help while you work:

- `CARGO_PROFILE_DEV_DEBUG=0` turns off debug info. It fills a lot of disk for this crate.
- `CEF_PATH=$HOME/.cache/nexus-cef` shares one CEF download between checkouts.
- `NEXUS_BUILD_SHA=local` avoids rebuilds when the commit changes.

The [contributor guide](docs/guides/contributing.md) says where code goes, how state moves, and the rules that keep frames cheap.
[ARCHITECTURE.md](ARCHITECTURE.md) maps the repository.

## Tests and checks

Locally, run only the tests of the modules you changed, and clippy for the packages you changed.
CI runs the full suites below on every pull request. Do not run them locally.
Look at a failure outside your change only when CI reports it.
Filter tests by module path, for example
`cargo nextest run --locked -p nexus-desktop-gpui -E 'test(/^workspace::sidebar::/)'`
or `cargo test --locked -p nexus-agents entry::`.

CI checks each package on its own, never with `--workspace`. The desktop app turns on features of shared crates
that the CLI leaves off, so a workspace build tests a different CLI. These are the commands the workflows in
`.github/workflows` run.

Formatting, for every change:

```sh
cargo fmt --all -- --check
```

The desktop app (`desktop.yml`, on Linux, macOS and Windows):

```sh
cargo clippy --locked -p nexus-desktop-gpui --all-targets
cargo nextest run --locked -p nexus-desktop-gpui
```

The CLI (`cli.yml`):

```sh
cargo clippy --locked -p nexus-cli --no-default-features --all-targets -- -D warnings
cargo nextest run --locked -p nexus-cli --no-default-features
```

The shared crates (`crates.yml`), and the dependency licenses and sources:

```sh
cargo clippy --locked --workspace --exclude nexus-desktop-gpui --exclude nexus-cli --all-targets --all-features -- -D warnings
cargo nextest run --locked --workspace --exclude nexus-desktop-gpui --exclude nexus-cli --all-features
cargo deny --locked check licenses sources
```

The phone app and the kit (`mobile.yml`), from the repository root:

```sh
npm ci
npm run typecheck:kit
npm test
(cd apps/mobile && npm ci && npm run typecheck)
```

The tests use [cargo-nextest](https://nexte.st). `cargo test --locked -p <package>` also works.
[cargo-deny](https://github.com/EmbarkStudios/cargo-deny) checks dependencies against `deny.toml`.
Pull requests run the same checks, so keep them green.
If you have [just](https://github.com/casey/just), `just --list` shows shortcuts for some of these commands. It is optional.
The CLI and the shared crates fail on any clippy warning. The desktop app is not clippy-clean yet, so add no new
warnings there.
GPUI tests use `TestAppContext` and run without a display. `apps/desktop/src/pages/ui_tests.rs` and `crates/nexus-desktop-ui/src/motion/mark.rs` show the pattern.

Every fix lands with its test. For a bug fix, write a test that fails before your change and passes after it.
For a feature, add tests for the behavior you add. If a change cannot be tested, say why in the pull request.

## Style

- Run `cargo fmt`. The repository's `rustfmt.toml` sets the rules.
- Put logic that has no UI (sorting, labels, parsing, defaults) in a plain function with unit tests, not in `render`.
- Keep `render` cheap. It builds elements and does no heavy work.
- Log errors. Do not discard a `Result` with `let _ =`.
- In comments, docs and commit messages, use plain, short sentences.

## Coding agents

You may use coding agents to write your change, Nexus included. You are still the author:

- Read the whole diff before you open the pull request, and test it yourself.
- Write the pull request description and your answers to review comments in your own words.
- Do not open pull requests from an agent that runs without a person who reviews its work.

## Sign your work (DCO)

We use the [Developer Certificate of Origin](https://developercertificate.org/), version 1.1. It says you wrote the change,
or you have the right to submit it under this project's license. You do not sign a separate agreement.

Add a sign-off line to every commit:

```sh
git commit -s -m "fix: describe the change"
```

This adds a line like the one below, using your `user.name` and `user.email`:

```text
Signed-off-by: Your Name <you@example.com>
```

Use your real name. A pull request with unsigned commits cannot be merged.
To fix commits you already made, run `git rebase --signoff main` and force-push your branch.

Your commit email is public once the commit is pushed. To keep your address private, set `user.email` to your GitHub
noreply address (`ID+username@users.noreply.github.com`, shown under GitHub's email settings) before you commit.

By contributing, you agree that your contribution is licensed under the [MIT license](LICENSE).

## Pull requests

1. Fork the repository and create a branch from `main`. Members of Nexus can push a branch to this repository instead.
2. Make one focused change. Small pull requests get reviewed faster.
3. Add or update tests, and run the checks above.
4. Update the docs if behavior changes.
5. Open a pull request and fill in the template. Say what changed, why, and how you tested it.
6. A member of Nexus reviews it. Answer comments by pushing more commits to the same branch.
7. When it is approved and the required checks pass, a member of Nexus adds it to the merge queue.

## What to expect

- A maintainer gives a first response to a new issue or pull request within two working days.
  A first response is a review, a question or a label. It is not always a fix.
- Workflow runs from contributors outside the nexus-xyz organization wait for a maintainer's approval.
  A maintainer reads the change and approves the runs within one working day.
- Working days are Monday to Friday. If two working days pass without an answer, comment once on the issue or pull
  request. Mentioning or emailing maintainers does not move it up the queue.
- A maintainer may decline a change that does not fit the project, even a good one. We say why.

`.greptile/`, `.review-bot/`, `AGENTS.md`, `AGENT.md`, `CLAUDE.md` and `.agent/` are entry points for review bots and coding agents.
They point to the same docs people read, such as [docs/engineering/rules.md](docs/engineering/rules.md).

## Help

Ask questions in [GitHub Discussions](https://github.com/nexus-xyz/nexus/discussions).
