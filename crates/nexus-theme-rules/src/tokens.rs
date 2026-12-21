//! The two sets of token names a theme may use. The account keeps themes in the web app's token names
//! ([`ACCOUNT`]); a catalog item's manifest uses the shorter app token names ([`CATALOG`]). Each set has the pairs of
//! text and surface that must read well, and Nexus's own value of each token in a pair, for a theme that sets only one
//! side of it.

/// How a set writes a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    /// `#rrggbb` or `#rrggbbaa` only ([`crate::colour::parse`]).
    Hex,
    /// The account form's syntaxes too: short hex, `rgb()`, `oklch()` ([`crate::colour::parse_css`]).
    Css,
}

/// How a set measures a pair's contrast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// Every pair, each colour as written (a pair's tokens are opaque); a pair neither side of which the theme sets is
    /// left out.
    WhenSet,
    /// Every pair, the surface laid over white and the text over that surface
    /// ([`crate::colour::contrast_over_white`]).
    OverWhite,
}

/// A set of token names and the rules that go with it.
pub struct TokenSet {
    pub tokens: &'static [&'static str],
    /// Text over the surface it sits on: each pair needs [`crate::colour::MIN_CONTRAST`].
    pub pairs: &'static [(&'static str, &'static str)],
    /// `(token, light, dark)`: Nexus's own value of each token in a pair.
    defaults: &'static [(&'static str, u32, u32)],
    pub syntax: Syntax,
    pub measure: Measure,
    /// Whether a token in a pair must be written `#rrggbb` (no alpha pair at all, even `ff`).
    pub opaque_pairs: bool,
    /// The keys a theme may hold, when the set refuses any other; `None`: the account form checks its own keys
    /// ([`crate::account_theme`]).
    pub top_level: Option<&'static [&'static str]>,
    /// How many decimals a contrast refusal gives the ratio, as the server writes it for this set.
    pub ratio_decimals: usize,
}

impl TokenSet {
    /// Nexus's own value of `token` in this mode; black for a token the defaults do not name.
    pub fn default(&self, dark: bool, token: &str) -> u32 {
        self.defaults
            .iter()
            .find(|(name, _, _)| *name == token)
            .map_or(
                0x000000,
                |(_, light, dark_value)| if dark { *dark_value } else { *light },
            )
    }
}

/// The account's themes: the web app's token names. A theme's other keys (version, name, description, layout) are
/// checked by [`crate::account_theme`].
pub const ACCOUNT: TokenSet = TokenSet {
    tokens: &[
        "background",
        "foreground",
        "card",
        "card-foreground",
        "popover",
        "popover-foreground",
        "primary",
        "primary-foreground",
        "secondary",
        "secondary-foreground",
        "muted",
        "muted-foreground",
        "accent",
        "accent-foreground",
        "border",
        "input",
        "ring",
        "selection-background",
        "selection-foreground",
        "nx-frame",
        "nx-bg",
        "nx-bg-subtle",
        "nx-bg-sunken",
        "nx-bg-raised",
        "nx-code-well",
        "nx-terminal",
        "nx-terminal-text",
        "nx-fill",
        "nx-fill-strong",
        "nx-hover",
        "nx-control-fill",
        "nx-control-on",
        "nx-edge",
        "nx-edge-strong",
        "nx-line",
        "nx-line-strong",
        "nx-fg",
        "nx-fg-strong",
        "nx-fg-soft",
        "nx-fg-muted",
        "nx-fg-faint",
        "nx-icon",
        "nx-primary",
        "nx-on-primary",
        "nx-ring",
    ],
    pairs: &[
        ("foreground", "background"),
        ("nx-fg", "nx-bg"),
        ("nx-fg", "nx-bg-subtle"),
        ("card-foreground", "card"),
        ("popover-foreground", "popover"),
        ("nx-fg-muted", "nx-bg"),
        ("nx-on-primary", "nx-primary"),
        ("primary-foreground", "primary"),
    ],
    defaults: &[
        ("foreground", 0x1c1c1e, 0xececec),
        ("card-foreground", 0x1c1c1e, 0xececec),
        ("popover-foreground", 0x1c1c1e, 0xececec),
        ("nx-fg", 0x1c1c1e, 0xececec),
        ("background", 0xfbfbfc, 0x18181a),
        ("nx-bg", 0xfbfbfc, 0x18181a),
        ("card", 0xffffff, 0x212123),
        ("popover", 0xffffff, 0x212123),
        ("nx-bg-subtle", 0xf2f2f4, 0x1c1c1e),
        ("nx-fg-muted", 0x5c5c60, 0xa1a1a6),
        ("primary", 0x000000, 0xffffff),
        ("nx-primary", 0x000000, 0xffffff),
        ("primary-foreground", 0xfbfbfc, 0x18181a),
        ("nx-on-primary", 0xfbfbfc, 0x18181a),
    ],
    syntax: Syntax::Css,
    measure: Measure::OverWhite,
    opaque_pairs: false,
    top_level: None,
    ratio_decimals: 1,
};

/// A catalog item's manifest: the app token names. It holds `light`, `dark` and an optional `layout`, and nothing
/// else; a colour may be translucent only on a token no text sits on or under.
pub const CATALOG: TokenSet = TokenSet {
    tokens: &[
        "window",
        "sidebar",
        "sidebar-end",
        "main",
        "raised",
        "hover",
        "selected",
        "hairline",
        "icon",
        "text",
        "text-2",
        "text-3",
        "primary",
        "swipe-1",
        "swipe-2",
        "status-waiting",
        "control-edge",
        "on-primary",
        "icon-tile-top",
        "icon-tile-bottom",
        "icon-tile-light-top",
        "icon-tile-light-bottom",
        "input",
        "code",
        "terminal",
        "terminal-text",
    ],
    pairs: &[
        ("text", "main"),
        ("text", "sidebar"),
        ("text", "raised"),
        ("text", "window"),
        ("text", "input"),
        ("text-2", "main"),
        ("text-2", "raised"),
        ("text-3", "main"),
        ("on-primary", "primary"),
        ("terminal-text", "terminal"),
    ],
    defaults: &[
        ("text", 0x1c1c1e, 0xececec),
        ("text-2", 0x5c5c60, 0xa1a1a6),
        ("text-3", 0x676767, 0x919191),
        ("main", 0xfbfbfc, 0x18181a),
        ("sidebar", 0xf2f2f4, 0x1c1c1e),
        ("raised", 0xffffff, 0x212123),
        ("window", 0xe4e4e7, 0x161617),
        ("input", 0xfafafb, 0x232326),
        ("primary", 0x000000, 0xffffff),
        ("on-primary", 0xffffff, 0x000000),
        ("terminal", 0xf4f4f5, 0x0b0b0c),
        ("terminal-text", 0x1d1d1f, 0xd1d1d6),
    ],
    syntax: Syntax::Hex,
    measure: Measure::WhenSet,
    opaque_pairs: true,
    top_level: Some(&["light", "dark", "layout"]),
    ratio_decimals: 2,
};
