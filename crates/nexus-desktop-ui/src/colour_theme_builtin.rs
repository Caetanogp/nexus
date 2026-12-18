//! The themes that ship with Nexus besides its own look, by the ids web keeps on the account: Graphite, Paper and
//! Harbor. Each is the palette web builds them from, laid on the tokens
//! the app paints (`colour_theme::FIELDS`), and checked like any theme.

use serde_json::{Value, json};

use crate::colour_theme::{ColourTheme, parse};

/// Web's palette of a built-in: main, panel, surface, fg, muted, faint, line, focus, primary, on, chip, hover.
struct Look([&'static str; 12]);

impl Look {
    fn tokens(&self) -> Value {
        let [
            main,
            panel,
            surface,
            fg,
            muted,
            faint,
            line,
            focus,
            primary,
            on,
            chip,
            hover,
        ] = self.0;
        json!({
            "nx-bg": main, "nx-bg-subtle": panel, "nx-bg-raised": surface, "popover": surface,
            "nx-control-fill": surface, "nx-fg": fg, "nx-fg-strong": fg, "nx-fg-muted": muted, "nx-fg-faint": faint,
            "nx-line": line, "nx-ring": focus, "nx-primary": primary, "nx-on-primary": on, "nx-control-on": chip,
            "nx-fill-strong": chip, "nx-hover": hover,
        })
    }
}

const GRAPHITE: Look = Look([
    "#22211f", "#252423", "#2c2b29", "#dad7d2", "#a8a49e", "#8c8882", "#3a3835", "#8c8882", "#dad7d2", "#1e1d1c",
    "#34322f", "#302e2c",
]);

const PAPER: Look = Look([
    "#f7f4ee", "#f4f1eb", "#fbf9f5", "#26231f", "#5e5850", "#6f685e", "#ddd7cc", "#6f685e", "#26231f", "#fbf9f5",
    "#e9e4da", "#ece7df",
]);

const HARBOR: Look = Look([
    "#121b25", "#141e29", "#1a2633", "#d5dee8", "#9aabbd", "#8597ab", "#243243", "#8db4da", "#8db4da", "#0f1720",
    "#213042", "#1e2c3c",
]);

/// The built-in theme with this id, or `None`.
pub fn find(id: &str) -> Option<ColourTheme> {
    let manifest = match id {
        "graphite" => json!({ "dark": GRAPHITE.tokens() }),
        "paper" => json!({ "light": PAPER.tokens() }),
        "harbor" => json!({ "dark": HARBOR.tokens() }),
        _ => return None,
    };
    parse(&manifest)
}
