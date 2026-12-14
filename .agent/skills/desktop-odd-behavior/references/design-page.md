# The design page

The odd-behavior skill shows its fix as one Nexus design page. Start from `board-template.html` in this folder.

## Structure

- Each board is `<section data-artboard="…" data-width="1440" data-height="900">`. Crop to the odd element with a
  smaller board (for example 720 by 480) when the whole window adds nothing.
- Give each board `data-id`, `data-status` and `data-layer` names for its parts.
- Row 1: the current state (`data-status="superseded"`) and the proposal (`data-status="proposed"`), side by side.
- Row 2: variants of the proposal. Each has `data-variant-of` (the proposal's `data-id`) and a one-line `data-note`.
- Further rows: the proposal in each condition the defect touches. Group them with `<section data-page="…">`, for
  example `Light`, `Dark`, `Frost`, `Glass` or `States`.
- Under each board, one caption line: what changed and which token or part does it.
- Boards that share a parent element form one canvas row. Wrap each row in its own `<div>`.

## Tokens

The canvas injects no design-system CSS. Inline the tokens in the page's own `:root`, as the template does.

- Copy values from `crates/nexus-desktop-ui/src/palette.rs`, `frost.rs`, `tokens.rs` and `motion.rs` at the time you design.
  The template's values are a snapshot, so check them against the code first.
- Call the `nexus` MCP `getDesignSystem` tool too. When the organization's design system differs from the app's code,
  draw with the app's code and name the gap in the proposal.
- Use the variables, never raw colors or sizes, in the boards.
- Transparency boards lie on the template's stand-in wallpaper, with `backdrop-filter` at the mode's blur. The
  template's tiers approximate the app. Say so in the caption when a detail depends on the real compositor.

## Motion

- Animate with the template's duration and curve variables, which mirror `motion.rs`.
- Add a replay control only when the motion is the defect, and write the timeline in the caption, for example
  "menu in: `MENU_IN` 160 ms `ease_out`, out: `MENU_OUT` 100 ms".
- Honor `prefers-reduced-motion`: show the end state.

## Tweaks

Declare a few live tweaks on `:root` only for the open choices, for example
`--see-through: 40; /* @tweak range 0 100 5 "See-through" */` or
`--theme: dark; /* @tweak choice light|dark */`.

## Checks before you show it

1. Render it. Serve the source with a temporary local server and open `http://localhost:<port>/` with the Nexus
   browser tools, or run `nexus pages frame <page-id>`. Stop the server when done.
2. Fix overflow, clipped text, misaligned rows and boards that differ in like details (radii, icon sizes, gaps).
3. Run `checkPage` when the Gateway supports it. When it does not, say so.
4. Refinement pass. Remove a headline with one recolored word, formula copy, eyebrow labels on every section,
   boxes inside boxes, decorative toasts or badges, invented numbers or quotes, flat surfaces with no depth, and
   navy with electric purple.
5. Say that you looked only at what you rendered after your last change.
