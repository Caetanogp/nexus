---
name: desktop-odd-behavior
description: Turn an odd behavior in the Nexus desktop app (GPUI, apps/desktop) into a better design and a change proposal. Takes screenshots, screen recordings or a text description of what looks or feels wrong, finds the code that draws it, checks it against the design system, the motion timings, the Transparency modes (Opaque, Frost, Glass), light and dark, the reusable UI parts and the product's behavior, then designs the fix as a Nexus design page (artboards with current, proposed and variant boards) and proposes the code changes. Use whenever someone reports something odd, weird, off, wrong, broken, janky, ugly, glitchy, flickering, misaligned, clipped, jumping, unreadable, too transparent, inconsistent or "not like the rest" in the desktop app, attaches a screenshot of the desktop app with a complaint, asks "why does this look like that", "this feels off", "fix this UI", "make this better", or runs /desktop-odd-behavior [description] [screenshot paths].
---

# Desktop odd behavior

Turn a report of something odd in the desktop app into a designed fix. The output is a Nexus design page and a change
proposal. Write no product code until the person picks a design.

Work in this order. Each step has a short output that you show the person.

## 1. Pin down the report

Read every screenshot at full size. Describe what you see before you judge it.

Fill these facts from the report, the screenshot and the code. Ask only for facts that change the fix, in one question:

- Surface: which window, page, pane, menu or dialog, and the action that led there.
- Expected and actual: what the person thought would happen, and what happened.
- Conditions: theme (Light, Dark, System), Transparency (Opaque, Frost, Glass or custom), text zoom, display scale,
  platform and desktop (macOS, KDE Wayland, GNOME, X11), reduced motion, window size.
- Kind: look (color, contrast, spacing, alignment, clipping), motion (jump, flicker, wrong timing, no exit), state
  (missing empty, loading, error, blocked or done state), behavior (wrong result, dead end, lost focus), or copy.

From a screenshot, measure pixels: sizes, gaps, radii and colors. Compare them with the tokens. A guess about a
transparency or shadow defect is not a finding. Earlier fixes made "on paper" changed nothing the person could see.

Output: a three-line restatement (where, what is wrong, under which conditions).

## 2. Find the code

Locate the element and every place that draws the same thing. `references/sources.md` maps the app's parts to files.

- Search for the visible copy first: `rg -n "<label text>" apps/desktop/src`.
- In a debug build, `NEXUS_LAYOUT_DUMP=<file>` writes each frame's boxes, colors and `file:line`. Run it only with an
  isolated profile (own `XDG_CONFIG_HOME` and `XDG_DATA_HOME`). It records painted text, so never run it on the
  person's real profile.
- `NEXUS_FROST_PREVIEW=1` paints a stand-in wallpaper, to see Frost and Glass without a blurring desktop.

Never send keyboard or mouse input to the person's running app, and never write their real `~/.config`.

Output: the file and line of the cause, and the other call sites that share it.

## 3. Diagnose with the checklist

Go through `references/checklist.md`. It covers the design system, motion, transparency, reusable parts, states,
the product's behavior, accessibility and platforms. Name each lens the defect fails, with evidence: a token, a
measured pixel, a line of code.

Look past the reported spot. The same defect often lives in a sibling: another menu, the light theme, Glass. List
those too, but keep the fix to one concern.

Output: the root cause in one or two sentences, then the failed lenses as a short list.

## 4. Design the better option

Make a Nexus design page. Follow `references/design-page.md` for the page's structure, tokens and checks.

- Say the plan in one line first: the feeling, the colors and the job of each, the type, the layout.
- Board 1 is the current state, rebuilt from the screenshot with the real tokens. Mark it `data-status="superseded"`.
- Board 2 is the proposal, `data-status="proposed"`. Add one or two variants under it only when there is a real
  choice. Give each a `data-note` that says what it tries.
- Draw every condition the defect touches: light and dark, and Opaque, Frost and Glass when a surface fill or a
  blur is involved. Draw the states the element has (empty, loading, error, blocked, done).
- For a motion defect, animate the board with the app's durations and curves, and write the timeline in a caption.
- Build from the app's own parts. A new part needs a reason in the board's caption.

Publish with the `nexus` MCP server: `createPage` (format `html`) for a new page, `writePageVersion` for a change to
the same page. Look at the rendered boards before you show them. Fix overflow, clipped text and uneven rows first.

Output: the page card, and one line per board.

## 5. Propose the change

Write the proposal in the chat, in this order:

1. The cause, with `file:line`.
2. The change per file: which token, part or motion helper replaces what. Prefer reuse to a new part.
3. The siblings that get the same fix, and the ones left for later.
4. Tests: a unit test that pins the token or the state, and what the person should check in the dev build.
5. Risks: platforms or modes where the change behaves differently.

Ask the person to pick a board. After they pick, implement it in a branch, run `cargo fmt` and the package's tests
(`cargo test -p nexus-desktop-gpui --bins`), and use the `gpui-dev` skill to put it in their app. A look fix is done
when the person has seen it in their own app, not when the tests pass.

## Rules

- Never invent tokens, durations or parts. Read them from the code each time: the files change.
- Never color text red for a block or a limit. A blocked action names what is missing and opens the fix.
- Never claim a board or a fix looks right without having looked at what you rendered after your last change.
- Keep the page private. Share it only when the person asks.
- This repository is public. Do not copy private documents, internal links or issue ids into it.
