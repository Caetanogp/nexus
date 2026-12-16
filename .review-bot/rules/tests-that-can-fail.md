---
title: Tests that a defect can fail
severity: minor
paths: ["**/*.rs"]
---

Flag a new or changed test that no real defect can make fail.
This rule is advisory. Grade findings minor or nit. Never block a merge on this rule.
Name the test and say what it restates, or which defect it misses.
See [the Tests rules](../../docs/engineering/rules.md#tests).

## What to flag

- An assertion that a constant equals its own literal value.
- An assertion that `Default::default()` or a constructor equals the same literal fields.
- A test that only checks a `match` or label table returns the strings it lists.
- A round-trip test of a struct whose serializer is derived with no custom attributes.
- A test that reads a source file and checks its text.
- Cases of one test that take the same branch with other values.
- A test the diff made meaningless but kept.

## Exceptions

- A value checked against another source it mirrors, such as an OpenAPI contract, a SQL schema or a script.
- A serializer with custom attributes, renames, defaults or a compatibility shim for old data.
- A regression test that names the bug or issue it guards.
- A test of a text the person reads where a wrong word is a defect, such as a refusal message.
