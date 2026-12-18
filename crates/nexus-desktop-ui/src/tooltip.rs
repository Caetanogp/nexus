//! Tooltips, only where they help. The app shows four kinds, and nothing else
//! (`apps/desktop/docs/code-guide.md`, "Tooltips"):
//!
//! 1. An icon-only control whose icon alone does not say what it does: [`Tip::tip_icon`].
//! 2. A disabled control: why it is disabled, [`Tip::tip_disabled`].
//! 3. Text cut with an ellipsis: its full text, only when it is cut, [`truncated`].
//! 4. A status shown without words (a dot, a colour, a badge): its name, [`Tip::tip_status`].
//!
//! A control with a visible label gets none, and neither does an icon everyone reads (close ×, the send arrow beside a
//! text box). A shortcut goes in an icon's tooltip only, as macOS and VS Code do.
//!
//! The first tooltip waits [`motion::TOOLTIP_DELAY`]. While one shows, or for [`motion::TOOLTIP_HANDOFF`] after it
//! hides, the next shows at once, as a native toolbar does. [`install`] sets this for GPUI's tooltips and for GPUI
//! Kit's components.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::TooltipDefaults;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

use crate::motion;

/// The app's tooltip timing (`TooltipTiming` is in `vendor/gpui-pre`, see `vendor/README.md`).
pub fn timing() -> TooltipTiming {
    TooltipTiming {
        show_delay: motion::TOOLTIP_DELAY,
        handoff: motion::TOOLTIP_HANDOFF,
    }
}

/// Install [`timing`] for every window: GPUI's `.tooltip(..)` and GPUI Kit's buttons, switches and checkboxes.
pub fn install(cx: &mut App) {
    cx.set_global(timing());
    TooltipDefaults::new()
        .with_show_delay(motion::TOOLTIP_DELAY)
        .with_grace_period(motion::TOOLTIP_HANDOFF)
        .install(cx);
}

/// A plain text tooltip.
fn text(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// The four kinds of tooltip, on any element with an id.
pub trait Tip: StatefulInteractiveElement + Sized {
    /// Kind 1: an icon-only control. `name` is also its accessible name.
    fn tip_icon(self, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        self.aria_label(name.clone()).tooltip(text(name))
    }

    /// Kind 1 with the key that does the same: "Files" `Ctrl` `2`. `keystroke` is in GPUI's form, `"ctrl-shift-f"`.
    fn tip_icon_keys(self, name: impl Into<SharedString>, keystroke: &str) -> Self {
        let name = name.into();
        let keystroke = keystroke.to_string();
        let label = name.clone();
        self.aria_label(name)
            .tooltip(move |window, cx| crate::shortcut_label::tooltip(&label, &keystroke).build(window, cx))
    }

    /// Kind 1 with content of its own, such as a key the person can rebind. `name` is the accessible name.
    fn tip_icon_with(
        self,
        name: impl Into<SharedString>,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.aria_label(name).tooltip(build)
    }

    /// Kind 2: why the control is disabled. Set it only while it is: `.when(off, |el| el.tip_disabled(why))`.
    fn tip_disabled(self, why: impl Into<SharedString>) -> Self {
        let why = why.into();
        self.aria_description(why.clone()).tooltip(text(why))
    }

    /// Kind 3 for text that is cut another way, such as a title that fades (`FadingTitle::report_cut`): `full` shows
    /// only while `cut` is set.
    fn tip_cut(self, full: impl Into<SharedString>, cut: Rc<Cell<bool>>) -> Self {
        let full = full.into();
        self.tooltip(move |window, cx| {
            if cut.get() {
                Tooltip::new(full.clone()).build(window, cx)
            } else {
                // GPUI's `tooltip` cannot decline; an empty view draws nothing and does not count for the handoff.
                cx.new(|_| Empty).into()
            }
        })
    }

    /// Kind 3 for a label that always shortens what it names, such as a file's name for its path: `build` shows the
    /// whole. `name` is the accessible name.
    fn tip_full_with(
        self,
        name: impl Into<SharedString>,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.aria_label(name).tooltip(build)
    }

    /// Kind 4: the name of a status shown without words.
    fn tip_status(self, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        self.aria_label(name.clone()).tooltip(text(name))
    }

    /// Kind 4 with content of its own, such as a status and its detail on two lines.
    fn tip_status_with(
        self,
        name: impl Into<SharedString>,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.aria_label(name).tooltip(build)
    }
}

impl<E: StatefulInteractiveElement + Sized> Tip for E {}

/// The same kinds on a GPUI Kit `Button`, whose tooltip GPUI Kit shows itself (`TooltipDefaults`).
pub trait ButtonTip: Sized {
    /// Kind 1: an icon-only button. `name` is also its accessible name.
    fn tip_icon(self, name: impl Into<SharedString>) -> Self;
    /// Kind 2: why the button is disabled. Set it only while it is.
    fn tip_disabled(self, why: impl Into<SharedString>) -> Self;
}

impl ButtonTip for gpui_kit::component::clipboard::Clipboard {
    fn tip_icon(self, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        self.accessibility_label(name.clone()).tooltip(name)
    }

    fn tip_disabled(self, why: impl Into<SharedString>) -> Self {
        self.tooltip(why)
    }
}

impl ButtonTip for gpui_kit::component::button::Button {
    fn tip_icon(self, name: impl Into<SharedString>) -> Self {
        let name = name.into();
        self.accessibility_label(name.clone()).tooltip(name)
    }

    fn tip_disabled(self, why: impl Into<SharedString>) -> Self {
        self.tooltip(why)
    }
}

/// Kind 3: `text`, shown with an ellipsis when its parent is too narrow, and in full in a tooltip only then. Put it in
/// a parent that truncates: `div().min_w_0().truncate().child(tooltip::truncated(id, name))`.
pub fn truncated(id: impl Into<ElementId>, text: impl Into<SharedString>) -> InteractiveText {
    let text = text.into();
    let styled = StyledText::new(text.clone());
    let shown = styled.layout().clone();
    InteractiveText::new(id, styled).tooltip(move |_, window, cx| {
        is_cut(&shown.text(), &text).then(|| Tooltip::new(text.clone()).build(window, cx))
    })
}

/// Whether the text drawn (`shown`) is less than the whole (`full`): GPUI cuts a line and ends it with "…".
pub fn is_cut(shown: &str, full: &str) -> bool {
    shown != full
}

#[cfg(test)]
#[path = "tooltip_tests.rs"]
mod tests;
