# gpui-dev

This skill runs your everyday Nexus desktop app from a local dev build: `main` plus the changes you include.
It is for anyone who works on `apps/desktop/` and the crates it uses, and for their agents.
It runs on Linux and macOS (Apple silicon).
It needs `git`, `gh` (signed in), Python 3.11 or later, Rust 1.100 and the tools that
`apps/desktop/packaging/package.sh` uses.
On Linux, the first build also installs the Rust target `x86_64-unknown-linux-musl`, and zig with cargo-zigbuild in
`~/.local/state/gpui-dev/host-tools`, to build the Nexus host for servers and cloud machines.

## Set it up

```bash
.agent/skills/gpui-dev/scripts/gpui-dev install
gpui-dev include "search:author:@me"   # your open PRs, for example
```

Install adds `gpui-dev` to `~/.local/bin` and the launcher "Nexus (dev)". Turn on Settings > App > "Keep agents
running when Nexus quits" once.

In a fork, add this repository as the `upstream` remote before you install.
The builder then takes `main` and the PRs from it, as `gh` does.

If you installed gpui-dev from another checkout before, install removes that checkout's builder worktrees.
It also renames the old include list to `includes.toml.old`, because its PRs and branches name the other repository.

On macOS, the launcher is `~/Applications/Nexus (dev).app`.
It opens the newest build's `Nexus.app`, signed ad hoc.
To keep it in the Dock, drag the launcher there, not the running app: the running app's path changes with each build.
Quit the installed Nexus before you open Nexus (dev). Both have the same bundle id, so macOS brings the running one
forward.
On macOS's own `/usr/bin/python3` (3.9), install Homebrew's `python3` first.

Agents load the skill from this repository: Claude Code through `.claude/skills/` and Codex through `.agents/skills/`.
Both are links to `.agent/skills/`. No other link is needed.

## Use it

- An agent runs `gpui-dev include .` in its worktree, then `gpui-dev wait`. No push is needed.
- Many agents can include at once. One builder runs at a time, and each build takes every waiting request.
- When a build is ready, a desktop notification says so. Quit and reopen Nexus (dev).
- A build that changes only the UI keeps your agents running across the reopen.
- `gpui-dev status` lists the includes and their states, and `gpui-dev rollback` goes back one build.

`SKILL.md` has the details: include kinds, conflicts, broken builds and the service stamp.

## Where things are

- `~/.local/state/gpui-dev/`: the include list (`includes.toml`), the builder's worktree (`checkout/`), the last
  result (`last.json`), the logs, and the host builds (`host/`) and their tools (`host-tools/`).
- `~/.local/share/nexus-desktop-gpui-dev/`: the builds (`builds/<n>/`, each with `DEV-BUILD.json`, and on macOS
  `Nexus.app`) and `current`.
- `scripts/`: the command (`gpui-dev`) and its modules. Test them with
  `python3 -I -m unittest discover -s .agent/skills/gpui-dev/scripts`.
