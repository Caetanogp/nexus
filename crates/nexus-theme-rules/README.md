# nexus-theme-rules

The colour theme and layout rules every Nexus app follows, in one crate so each app accepts and refuses the same
themes. It has no UI toolkit and no I/O, and it builds for `wasm32-unknown-unknown`.

The desktop app uses it today (`crates/nexus-desktop-ui`: `colour_theme`, `colour_theme_account`,
`colour_theme_builtin`, `theme_layout`), and keeps only what draws: the palette mapping and the worn theme.

## Fixtures

`fixtures/*.json` are the cases every implementation must agree on, in Rust or any other language.

- Each file is `{ "suite", "about", "cases": [{ "name", "input", "expect" }] }`.
- Suites: `account_theme` and `catalog_manifest` (a theme, each with its token set), `layout`, `account` (the
  account's choice).
- `expect.ok` true: the input is accepted. Each other field in `expect` must equal what the implementation reports:
  `modes` (`["light"]`, `["dark"]` or both, in that order), `layout` (whether a manifest carries one), `focus` and
  `tools` (a layout's), `worn` (the id an account puts on, or `null` for Nexus's own look). Fields it leaves out are
  not checked.
- `expect.ok` false: the input is refused with `expect.code`. The codes are listed on `Refusal`.
- `tests/fixtures.rs` runs them for this crate. A port runs the same files and compares the same fields.
