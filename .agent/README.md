# Agent workspace

This folder holds what only coding agents need to work in this repository, whichever agent they are.
Rules, commands and guides are not here. They are in the docs that people read too, and this folder points to them.
`AGENTS.md`, `AGENT.md` and `CLAUDE.md` at the root are entry points.
`.claude/skills` and `.agents/skills` are links to [`skills/`](skills/), so Claude Code and Codex find the same skills.

## Read first

1. [AGENTS.md](../AGENTS.md): the shared engineering rules, and the read order for this repository's docs.
2. [docs/engineering/rules.md](../docs/engineering/rules.md) and the guide of the part you change, such as
   [apps/desktop/docs/code-guide.md](../apps/desktop/docs/code-guide.md).
3. [memory/INDEX.md](memory/INDEX.md): what earlier agents learned here.
4. The skill or workflow that matches your task.

## Layout

| Path | What goes there |
| --- | --- |
| [`context/`](context/) | How to write in this folder |
| [`skills/`](skills/) | One folder per skill, in the portable `SKILL.md` format, with its scripts and references |
| [`workflows/`](workflows/) | Multi-step processes that combine skills and docs |
| [`prompts/`](prompts/) | Prompts to hand to another agent |
| [`memory/`](memory/) | Facts, lessons and patterns learned while working, listed in `INDEX.md` |

## Skills

- [desktop-odd-behavior](skills/desktop-odd-behavior/SKILL.md): turn an odd look or behavior in the desktop app into a
  design page and a change proposal.
- [desktop-sandbox](skills/desktop-sandbox/SKILL.md): run and screenshot a desktop build in a headless sandbox.
- [gpui-dev](skills/gpui-dev/SKILL.md): the dev build of the desktop app, `origin/main` plus an include list.
- [gpui-ui-loop](skills/gpui-ui-loop/SKILL.md): see a widget in each state in the gallery, take shots, diff them,
  and inspect elements. Holds GPUI's traps and test advice.
