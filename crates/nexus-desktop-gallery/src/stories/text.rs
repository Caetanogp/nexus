//! Markdown answers as the chat draws them (`prose.rs`).

use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::prose::prose_without_actions;

use crate::sheet::Sheet;
use crate::stage::Stage;

const ANSWER: &str = "\
I moved the **gallery** into its own crate, so it builds without the app. Run it with \
`cargo run -p nexus-desktop-gallery`.

1. Each story is one function.
2. The list in `stories/mod.rs` names them.

```rust
fn buttons(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    s.states(\"button\", |id| button(id, \"Save\", s.palette()).into_any_element());
}
```

| Build | Cold | One-line change |
| --- | --- | --- |
| Gallery | measured in the README | measured in the README |
| Desktop app | measured in the README | measured in the README |

> A quote: the shots runner draws every story with no display.

A line long enough to wrap: the response column keeps its width, and the words flow on to the next line instead of \
running off the edge of the window.";

pub fn prose(s: &mut Sheet, _: &mut Window, _: &mut Context<Stage>) {
    let p = s.palette();
    s.block(
        "prose",
        div()
            .w(px(640.))
            .child(prose_without_actions(TextView::markdown("prose-answer", ANSWER), p)),
    );
}
