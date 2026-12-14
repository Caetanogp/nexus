---
name: gpui-dev
description: The dev build of the Nexus GPUI desktop app (Linux and macOS). One local build of origin/main plus an include list (PRs, local branches from any worktree, GitHub searches, uncommitted work), merged and built by one queued builder and opened from the "Nexus (dev)" launcher. Many agents add their work in parallel with `gpui-dev include .`; quitting and reopening the app picks up the newest green build, and a build that changes only the UI keeps the background service and its agents running. Use when the user says "put this in my app", "include my change", "add PR #N to the dev build", "dev build", "rebuild my app", "what is in my app", or runs /gpui-dev [include|exclude|build|wait|status|rollback|resolve|install] [args].
---

# GPUI dev build

The person's everyday app is the **dev build**: `origin/main` plus an **include list**. The `gpui-dev` script owns
the list, a queued builder and the install. Run it as `gpui-dev` once installed, else as
`.agent/skills/gpui-dev/scripts/gpui-dev`.

## Install once

From a checkout of this repository: `gpui-dev install`. It records the checkout and its remote (`upstream` in a fork,
else `origin`), puts `gpui-dev` in `~/.local/bin`, and adds the launcher "Nexus (dev)". The launcher opens `~/.local/share/nexus-desktop-gpui-dev/current`, so a pin on the
taskbar survives every build. The dev app shares the official app's data and sign-in. Only one of the two runs at a
time: a second launch brings the first forward.

- Linux: the launcher is a desktop entry, and the dev app has its own icon and window identity.
- macOS: the launcher is `~/Applications/Nexus (dev).app`. It opens the build's `Nexus.app`, which has the official
  app's bundle id. Tell the person to pin the launcher in the Dock, not the running app.

When install says so, ask the person to turn on Settings > App > "Keep agents running when Nexus quits". Never edit
the app's settings (`~/.config`, or `~/Library/Application Support` on macOS) yourself.

## Put a change in the app

From the worktree that holds the change:

```sh
gpui-dev include .          # this worktree's branch: commit first
gpui-dev include . --wip    # or a snapshot of its uncommitted tracked changes (stage new files first)
gpui-dev wait               # waits for the build; exit 0 = in, 2 = your include was skipped, 1 = the build failed
```

Other refs: `pr:23250` (or `23250`), `pr:23250@<sha>` (pinned), `branch:<name>`, `search:<GitHub query>` (for
example `search:author:@me label:desktop`, run again on each build). `gpui-dev exclude <ref>` removes one;
`exclude .` removes this worktree's branch and its snapshot.

`include` and `exclude` ask for a build and print a ticket. One builder runs at a time. A request during a build
waits, and the next build takes every waiting request. `wait <ticket>` reports on your includes.

Then tell the person what `wait` printed: "UI only: quit and reopen Nexus (dev)", or "the service's code changed".
Never quit, restart or send input to the app or its service. The person reopens it.

## Read a result

`gpui-dev status` shows the installed build, the queue and each include's state:

- `in`: merged and built.
- `in main`: already on main. An explicit include leaves the list by itself.
- `not relevant`: changes nothing the app builds from, so it was not merged.
- `conflict`: did not merge. The reason says with what:
  - with main: merge `origin/main` into your branch, then `gpui-dev include .` again;
  - with another include: run `gpui-dev resolve <ref>`. It merges the includes in a scratch worktree and stops at
    the conflict. Fix the files, `git add` them, and run `git -c rerere.enabled=true commit --no-edit` there. Every
    later build reuses that fix. Then `gpui-dev build`.
- `broken`: the build failed with it, and passed without it. Fix your branch, then include it again.
- `skipped`: closed PR, or a ref that does not exist.

A failed build installs nothing: the launcher keeps the last green build. Logs: `~/.local/state/gpui-dev/logs/`.
`gpui-dev rollback` points the launcher at the build before.

## The background service

With "Keep agents running" on, the window and the background service are separate processes. The window replaces
the service when their versions differ, once the service is idle. Each build stamps the version with a hash of the
service's own code (`service-paths.txt`). So a build that changes only the UI keeps the running service and its
agents, and a build that changes the service replaces it once idle.

- When you add code that runs in the service process, add its crate or file to `service-paths.txt` in the same PR.
- `gpui-dev build --new-service` stamps a new version, for a service change the list missed.

## Rules

- Never push, comment on or change a PR. The builder only reads them.
- Never touch the builder's worktree (`~/.local/state/gpui-dev/checkout`) or the install folders by hand.
- Never quit or restart the app or the service, and never send keyboard or mouse input to the desktop.
- Never write the real `~/.config` or `~/Library/Application Support`.
