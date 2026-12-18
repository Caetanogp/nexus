# Architecture

This file is a map of the repository for a new contributor.
It says what each part does, how the parts talk and where to look first.
It stays short on purpose. Follow its links for detail.
The desktop app has its own architecture file: [apps/desktop/ARCHITECTURE.md](apps/desktop/ARCHITECTURE.md).
For where code goes and how to test it, read [docs/guides/contributing.md](docs/guides/contributing.md).

## What this repository ships

- The desktop app for macOS, Linux and Windows (`apps/desktop`, the crate `nexus-desktop-gpui`).
- The `nexus` command line (`apps/cli`, the crate `nexus-cli`).
- The desktop app's interface in a browser (`apps/web`, the crate `nexus-web-gpui`), GPUI built to WebAssembly. An early
  version: chats only, signed in through nexus.inc. Its [README](apps/web/README.md) describes it.
- The phone app for iPhone and Android (`apps/mobile`), an Expo app.
- `nexus-host`, the headless host that runs Code sessions on a server (`crates/nexus-host`).
- `@nexus/kit`, the TypeScript Gateway client that the phone app uses (`packages/kit`).

Every client talks to Nexus Gateway. Gateway is not in this repository.
The Gateway serves its [HTTP contract](https://api.nexus.inc/v1/openapi.json).

## How the pieces talk

```mermaid
flowchart LR
  desktop["desktop app<br/>apps/desktop"] --> client["nexus-client"]
  cli["nexus CLI<br/>apps/cli"] --> client
  client --> gateway[("Nexus Gateway")]
  desktop --> workbench["nexus-workbench"]
  workbench --> agents["agent processes<br/>Claude Code, Codex"]
  desktop --> remote["nexus-remote"]
  remote -- "SSH tunnel or Gateway relay" --> host["nexus-host<br/>on a server"]
  host --> workbench2["nexus-workbench"]
  desktop -- "--nexus-web-host" --> web["CEF web host process"]
  phone["phone app<br/>apps/mobile"] --> kit["@nexus/kit<br/>packages/kit"]
  kit --> gateway
```

- **Desktop to Gateway.** Views call a `Backend` (`crates/nexus-desktop-gateway/src/backend.rs`).
  `crates/nexus-desktop-gateway/src/lib.rs` runs each call through `nexus-client` on its own tokio runtime.
  The answer comes back to the UI as an event on a channel, because GPUI runs its own executor.
- **Code sessions on this computer.** `crates/nexus-desktop-sessions/src/code_run.rs` runs agents through `nexus-workbench`.
  Only one process owns the session store at a time, through a lock file.
  The others read the store.
- **Code sessions on a server.** `nexus-remote` installs `nexus-host` over SSH and talks to it over a WebSocket.
  The host runs the same `nexus-workbench` with no window (`crates/nexus-host/src/lib.rs`).
  A cloud machine's host is reached through Gateway instead (`crates/nexus-remote/src/relay.rs`).
  Gateway makes a machine for a session's start; `nexus-cloud` wakes and sleeps it.
- **[Secrets for coding agents](docs/guides/secrets.md).** Desktop collects consent for one run.
  The local runner or remote `nexus-host` owns the file and its timer through `nexus-workbench`.
  File permissions alone cannot isolate processes that share an operating system account.
  Reconnecting Desktop preserves a running service's grants. Restarting the agent creates a new run outside the original consent.
  The agent must ask again.
- **Web pages.** The desktop app draws pages with CEF in a separate process.
  That process is the same binary, started with `--nexus-web-host` (`apps/desktop/src/web/protocol.rs`).
  Commands and events cross as JSON lines, and frames cross through shared memory.
  A page crash does not stop the app.
- **The CLI.** `nexus-cli` uses `nexus-client`, with its blocking client.
  It discovers product commands from Gateway at run time (`apps/cli/src/lib.rs`).
- **The phone app.** Every Gateway call goes through `@nexus/kit`.
  The kit is not an npm dependency: `apps/mobile/tsconfig.json` maps the import.

## Map of the repository

### Top-level folders

| Folder | What it holds |
| --- | --- |
| `apps/desktop` | The desktop app, drawn with GPUI. Read its [README](apps/desktop/README.md), [code guide](apps/desktop/docs/code-guide.md) and [ARCHITECTURE.md](apps/desktop/ARCHITECTURE.md). |
| `apps/cli` | The `nexus` command line, one Rust binary. |
| `apps/web` | The desktop app's interface in a browser, GPUI built to WebAssembly. Read its [README](apps/web/README.md). |
| `apps/mobile` | The phone app (Expo, React Native). Its [README](apps/mobile/README.md) describes it. |
| `crates` | The shared Rust crates. The next section lists them. |
| `packages/kit` | `@nexus/kit`: the typed Gateway client and shared types in TypeScript. |
| `plugins` | A plugin template and an example plugin. A plugin is one MCP server with a manifest. |
| `docs` | The OpenAPI contract, the plugin docs and the guides. |
| `vendor` | Patched copies of GPUI crates and `global-hotkey`. [vendor/README.md](vendor/README.md) lists every change. |
| `build` | `build/version.rs`, the version string that build scripts share. |
| `.github` | CI workflows, the leak gate and the issue and pull request templates. |

### Rust crates

The root `Cargo.toml` is one workspace: `apps/desktop`, `apps/cli`, `apps/web` and `crates/*`.
Each line names the crate's job and the workspace crates it depends on.

| Crate | Job | Depends on |
| --- | --- | --- |
| `nexus-agents` | The coding agents Nexus launches, as one closed `Agent` enum. No I/O. | none |
| `nexus-providers` | How an agent's session is reached and paid: plain values, no I/O. | `nexus-agents` |
| `nexus-agent-memory` | Local coding-agent memory, shared by the desktop app and the CLI. | none |
| `nexus-local-agents` | Which agents this machine has installed, their versions and their sign-ins. | `nexus-agents`, `nexus-providers`, `nexus-agent-memory` |
| `nexus-client` | The Gateway client: HTTP (async and blocking), device sign-in, the config file, streaming chat. | `nexus-agents`, `nexus-providers`, `nexus-local-agents` |
| `nexus-workbench` | Runs Claude Code and Codex sessions as child processes and keeps their event logs. | `nexus-client`, `nexus-agents`, `nexus-providers`, `nexus-local-agents`, `nexus-agent-memory` |
| `nexus-desktop-updates` | The updater: reads a channel's feed and checks signatures. | none |
| `nexus-remote` | The desktop side of a remote machine: installs and reaches `nexus-host` over SSH. | `nexus-workbench`, `nexus-desktop-updates` |
| `nexus-desktop-core` | Desktop settings, managed policy, keychain secrets and the device key. No UI toolkit. | `nexus-client`, `nexus-workbench`, `nexus-remote`, `nexus-providers`, `nexus-local-agents` |
| `nexus-host` | The headless workbench for a server. Also a binary. | `nexus-workbench`, `nexus-client`, `nexus-remote`, `nexus-desktop-core`, `nexus-agent-memory` |
| `nexus-cloud` | Cloud machines: a provider client and the link that reaches a machine's host. | `nexus-client`, `nexus-workbench`, `nexus-remote`, `nexus-desktop-core` |
| `nexus-pull-requests` | Pull requests through `gh` and `glab`, and the watch that reports changes. | `nexus-workbench`, `nexus-remote`, `nexus-desktop-core` |
| `nexus-desktop-mcp` | The MCP servers that each Code session's agent gets, and outside access. | `nexus-workbench`, `nexus-remote`, `nexus-desktop-core`, `nexus-pull-requests`, `nexus-agent-memory` |
| `nexus-browser` | The session browser's rules: allowed addresses, dev-server checks, cookie import. | `nexus-client` |
| `nexus-desktop-record` | Screen recordings for agents (macOS). | none |
| `nexus-desktop-gpui` (`apps/desktop`) | The desktop app. | almost every crate above |
| `nexus-cli` (`apps/cli`) | The `nexus` binary. | `nexus-client`, `nexus-workbench`, `nexus-agent-memory` |

To print the current graph, run `cargo metadata --no-deps --format-version 1` and read each package's `dependencies`.

## Invariants

These rules hold today. Each one names where it is enforced or written.

- **A Gateway path is named once, in `nexus-client`.** Its modules hold each `/v1/` path as a constant or a function.
  An example is `crates/nexus-client/src/notifications.rs`.
  The desktop ratchet counts `"/v1/` literals in the app and blocks growth.
- **The desktop app reads `NEXUS_*` settings in one file**, `crates/nexus-desktop-services/src/config.rs`.
  The ratchet counts reads elsewhere and blocks growth.
- **The desktop architecture counts only go down.** `apps/desktop/scripts/architecture_check.py` compares them with `architecture_baseline.json`.
  CI runs it in `.github/workflows/architecture.yml`.
- **Shared crates start processes through `nexus_workbench::process`.** `crates/clippy.toml` forbids `Command::new`, so no console window opens on Windows.
- **`nexus-client` prints nothing.** Callers decide what a person sees (`crates/nexus-client/src/lib.rs`).
- **`nexus-agents` and `nexus-providers` do no I/O.** Their `lib.rs` docs say so.
- **One process owns the Code session store.** It holds the store's lock (`crates/nexus-desktop-sessions/src/code_run.rs`).
- **Dependencies are pinned to exact versions** (`=x.y.z`) in the root `Cargo.toml`. Builds use `--locked`.
- **GPUI patches stay in `vendor/`.** `[patch.crates-io]` in the root `Cargo.toml` points at them.
  Each change carries a comment that starts with "Nexus".
- **No secrets or internal references in the tree.** `.github/workflows/leak-gate.yml` scans every pull request.

## Where tests live

- Rust unit tests sit next to the code: an inline `mod tests`, a sibling `*_tests.rs` or a `tests.rs`.
- Crate integration tests sit in `crates/<crate>/tests/`, such as `crates/nexus-client/tests/`.
- The CLI's integration tests are one binary, `apps/cli/tests/it.rs`. A new test file needs a `mod` line there.
- Stand-in agents for tests are binaries in `crates/nexus-workbench/src/bin/`, such as `fake-claude.rs`.
- Desktop UI tests use GPUI's `TestAppContext` and need no display. An example is `apps/desktop/src/pages/ui_tests.rs`.
- TypeScript tests are `*.test.ts` files beside the source in `packages/kit/src` and `apps/mobile`. `vitest.config.ts` at the root runs them.
- Plugin tests are in each plugin's `test/` folder. No CI workflow runs them.

## CI and releases

Pull request checks, one workflow each:

| Workflow | Checks |
| --- | --- |
| `.github/workflows/crates.yml` | The shared crates: format, clippy, tests, cargo-deny. |
| `.github/workflows/desktop.yml` | The desktop app on Linux, macOS and Windows: clippy and tests. |
| `.github/workflows/cli.yml` | The CLI: clippy and tests. |
| `.github/workflows/mobile.yml` | The kit and the phone app: typecheck, vitest, an Android debug build. |
| `.github/workflows/architecture.yml` | The desktop architecture ratchet. |
| `.github/workflows/leak-gate.yml` | Secrets and internal references. |

Releases start from a run by hand on `main` or from pushes to `main`. Each workflow's header comment explains its process.

| What | Trigger | Workflow |
| --- | --- | --- |
| Desktop app and `nexus-host` | a run by hand on `main`, which makes the `v*` tag for beta and stable | `.github/workflows/release.yml` |
| `nexus` CLI | a run by hand on `main`, which makes the `cli-v*` tag | `.github/workflows/cli-release.yml` |
| Phone app | a run by hand on `main`, which makes the `mobile-v*` tag | `.github/workflows/mobile-release.yml` |
| `@nexus/kit` tarball | a push to `main` that changes `packages/kit` | `.github/workflows/kit-release.yml` |

The version of the Rust binaries comes from the `VERSION` file and the git sha (`build/version.rs`).
