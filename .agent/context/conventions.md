# Conventions for the agent workspace

This page is for agents who add to `.agent/`.

## What goes where

- A rule, command, design note or guide that a person also needs goes in the docs (`docs/`, an app's `docs/`, a
  crate's `README.md`). Link it from here. Do not copy it here.
- Only agent procedures go here: skills, workflows, prompts and memory.
- No agent's own folder (`.claude/`, `.agents/`) holds content. Each holds links into this folder.

## Skills

- A skill is `skills/<name>/SKILL.md` with `name` and `description` frontmatter.
  The description says what the skill does and when to use it.
- Scripts go in `skills/<name>/scripts/` and long references in `skills/<name>/references/`.
- List each new skill in [`../README.md`](../README.md).

## Memory

- Write one file per learning after a task that taught something a later agent needs.
- Name it `YYYY-MM-DD-<slug>.md` under `memory/facts/` (how something works), `memory/lessons/` (a mistake and how to
  avoid it) or `memory/patterns/` (an approach to repeat).
- Put the learning first, then a `**Why:**` line and a `**How to apply:**` line.
- Add one line for it to [`../memory/INDEX.md`](../memory/INDEX.md).
- Update an entry that covers the same thing instead of adding a second one.
- This repository is public. Write nothing private: no secrets, customer data, internal links or text from private
  repositories.
