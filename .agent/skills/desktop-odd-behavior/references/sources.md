# Where the desktop app's look lives

This map points the odd-behavior skill at the code. Paths are under `apps/desktop/src/` unless they start with `/`.
Read the files themselves for values: this list names them, and the code is the truth.

## Design system

- `/crates/nexus-desktop-ui/src/tokens.rs`: radii (`radius::INLINE`, `CONTROL`, `CARD`, `MODAL`, `COMPOSER`, `PILL`), row and group sizes,
  `FOCUS_RING`, the head height, the sidebar width, menu widths. Inner radius equals outer radius minus the inset.
- `/crates/nexus-desktop-ui/src/palette.rs`: light and dark colors. Fills (`hover`, `selected`, `bubble`, `menu_hover`) are ink at low alpha.
  Text tones are `foreground`, `secondary`, `muted` (`text_2()`), `faint` (`text_3()`). State tones are
  `status_*`, `working()`, `waiting()`, `success()`, `steel()`. Shadows are `pop_shadow`, `pop_drop`, `focus_ring()`.
- `pages/ui.rs`: `CONTROL_HEIGHT`, `READ_WIDTH`, `SETTINGS_COLUMN`, `PAGE_GUTTER`, the mono font, and the UI kit.
- `pages/design_systems.rs`: the Design systems settings page. The `nexus` MCP `getDesignSystem` tool returns the
  organization's tokens.

## Motion

- `/crates/nexus-desktop-ui/src/motion.rs`: durations (`UI`, `UI_EXIT`, `UI_LONG`, `PANEL`, `MENU_IN`, `MENU_OUT`, `HOVER`, `COLLAPSE`, `POP`,
  `SLOW`, `PULSE`, `BREATHE`, `HOLD_OFF`, `SCROLLBAR_LINGER`), curves (`ease_out`, `standard`, `back_out`) and helpers
  (`arrive`, `rise`, `retitle`, `pop`, `fade_in`, `fade_out`, `ease_height`, `slide_in`).
- `/crates/nexus-desktop-ui/src/motion/`: `hover_fill`, `presence` (exit fades), `reveal`, `tween`, `width`, `shimmer`, `typing`, `spin`.
  `LOOP_FPS` caps every loop, and `motion/loops_capped.rs` guards it.
- Surface motion: `workspace/launch_motion.rs`, `workspace/pane_motion.rs`, `workspace/side_pane/tab_motion.rs`,
  `workspace/folder_motion.rs`, `command_tray/motion.rs`, `voice/motion.rs`, `/crates/nexus-desktop-ui/src/panel_motion.rs`.
- Reduced motion: `/crates/nexus-desktop-ui/src/os_motion.rs` reads the system setting, `/crates/nexus-desktop-ui/src/zoom.rs` holds the app's switch and text zoom.

## Transparency

- `/crates/nexus-desktop-ui/src/frost.rs`: `Transparency::{Opaque, Frost, Glass}` and custom `Frost { see_through, blur }`. `Tiers` (`page`,
  `well`, `card`, `floating`, `chip`, `thumb`, `line`) replace palette surfaces through `Palette::frosted`.
  `cover()` is the fill for sticky headers and overlays. `INSET` and `PANEL_RADIUS` shape the sidebar card.
- `crates/nexus-desktop-ui/src/glass.rs`: backdrop blur for the composer, menus and toasts.
- `workspace/transparency_tune.rs`, `workspace/theme_cards.rs`: the settings that pick the mode.
- `workspace/backdrop.rs`, `workspace/floating_dock.rs`: art and the composer over the transcript.
- `/vendor/README.md`: the vendored GPUI blur and its platform patches.

## Reusable parts

- `pages/ui.rs`: layout and text (`place`, `section_head`, `label`, `note`, `row`, `two_lines`), cards and settings
  (`card`, `group`, `setting_row`, `settings_notice`), buttons (`button`, `ghost_button`, `primary_button`,
  `danger_button`, `permission_button`), controls (`chip`, `tabs`, `badge`, `switch`, `pill`, `status`), fields
  (`input_box`, `field`), states (`empty_state`, `failed`, `skeleton`), `focusable`, `keycaps`.
- `pages/row.rs`: hover-revealed row actions and `popover`.
- `pages/assistant_views.rs`: `modal`, `sheet`, `confirm`, pills.
- `setup/`: `SetupLine` and `Fix` for blocked actions. A fix the workbench can run opens there
  (`workspace/setup_fix.rs`, `workspace/side_pane/fix_terminal.rs`).
- `workspace/notice_host.rs`: the one footer toast, with Undo and Dismiss.
- `crates/nexus-desktop-ui/src/menu.rs` (`menu_box`), `workspace/*_dialog.rs`, `workspace/side_pane.rs` and `side/`.

## Platform and theme

- `palette.rs` `ThemeChoice`, `ui/appearance.rs` (no light flash on a dark desktop).
- `ui/title_bar.rs`: title bar double-click per desktop. `frost::main_window`: macOS traffic lights.
- Blur works on macOS, Windows, KWin and compositors with `ext-background-effect-v1`. Elsewhere the window falls back
  to Opaque.

## Product behavior

- `apps/desktop/README.md`: features, keys, decisions and known gaps.
- `apps/cli/src/tui/agent/knowledge/desktop.md` and `design.md`: what the app does, and the design-system commands.
- The design canon and the product spec live in the company's product repository, as `product/nexus/DESIGN.md` and
  `product/nexus/SPEC.md`. Read them when a checkout is available. Do not copy them here.
