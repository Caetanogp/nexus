# Contributor guide

This guide is for people who change code in this repository.
It says where code goes, how state moves in the desktop app, how to test each part and how to debug.
Read [ARCHITECTURE.md](../../ARCHITECTURE.md) first for the map.
[CONTRIBUTING.md](../../CONTRIBUTING.md) covers setup, the pull request process and the sign-off.

## Where code goes

### A desktop view

Give each feature its own view and its own state. Never add a field to `Workspace`.
The architecture check fails when `Workspace` grows.

- **A settings or account page.** Add a file in `apps/desktop/src/pages/`, a `PageId` variant and a `mod` line in `apps/desktop/src/pages/mod.rs`.
  A page reads Gateway through its context, so it touches no shared file. Copy a small page, such as `apps/desktop/src/pages/audit.rs`.
- **A side pane tool.** Add it in `crates/nexus-desktop-side/src/`, next to the browser, terminals, files and changes.
- **Feature state.** Follow "My feature needs state" in the [desktop code guide](../../apps/desktop/docs/code-guide.md#my-feature-needs-state).
  State that changes often becomes its own `Entity` with typed events. `NoticeHost` (`apps/desktop/src/workspace/notice_host.rs`) is the example.
- **Logic with no UI.** Sorting, labels, parsing and defaults go in a plain function with unit tests, not in `render`.
- **A widget or a token.** Put it in `apps/desktop/src/ui/`. That folder never calls Gateway.
- **A new `NEXUS_*` setting.** Add an accessor in `crates/nexus-desktop-services/src/config.rs` and call it.

### A CLI command

- A built-in command gets a module in `apps/cli/src/` and a match arm in `apps/cli/src/cli.rs`.
- Product commands (`nexus <product> <verb>`) come from Gateway's module manifests at run time. They need no CLI code.
- The Rust CLI matches the TypeScript CLI's output, exit codes and errors (`apps/cli/src/lib.rs`). Keep that behavior.
- Add its tests as a file in `apps/cli/tests/` and add a `mod` line in `apps/cli/tests/it.rs`.

### A Gateway call

- Name the path once in `crates/nexus-client/src/`, in the module for its area.
  `crates/nexus-client/src/notifications.rs` shows the pattern: a constant or a function per route.
- Test the path in a sibling `*_tests.rs`, as `crates/nexus-client/src/notifications_tests.rs` does.
- In the desktop app, call it through `crates/nexus-desktop-gateway/src/lib.rs` and the `Backend` trait, or from a page's context.
  Never write a `"/v1/` literal in the app.
- Check the route in the [Gateway's HTTP contract](https://api.nexus.inc/v1/openapi.json) first.

### A kit change

- Edit `packages/kit/src/` and add a `*.test.ts` beside the file you change.
- Export new public code from `packages/kit/src/index.ts`, or add a subpath to `exports` in `packages/kit/package.json`.
- The phone app imports the kit from source, so a kit change reaches it at once.
- After the merge, `.github/workflows/kit-release.yml` publishes `kit-<commit sha>` for other repositories.
  "The kit as a dependency" in the [README](../../README.md#the-kit-as-a-dependency) says how to bump a pin.

### A plugin

- Copy `plugins/template` and follow its [README](../../plugins/template/README.md).
- `plugins/examples/hello-nexus` is a working example.
- The manifest rules are in [docs/plugins/manifest.md](../plugins/manifest.md). Publishing is in [docs/plugins/publishing.md](../plugins/publishing.md).

## How state moves in the desktop app

1. A view calls a method on the `Backend` (`crates/nexus-desktop-gateway/src/backend.rs`). The call returns at once.
2. `crates/nexus-desktop-gateway/src/lib.rs` runs the request through `nexus-client` on its own tokio runtime.
3. The answer comes back as a `gateway::Event` on a channel. GPUI runs its own executor, so the two meet only there.
4. The owner of that state updates it and notifies the smallest view that changed.

Code sessions follow the same shape.
`crates/nexus-desktop-sessions/src/code_run.rs` drives `nexus-workbench`, and its reports come back as `CodeEvent`s on a channel.
Tests can put a fake behind `Backend`, so a view's test needs no network.

The rules: one state has one owner, one-of-many state is an enum, and scoped state resets by replacing its owner.
[apps/desktop/ARCHITECTURE.md](../../apps/desktop/ARCHITECTURE.md) explains them and the target layers.

## Rules that keep frames cheap

GPUI draws every frame on one thread. Work in `render` freezes the window.
The full list is "Render rules" in the [desktop code guide](../../apps/desktop/docs/code-guide.md#render-rules). In short:

- `render` only builds elements. It never spawns, fetches, parses or syncs state.
- Compute when data changes, keep the result and read it in `render`.
- Use `uniform_list` or `list` for a list that can pass about 50 rows.
- Give fast-changing state, such as a streamed answer or a timer, its own small view.
- Cap a looping animation at 30 fps. The `motion::` helpers do this, and `crates/nexus-desktop-ui/src/motion/loops_capped.rs` tests it.
- Nothing moves while the app is idle. Poll only while the result is on screen.

`apps/desktop/scripts/architecture_check.py` blocks growth of the counts that cause these problems.
Run it before you push:

```sh
python3 apps/desktop/scripts/architecture_check.py
```

If a count must grow, raise the baseline with `--update` and say why in the pull request.

## Run and write tests

Run the commands from the repository root.
Set `CARGO_PROFILE_DEV_DEBUG=0` to keep debug info off. It fills disks fast.
If many tests fail with "too many open files", raise the limit first: `ulimit -n 65536`.

Locally, run only the tests of the modules you changed: add the module path as a filter.
For example, `cargo test --locked -p nexus-desktop-gpui workspace::sidebar::`.
CI runs the full suites in the table on every pull request. Do not run them locally.
Look at a failure outside your change only when CI reports it.

| Part | Full suite (CI) | CI workflow |
| --- | --- | --- |
| One shared crate | `cargo test --locked -p nexus-agents` | `crates.yml` |
| All shared crates | `cargo test --locked --workspace --exclude nexus-desktop-gpui --exclude nexus-cli` | `crates.yml` |
| Desktop app | `cargo test --locked -p nexus-desktop-gpui` | `desktop.yml` |
| CLI | `cargo test --locked -p nexus-cli --no-default-features` | `cli.yml` |
| Kit and phone app | `npm ci`, then `npm test` | `mobile.yml` |
| Architecture check | `python3 apps/desktop/scripts/architecture_check.py` | `architecture.yml` |

CI runs the Rust tests with `cargo nextest run`. Either runner works locally.

How to write each kind of test:

- **Rust rules.** A unit test in an inline `mod tests` or a sibling `*_tests.rs`.
- **Desktop views.** A GPUI test takes a `TestAppContext` and runs with no display.
  `apps/desktop/src/pages/ui_tests.rs` shows the pattern. Use GPUI timers, not `smol::Timer`.
- **Agent sessions.** Use the stand-in agents in `crates/nexus-workbench/src/bin/`, such as `fake-claude.rs`, instead of a real agent.
- **CLI commands.** Run the binary against a local stand-in for Gateway, as `apps/cli/tests/no_account.rs` does.
- **Kit and phone app.** Vitest. The root `vitest.config.ts` turns `expo` and `react-native` imports into empty modules.

Every fix lands with a test that fails before the change.

## Debug

| Variable | Effect | Where it is read |
| --- | --- | --- |
| `NEXUS_LOG` | The desktop log level, such as `debug` or `warn,nexus_desktop_gpui=debug`. Logs go to stderr. Unset, the app reads `RUST_LOG`. | `crates/nexus-desktop-services/src/logging.rs` |
| `NEXUS_UI_WATCHDOG=1` | Logs UI-thread stalls to `ui-stalls.log` in the app's data folder. Debug builds do it always. | `crates/nexus-desktop-services/src/watchdog.rs` |
| `NEXUS_URL` | The Gateway to use. The desktop app reads it at launch. The CLI uses it when no config file is saved. | `crates/nexus-desktop-services/src/config.rs`, `crates/nexus-client/src/config.rs` |
| `NEXUS_CONFIG` | Another path for the config file of `nexus-client`. The default is `~/.nexus/factory/config.json`. | `crates/nexus-client/src/config.rs` |
| `CEF_PATH` | Where the build downloads CEF. The default is `target/cef`. Set `$HOME/.cache/nexus-cef` to share one copy. | `.cargo/config.toml`, `apps/desktop/build.rs` |
| `NEXUS_BUILD_SHA` | The sha in the version string. Set `local` to stop a rebuild on each commit. | `build/version.rs` |
| `NEXUS_WEB_TRACE=1` | Frame traces from the web host process. | `crates/nexus-desktop-services/src/config.rs` |

Point the app at a local Gateway like this:

```sh
NEXUS_URL=http://localhost:8080 NEXUS_LOG=debug cargo run --locked --profile fast -p nexus-desktop-gpui
```

A page that does not open on Linux often means CEF is missing. The build prints a warning when it finds no `libcef` under `CEF_PATH`.
On macOS, a plain `cargo run` has no app bundle, so web views do not start. [apps/desktop/README.md](../../apps/desktop/README.md) says how to package one.
