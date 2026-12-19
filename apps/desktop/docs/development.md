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
- `cargo clippy --locked -p nexus-desktop-gpui --all-targets`, once before you push.
- The tests of the modules you changed, once per batch of edits.
  For a change in `src/workspace/sidebar.rs`: `cargo nextest run --locked -p nexus-desktop-gpui -E 'test(/^workspace::sidebar::/)'`.
- `cargo run --locked --profile fast -p nexus-desktop-gpui` for the edit loop.
  For widget work, [hot reload](hot-reload.md) (`apps/desktop/scripts/ui-hot`) patches the running UI gallery on save.

Do not run the full test suite locally. CI runs it on every pull request.
Look at a failure outside your modules only when CI reports it.
A test filter shortens the run, not the compile: the whole crate still builds.
So batch your edits before you test.
Each variant (`check`, `clippy`, `test`, `--profile fast`) compiles the crate again.
Use `clippy` instead of `check`, and do not build the app only to see that it compiles.

Write a test that fails before a bug fix.
GPUI tests take a `TestAppContext` and run without a display.
Look at a UI change in the running app before you open the PR.
On Linux, run your build in a sandbox: [desktop-sandbox](../../../.agent/skills/desktop-sandbox/SKILL.md).
It never touches the person's app, mouse or keyboard, and it takes screenshots.
On a machine with no display, such as a Nexus cloud machine, run it on Xvfb (`--screen xvfb`).
The skill's "Screenshot a view on a machine with no display" section gives the steps.
If you could not, say so in the PR body.
