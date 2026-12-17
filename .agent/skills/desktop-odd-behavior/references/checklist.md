# Diagnosis checklist

Run each lens on the odd element and on its siblings. Write a finding only with evidence: a token, a measured pixel or
a line of code. Skip a lens that does not apply, and say so.

## Design system

- Every color comes from `Palette` or `Tiers`. A raw `rgb(…)` or `rgba(…)` at a call site is a finding.
- Sizes, radii and gaps come from `ui/tokens.rs` and `pages/ui.rs`. A nested radius equals the outer radius minus the
  inset.
- Text uses the right tone for its role: titles `strong` or `foreground`, sub lines `text_2()`, hints `text_3()`.
- Like elements match: the same radius, icon size, row height and gap.
- Fills are ink at low alpha, so a hover reads the same on the page, a card and a menu.
- Contrast: body text at least 4.5:1, state marks at least 3:1, on the surface they actually lie on.

## Motion

- Durations and curves come from `motion.rs`. A literal `Duration` at a call site is a finding.
- Only what arrives now moves. Content that loads with a session appears at once.
- Every enter has an exit. Exits are shorter than enters (`UI_EXIT`, `MENU_OUT`).
- Nothing jumps: height changes use `ease_height`, width changes `reveal_width` or `collapse_width`.
- Loops are capped at `LOOP_FPS`, and stop when the element is hidden.
- With reduced motion on, every animation shows its end state.
- Hover colors use `hover_fill`, since GPUI has no CSS transitions.

## Transparency and blur

- Check Opaque, Frost and Glass, in light and dark.
- Surfaces use the palette fields that `Palette::frosted` swaps. A fixed solid fill reads as a slab on Frost.
- Floating surfaces (menus, dialogs, toasts) stay near solid. Text must not read through them.
- Sticky headers and overlays use `frost::cover`, so scrolled content does not show through.
- Windows that stay opaque (the panel, detached windows, previews) use `palette.solid()`.
- On a desktop without blur, the window falls back to Opaque. The design must hold there too.
- Shadows and rings follow `pop_shadow`, `pop_ring` and `menu_ring`, which differ in light and dark.

## Reusable parts

- The element uses the UI kit part for its job (`pages/ui.rs`, `pages/row.rs`, `pages/assistant_views.rs`, `setup/`).
- A hand-built copy of a kit part is a finding. The fix reuses the part or extends it for every caller.
- One footer toast at a time, through `notice_host`. One focus ring, through `focus_ring()`.

## States

- Every state is drawn: empty, loading (skeleton), partial, error, blocked, done, and long or missing text.
- A blocked action names what is missing and offers the fix through `SetupLine` and `Fix`. A fix that runs in a
  terminal opens the workbench and runs there. Red marks only real failure. Amber marks only a limit.
- Long names truncate with an ellipsis, and the full text is reachable.

## Product behavior

- The behavior matches the product spec and the README's decisions. Read the spec when it is available.
- The element says what happened and what to do next, in plain words.
- Local mode, signed-out and no-permission cases behave as the rest of the app does.

## Accessibility and input

- Every control is reachable by keyboard, through `focusable`, and shows the 2 px focus ring.
- Shortcuts do not clash with `key_bindings.rs`.
- Text zoom from 50% to 200% does not clip or overlap.

## Platform

- macOS traffic lights, the Linux window ring and the title bar behave per desktop.
- Display scale (for example 1.6x on KDE Wayland) leaves no blurry or half-pixel hairlines.
- The window size range, from narrow to wide, keeps the layout.
