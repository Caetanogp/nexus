---
name: gpui-ui-loop
description: The fast loop for changing how Nexus Desktop's GPUI interface looks or moves. See a widget alone in each state (rest, hover, pressed, focused, disabled, loading, long text) in the `nexus-gallery` window, draw every story to PNG with no display, diff two runs pixel by pixel, and inspect any element with GPUI's inspector. Also holds GPUI's own traps and test advice, adapted from zed-industries/gpui. Use when you change a widget or view in crates/nexus-desktop-ui or apps/desktop, want a screenshot of a UI piece, need to check a visual change before and after, add a gallery story, debug a GPUI test (seeds, parking, timers), or the user says "gallery", "storybook", "shots", "inspector" or "show me the button states".
---

# GPUI UI loop

This skill is for agents and people who change the desktop app's interface.
It gives a web-like loop: change a widget, see it in every state, take screenshots, compare them.
Read [apps/desktop/docs/code-guide.md](../../../apps/desktop/docs/code-guide.md) first. Its rules win over this file.

## The loop

1. Find the widget's story: `cargo run -p nexus-desktop-gallery -- --list`.
   If it has none, add one (below).
2. Take "before" shots: `cargo run -p nexus-desktop-gallery -- --shots /tmp/before`.
   Add `--story NAME` (more than once if you like) to draw only some stories.
3. Change the code.
4. Take "after" shots into another folder, then compare:
   `cargo run -p nexus-desktop-gallery -- --diff /tmp/before /tmp/after`.
   It prints each changed file and writes the changed pixels in red to `/tmp/after/diff/`.
   It exits 1 when a pixel changed, so a script can check it.
5. Open the PNGs with your image tool and look at them. A diff count does not say the change is right.
6. When the person wants to try it by hand, open the window: `cargo run -p nexus-desktop-gallery -- --story NAME`.

Run heavy cargo commands through the build slots and env your setup gives you.
Shots need no display: they draw with wgpu's headless renderer (lavapipe on a Linux box with no GPU).
Each story gives `<story>.light.png` and `<story>.dark.png`, and `index.html` shows them all.

The gallery does not link the app, so it rebuilds and opens in seconds, not minutes.
Check the whole app only at the end, with the [desktop-sandbox](../desktop-sandbox/SKILL.md) skill.

## Add a story

A story is one function and one line in a list.

1. Write `fn my_widget(s: &mut Sheet, window: &mut Window, cx: &mut Context<Stage>)` in a file under
   `crates/nexus-desktop-gallery/src/stories/`. Put it next to stories of the same kind.
2. Add `Story { name: "my-widget", show: file::my_widget }` to `STORIES` in `stories/mod.rs`.
   The name is also the PNG's file name.

Inside the function:

- `s.palette()` is the theme's palette. Never write a raw colour.
- `s.states("label", |id| ...)` draws an element four times: at rest, hovered, pressed and focused.
  The shots point the mouse or the keyboard at each copy, so the states show side by side.
- `s.row("label", [cell("caption", element), ...])` draws your own cells, such as disabled, loading or long text.
  Add `.probe(Probe::Hover)` to a cell to show it hovered in shots.
- `s.block("label", element)` draws one wide piece, such as a card or a page of prose.
- `s.id("name")` gives an element id that changes on Replay, so one-shot animations play again.
- `s.keep("key", || cx.new(..))` keeps an entity or input state from one frame to the next.
  Never call `cx.new` straight in a story: a story is a render function.

`every_story_draws_in_both_themes` (in `stage.rs`) fails when a story panics or draws nothing.
Run `cargo test -p nexus-desktop-gallery` after you add one.

## Animation in shots

Shots draw each story after its one-shot motion has ended. They move GPUI's test clock 3 s forward.
`motion::presence`, `SpinningMark` and `Arrival` read the real clock, so their shots can differ by a frame.
In the window, Replay plays a story's motion again, and flips a toggle (open or closed) to its other side.
Animate only with `motion::` helpers and constants. Do not invent a duration or an easing.

## The inspector

GPUI's inspector shows the element under the mouse, its bounds, its style and the source line that made it.

- It is in debug builds only, never in a release build.
  For a `--profile fast` build with it, set `CARGO_PROFILE_FAST_DEBUG_ASSERTIONS=true`.
- Open it with Ctrl+Shift+I (Cmd+Alt+I on macOS), or start the app or gallery with `NEXUS_INSPECTOR=1`.
- In a sandbox, send `{"cmd":"inspector"}` to the debug driver, or run `nexus-sandbox inspector NAME`.
- While it is open, a click picks an element instead of pressing it. Toggle it off before you drive the app.

## Rules for UI code here

- Import GPUI through `gpui_kit` (`use gpui_kit::*;`, `gpui_kit::prelude::*`, `gpui_kit::component::..`).
  Never depend on `gpui` or `gpui-pre` directly. `vendor/` holds our patches to them.
- Take every colour from `palette`, and every size, radius and space from `tokens`.
- A floating box (menu, popover, modal, toast) takes `FloatingGround::floating_ground`, never `.bg(..)`.
  Shoot it on a light and a dark theme at least.
- Keep `render` free of `cx.new`, `cx.spawn`, `cx.observe` and heavy work. The code guide lists the render rules.

## GPUI traps

These come from GPUI's own agent notes. They apply to our widgets too.

- Anything that changes what a cached view paints, such as inherited opacity, belongs in its reuse key.
  It must be known in prepaint, where reuse is decided.
- A callback or task stored on an entity captures a `WeakEntity`, not an `Entity`.
  An `Entity` keeps the view alive after its window closes.
- Atlas and texture lookups can miss after eviction or device loss. Handle the `None`.
- Never update `App` or a window from an OS callback. Defer to the foreground executor.
- Run work on GPUI's executors, not on `std::thread`.
- Match GPUI enums exhaustively. `matches!`, `if let` and `_` hide a new variant that needs a decision.
- Prefer an enum to a `bool` parameter when a call reads as `foo(true, false)`.

## Tests

- Write `#[gpui_kit::test]` with a `&mut TestAppContext` argument for a test that needs windows, entities or time.
  GPUI's own `test` attribute is in its prelude, so name the macro in full.
- Write the regression test first, watch it fail, then fix the code.
  Drive the real event sequence (`simulate_click`, `simulate_keystrokes`), not the fixed function.
- A new test that passes has not shown it checks anything. Break the code by hand, watch the test fail, revert.
- Never sleep in a test and never assert a wall-clock time. Move the clock with `cx.executor().advance_clock(..)`.
  Wait with `cx.background_executor().timer(..)`. `run_until_parked` cannot see other timers, such as `smol::Timer`.
- Put a `#[cfg(test)]` module at the end of its file, or in a sibling `*_tests.rs` file.

When a GPUI test fails only sometimes:

- `SEED=N cargo test -p CRATE TEST` runs the seed that failed (the harness prints `failing seed: N`).
- `ITERATIONS=100` runs 100 seeds, to find a failing one.
- `PENDING_TRACES=1` prints where a pending task was spawned, when a test fails with "Parking forbidden".
  A dropped task, a missing `run_until_parked` or a missing `advance_clock` are the usual causes.
- Do not add `retries` to hide a flaky test.

## Source and licence

The "GPUI traps" and "Tests" sections adapt `AGENTS.md` and `.agents/skills/gpui-test/SKILL.md` from
[zed-industries/gpui](https://github.com/zed-industries/gpui) at commit `edf25d5cdbacf1faa3eaf9cd4923fc40fde7d798`.
Copyright 2022 - 2025 Zed Industries, Inc. They are used under the Apache License 2.0, in [LICENSE-APACHE](LICENSE-APACHE).
We changed the text: we cut the parts about GPUI's own repository and wrote it for this one.
