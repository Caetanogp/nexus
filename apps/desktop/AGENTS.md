# Agent entrypoint: desktop app

This file only points to the desktop app's docs. People and agents read the same docs.

1. [docs/code-guide.md](docs/code-guide.md): where code goes, state, render rules, GPUI traps. Read it before you
   change code in `apps/desktop`.
2. [docs/development.md](docs/development.md): the checks to run before you push.
3. [ARCHITECTURE.md](ARCHITECTURE.md) and [README.md](README.md): the app's shape, and how to install, run and package it.

## Changing the interface

Do not rebuild the whole app to see a UI change. Use this loop:

1. `cargo run -p nexus-desktop-gallery -- --story NAME` shows a widget alone, in each state, light or dark.
2. `--shots DIR` draws every story to PNG with no display. `--diff BEFORE AFTER` shows what changed.
3. Ctrl+Shift+I, or `NEXUS_INSPECTOR=1`, opens GPUI's inspector in a debug build.

The [gpui-ui-loop](../../.agent/skills/gpui-ui-loop/SKILL.md) skill explains each step and how to add a story.

The repository's [AGENTS.md](../../AGENTS.md) applies too.
