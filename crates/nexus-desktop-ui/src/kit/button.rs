//! A text button in three variants, and a square icon button.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{DISABLED, PRESSED, fade, focusable};
use crate::buttons::CONTROL_HEIGHT;
use crate::palette::Palette;
use crate::tokens::radius;
use crate::tooltip::Tip as _;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// How loud a button is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// The page's main action: filled with `primary`.
    Primary,
    /// A soft fill that deepens on hover.
    Secondary,
    /// Text only until hovered: a quiet action inside a row.
    Ghost,
}

/// A text button, `CONTROL_HEIGHT` tall.
pub struct Button {
    id: ElementId,
    label: SharedString,
    variant: Variant,
    disabled: bool,
    why: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, variant: Variant, label: impl Into<SharedString>) -> Self {
        Button {
            id: id.into(),
            label: label.into(),
            variant,
            disabled: false,
            why: None,
            on_click: None,
        }
    }

    /// Whether the button is off. A disabled button takes no click, no hover and no keyboard focus.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Off, and why: the tooltip a disabled control shows (`tooltip::Tip::tip_disabled`). `None` leaves it on.
    pub fn disabled_because(mut self, why: Option<impl Into<SharedString>>) -> Self {
        self.why = why.map(Into::into);
        self.disabled = self.why.is_some();
        self
    }

    /// What a click, Enter or Space does. It does not run while the button is disabled.
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    pub fn render(self, palette: Palette) -> Stateful<Div> {
        let base = h_flex()
            .id(self.id)
            .flex_none()
            .h(px(CONTROL_HEIGHT))
            .px(px(12.))
            .justify_center()
            .rounded(px(radius::CONTROL))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM);
        let base = match self.variant {
            Variant::Primary => base.bg(palette.primary).text_color(palette.primary_foreground),
            // `selected` in dark, so the fill still reads on a raised card; the soft grey in light.
            Variant::Secondary => base
                .bg(if palette.dark { palette.selected } else { palette.hover })
                .text_color(palette.foreground),
            Variant::Ghost => base.text_color(palette.muted),
        };
        let base = if self.disabled {
            base.opacity(DISABLED)
                .when_some(self.why, |button, why| button.tip_disabled(why))
        } else {
            // An outer ring paints under the whole box, so a see-through fill (Secondary, Ghost) would show it
            // as a solid block over the label. Those draw the ring inside instead.
            let base = focusable(base, palette, self.variant != Variant::Primary)
                .cursor_pointer()
                .active(|style| style.opacity(PRESSED))
                .when_some(self.on_click, |button, handler| button.on_click(handler));
            match self.variant {
                Variant::Primary => base.hover(|style| style.opacity(0.9)),
                // A fill over a fill cannot fade to the hover tone, so it changes at once.
                Variant::Secondary => base.hover(move |style| style.bg(palette.thumb)),
                Variant::Ghost => base
                    .relative()
                    .child(fade::hover_fill("hover", palette.hover, radius::CONTROL)),
            }
        };
        // The label shrinks and ends in an ellipsis when the button is squeezed. Clipped on the button itself, a
        // centred label would lose its start as well as its end.
        base.child(
            div()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(self.label),
        )
    }
}

/// An icon button's square, and the icon's size in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSize {
    /// 22 px with a 13 px icon: the actions on a dock row (the queue's ✕ and pencil).
    Small,
    /// 24 px with a 14 px icon: a dialog's close.
    Medium,
}

impl IconSize {
    fn square(self) -> f32 {
        match self {
            IconSize::Small => 22.,
            IconSize::Medium => 24.,
        }
    }

    fn icon(self) -> f32 {
        match self {
            IconSize::Small => 13.,
            IconSize::Medium => 14.,
        }
    }
}

/// A square button that shows one icon, in `palette.icon` unless [`IconButton::tint`] says otherwise.
pub struct IconButton {
    id: ElementId,
    icon: Lucide,
    size: IconSize,
    tint: Option<Hsla>,
    name: Option<SharedString>,
    tip: bool,
    disabled: bool,
    on_click: Option<OnClick>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: Lucide, size: IconSize) -> Self {
        IconButton {
            id: id.into(),
            icon,
            size,
            tint: None,
            name: None,
            tip: false,
            disabled: false,
            on_click: None,
        }
    }

    /// The icon's colour.
    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }

    /// What the button does, for screen readers: an icon everyone reads (close ×) needs no tooltip, only a name.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The name, shown as the icon's tooltip too (`tooltip::Tip::tip_icon`): an icon that does not say what it does.
    pub fn tip(mut self, name: impl Into<SharedString>) -> Self {
        self.tip = true;
        self.name(name)
    }

    /// Whether the button is off: no click, no hover, no keyboard focus.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What a click, Enter or Space does. It does not run while the button is disabled.
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    pub fn render(self, palette: Palette) -> Stateful<Div> {
        let square = div()
            .id(self.id)
            .flex_none()
            .size(px(self.size.square()))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::CONTROL))
            .relative();
        let square = match (self.name, self.tip) {
            (Some(name), true) => square.tip_icon(name),
            (Some(name), false) => square.aria_label(name),
            (None, _) => square,
        };
        let square = if self.disabled {
            square.opacity(DISABLED)
        } else {
            // No fill of its own, so the ring goes inside (see `Button::render`).
            focusable(square, palette, true)
                .cursor_pointer()
                .active(|style| style.opacity(PRESSED))
                .when_some(self.on_click, |button, handler| button.on_click(handler))
                .child(fade::hover_fill("hover", palette.hover, radius::CONTROL))
        };
        square.child(
            Icon::new(self.icon)
                .size(px(self.size.icon()))
                .text_color(self.tint.unwrap_or(palette.icon)),
        )
    }
}
