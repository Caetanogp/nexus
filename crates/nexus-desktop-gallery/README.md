# nexus-gallery

`nexus-gallery` shows each piece of `nexus-desktop-ui` alone, in its states, in light and dark.
It is for people and agents who change how the desktop app looks or moves.
It links the UI crate, not the app, so a one-line widget change rebuilds and opens much faster.

## Run it

```sh
cargo run -p nexus-desktop-gallery                       # the window, at the first story
cargo run -p nexus-desktop-gallery -- --story menu --dark
cargo run -p nexus-desktop-gallery -- --list             # the story names
```

The window lists the stories on the left.
Light/Dark switches the theme. Replay plays the story's animations again.
Point at a piece to see it hovered. Ctrl+Shift+I opens GPUI's inspector (Cmd+Alt+I on macOS).

## Shots

```sh
cargo run -p nexus-desktop-gallery -- --shots /tmp/before
# change the code
cargo run -p nexus-desktop-gallery -- --shots /tmp/after
cargo run -p nexus-desktop-gallery -- --diff /tmp/before /tmp/after
```

`--shots DIR` draws each story to `DIR/<story>.light.png` and `DIR/<story>.dark.png`, and writes `DIR/index.html`.
It needs no display. It draws with wgpu's headless renderer, or Metal on macOS.
On Linux it still loads `libxkbcommon-x11`, as the app does.
Add `--story NAME`, more than once if you like, to draw only some stories.

The shots show the hover, pressed and focused states side by side.
For each of these cells, the runner points the mouse or the keyboard at it, draws, and pastes that cell into the sheet.
Animations run on GPUI's test clock, which the runner moves 3 s forward, so a shot shows each motion's end.
`motion::presence`, `SpinningMark` and `Arrival` read the real clock, so their shots can differ by a frame.

`--diff BEFORE AFTER` compares the PNGs with the same names.
It prints each changed or new file, and writes the changed pixels in red over a faded copy to `AFTER/diff/` (or `--out DIR`).
It ignores a difference of 2 or less per channel. It exits 1 when something changed.

## Add a story

A story is one function and one line.

1. Write the function in a file under `src/stories/`, next to stories of the same kind:

   ```rust
   pub fn answer_buttons(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
       let p = s.palette();
       s.states("answer_button", |id| answer_button(id, "Approve", true, true, p).into_any_element());
       s.row("disabled", [cell("off", answer_button("off", "Approve", true, false, p))]);
   }
   ```

2. Add `Story { name: "answer-buttons", show: file::answer_buttons }` to `STORIES` in `src/stories/mod.rs`.
   The name is also the PNG's file name.

What a `Sheet` gives you:

- `s.palette()`: the theme's palette.
- `s.states(label, |id| ..)`: the element at rest, hovered, pressed and focused.
- `s.row(label, [cell(caption, element), ..])`: your own cells. `.probe(Probe::Hover)` shows a cell hovered in shots.
- `s.block(label, element)`: one wide piece, such as a card or a page of text.
- `s.id(name)`: an element id that changes on Replay, so one-shot animations play again.
- `s.replay()`: how many times Replay was pressed. A toggle story shows one side on even counts.
- `s.keep(key, || ..)`: an entity or input state kept from frame to frame. Do not call `cx.new` straight in a story.

`cargo test -p nexus-desktop-gallery` draws every story in both themes. It fails when a story panics or draws nothing.

## Build time

Measured on 2026-12-19 on an 8-core Linux box shared with other builds (3 cargo jobs, sccache, mold, no debug info).
Each build started from an empty target folder. The one-line change was a constant in `nexus-desktop-ui/src/buttons.rs`.

| Debug build | Cold build | One-line change | Launch to first frame |
| --- | --- | --- | --- |
| `nexus-gallery` | 9 min 14 s | 25 s | 0.9 s |
| `nexus-desktop-gpui` (the app) | 14 min 33 s | 3 min 56 s | 5.4 s, signed out |

The one-line change is the loop that matters: the gallery rebuilds about 9 times faster.
`--shots` draws all 30 PNGs in about 70 s with the debug build on lavapipe (software Vulkan).

## The inspector

GPUI's inspector shows the element under the mouse: its bounds, its style and the source line that made it.
It is in debug builds only. For a fast build with it, set `CARGO_PROFILE_FAST_DEBUG_ASSERTIONS=true`.
`NEXUS_INSPECTOR=1` opens it at start, in the gallery and in the app.
