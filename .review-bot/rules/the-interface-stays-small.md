---
title: The interface stays small
severity: major
paths: ["apps/desktop/src/**/*.rs", "crates/nexus-desktop-*/src/**/*.rs"]
---

Use this rule to review desktop changes that add something the person sees.
The person reaches detail through the agent, not through more interface.
See [the interface rules](../../docs/engineering/rules.md#the-interface-stays-small).

## What to flag

- A new strip, banner, badge, counter, chip, toast or button, when the PR body does not say why the person needs it often.
  Ask why asking the agent is not enough.
- A new status line or notice for work that runs as expected.
  Ask for it to show only on failure or when the person must act.
- A control or list that repeats one a click away, such as subsessions over the composer when the sidebar lists them.
- A new control with no MCP tool or app action that does the same for the agent.
  Name the tool the agent needs.

## Exceptions

- An error, a question that blocks work, or a cost the person pays.
- A change that removes or merges elements.
- A fix to an element that already exists, with no new element.
