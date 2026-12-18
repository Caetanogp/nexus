---
title: Show a tooltip only where it helps
severity: minor
paths: ["apps/desktop/src/**/*.rs", "crates/nexus-desktop-*/src/**/*.rs"]
---

Use this rule to review desktop changes that add or change a tooltip.
The app shows a tooltip for four kinds only, through `crates/nexus-desktop-ui/src/tooltip.rs`.
A tooltip that repeats a visible label is noise, and it hides the controls next to it.
The code guide explains the kinds and the timing (`apps/desktop/docs/code-guide.md`, "Tooltips").

## What to flag

- A raw `.tooltip(..)`, `hoverable_tooltip(..)` or `Tooltip::new(..)` attached outside `tooltip.rs`.
  Use `Tip::tip_icon`, `tip_disabled`, `tip_status`, `tooltip::truncated` or `ButtonTip` instead.
- A tooltip on a control with a visible text label. A keyboard shortcut alone does not justify it.
- A tooltip on an icon that everyone reads, such as close ×, or the send arrow beside a text box.
- A `tip_disabled` that shows while the control is enabled, or that does not say why the control is disabled.
- A `tooltip::truncated` on text that never gets cut. Remove the tooltip instead.
- A removed tooltip on a control with no visible text and no `aria_label` or `accessibility_label`.
- A new tooltip delay or grace period. Use `motion::TOOLTIP_DELAY` and `motion::TOOLTIP_HANDOFF`.

## Exceptions

- The content builders `shortcut_label::tooltip` and `key_bindings::tooltip`.
  They build what a tooltip shows, and the helper attaches it.
- Tests.
