# Desktop app development

This page is for people and coding agents who build and test `apps/desktop`.
Read the [code guide](code-guide.md) before you change code.

## Check your work

Run `python3 apps/desktop/scripts/architecture_check.py` before you push. It takes about a second.
When a count grows, it prints what is new and where it should go. The `architecture` CI job runs the same check.
If the growth is needed, raise the baseline in your PR (`--update`) and say why in the PR body.

Run these from the repository root.
Set `CARGO_PROFILE_DEV_DEBUG=0` to keep debug info off. It fills disks fast.

- `cargo fmt --check`
- `cargo clippy --locked -p nexus-desktop-gpui --all-targets`
- `cargo nextest run --locked -p nexus-desktop-gpui`
- `cargo run --locked --profile fast -p nexus-desktop-gpui` for the edit loop.

Write a test that fails before a bug fix.
GPUI tests take a `TestAppContext` and run without a display.
Look at a UI change in the running app before you open the PR.
On Linux, run your build in a sandbox: [desktop-sandbox](../../../.claude/skills/desktop-sandbox/SKILL.md).
It never touches the person's app, mouse or keyboard, and it takes screenshots.
If you could not, say so in the PR body.
