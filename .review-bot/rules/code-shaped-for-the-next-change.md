---
title: Keep each change in one place
severity: minor
paths: ["**/*.rs"]
---

Flag extra sites that a future Rust edit must update without help from the compiler or a test.
This rule is advisory. Grade findings minor or nit. Never block a merge on this rule.
Name the future edit and the extra site it must reach.

## What to flag

- Reading a mode or feature flag outside its owning constructor.
  Read it once and pass the resulting state to callers.
- A sentinel value, boolean or group of optional fields that encodes a named state or permits invalid combinations.
  Define an enum and give each variant the fields it needs.
- A required argument or field that a mode fills with a dummy value.
  Put that value in the variant that uses it.
- A remote client in shared state that also serves modes without that client.
  Get the client through the state that owns it.
- Duplicated endpoint paths, refusal messages, admission checks or allow-lists.
  Put the shared rule in one function.
- A mirrored set of Rust values with no derivation, equality test or reference in the domain guide.
  Check SQL constraints, OpenAPI enums, lists and scripts.
  Cite the Rust source and the mirror.
- New behavior in a large, frequently edited file when a separate module can own it.
  Examples include [the workbench root](../../crates/nexus-workbench/src/lib.rs),
  [the Desktop launcher](../../crates/nexus-desktop-sessions/src/code_run.rs) and
  [the workspace root](../../apps/desktop/src/workspace/mod.rs).

## Exceptions

- One value with no plausible alternative.
- Parsing at a request, response, config or storage boundary.
- Tests and code the diff only reads or moves.
- A bug fix that changes a few lines in a large, frequently edited file.
- Agent-specific branches and repeated agent facts or lists.
  Apply the [agent branching rule](agent-branching-stays-home.md).
