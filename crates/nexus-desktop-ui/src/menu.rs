//! Menus: the trigger that opens and closes one, its box (scrolling, or on the floating glass), a section label and
//! the hover of its items. Moved from the window's Code dock (`apps/desktop/src/workspace/code_dock.rs`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::glass::FloatingGround;
use crate::motion::HoverFade as _;
use crate::palette::Palette;

/// The button that opens and closes a menu: a press on it toggles the menu.
///
/// A menu closes itself on a mouse down outside it (`on_mouse_down_out`, in the capture phase). A press on the
/// trigger of an open menu has closed it before the trigger hears it, so a toggle on click would open it again. So
/// the trigger acts on mouse down, and only while the menu is as it was drawn (`open`): open and not closed yet, or
/// closed. `is_open` reads that state when the press comes; `toggle` opens the menu, or closes it.
pub trait MenuTrigger: InteractiveElement + Sized {
    fn menu_trigger<V: 'static>(
        self,
        open: bool,
        cx: &Context<V>,
        is_open: impl Fn(&V) -> bool + 'static,
        toggle: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if is_open(this) == open {
                    toggle(this, window, cx);
                }
            }),
        )
    }
}

impl<E: InteractiveElement> MenuTrigger for E {}

/// A menu's box (`.wb-pop`), for its owner to close.
pub fn menu_box(id: impl Into<ElementId>, width: f32, palette: Palette) -> Stateful<Div> {
    // Never narrower than a sidebar row (`tokens::menu::MIN_WIDTH`), so a menu opened from a row lines up with it.
    // Its owner gives the width its longest row needs; a fixed width keeps a card's wrapping text in its column.
    v_flex()
        .id(id)
        .occlude()
        .w(px(width.max(crate::tokens::menu::MIN_WIDTH)))
        .max_h(px(420.))
        .overflow_y_scroll()
        .p(px(4.))
        .gap(px(1.))
        .rounded(px(crate::tokens::radius::CARD))
        .floating_scroll_ground(crate::tokens::radius::CARD, palette.menu, &palette)
        // The outline sits inside the box, so a 240 menu is 240 with it.
        .border_1()
        .border_color(palette.menu_ring())
        .shadow(palette.pop_drop())
        .text_color(palette.foreground)
}

/// `menu_box` for a short menu that never scrolls, on the floating ground (`glass::FloatingGround`): on a see-through
/// window its `menu` fill lies on the glass's blur, so the text under it blurs instead of reading through, at the
/// Transparency setting's Blur; on an opaque window the fill is solid. The ground is its first child: add the rows
/// after it. A menu that can outgrow the window keeps `menu_box`, since the glass cannot scroll with its rows.
pub fn glass_menu_box(id: impl Into<ElementId>, width: f32, palette: Palette) -> Stateful<Div> {
    v_flex()
        .id(id)
        .occlude()
        .relative()
        .w(px(width.max(crate::tokens::menu::MIN_WIDTH)))
        .p(px(4.))
        .gap(px(1.))
        .rounded(px(crate::tokens::radius::CARD))
        .border_1()
        .border_color(palette.menu_ring())
        .shadow(palette.pop_drop())
        .text_color(palette.foreground)
        .floating_ground(crate::tokens::radius::CARD, palette.menu, true, &palette)
}

/// The hover of an item in a menu (`menu_box`): the `--nx-fill-strong` fill of Nexus UI's menu items. Use it for
/// every hover on a menu's background. `palette.hover` is the menu's own color in the dark theme, so it shows nothing.
pub fn menu_item_hover(style: StyleRefinement, palette: Palette) -> StyleRefinement {
    style.bg(palette.menu_hover)
}

/// The opacity of a part that is drawn but unavailable, as other unavailable controls in the app.
pub const UNAVAILABLE: f32 = 0.4;

pub fn menu_label(label: impl Into<SharedString>, palette: Palette) -> impl IntoElement {
    let label: SharedString = label.into();
    div()
        .px(px(10.))
        .pt(px(6.))
        .pb(px(2.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.faint)
        .child(label)
}

/// A menu's row: its label, an optional hint under it, and a check when it is the picked one. Moved from the Code dock
/// (`apps/desktop/src/workspace/code_dock.rs`).
pub fn menu_row(
    id: impl Into<ElementId>,
    label: SharedString,
    hint: Option<SharedString>,
    picked: bool,
    palette: Palette,
) -> Stateful<Div> {
    menu_row_marked(id, label, hint, picked, None, palette)
}

/// [`menu_row`] with a mark before its label (a model maker's logo).
pub fn menu_row_marked(
    id: impl Into<ElementId>,
    label: SharedString,
    hint: Option<SharedString>,
    picked: bool,
    mark: Option<AnyElement>,
    palette: Palette,
) -> Stateful<Div> {
    menu_row_content(id, label, hint, picked, mark, palette)
        .cursor_pointer()
        .hover_fade()
        .hover(|style| menu_item_hover(style, palette))
}

/// [`menu_row`] with no pointer and no hover, for a row that is drawn but unavailable.
pub fn menu_row_still(
    id: impl Into<ElementId>,
    label: SharedString,
    hint: Option<SharedString>,
    picked: bool,
    palette: Palette,
) -> Stateful<Div> {
    menu_row_content(id, label, hint, picked, None, palette)
}

/// [`menu_row_still`] with a mark before its label, for an unavailable row in a menu whose rows have marks.
pub fn menu_row_still_marked(
    id: impl Into<ElementId>,
    label: SharedString,
    hint: Option<SharedString>,
    mark: AnyElement,
    palette: Palette,
) -> Stateful<Div> {
    menu_row_content(id, label, hint, false, Some(mark), palette)
}

fn menu_row_content(
    id: impl Into<ElementId>,
    label: SharedString,
    hint: Option<SharedString>,
    picked: bool,
    mark: Option<AnyElement>,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .items_start()
        .px(px(10.))
        .py(px(6.))
        .gap(px(8.))
        .rounded(px(8.))
        .when_some(mark, |row, mark| row.child(div().pt(px(2.)).child(mark)))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(div().text_size(px(13.5)).child(label))
                .when_some(hint, |column, hint| {
                    column.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(palette.muted)
                            .child(hint),
                    )
                }),
        )
        .when(picked, |row| {
            row.child(Icon::new(Lucide::Check).size(px(14.)).text_color(palette.foreground))
        })
}

/// A menu, above everything, from its button: its bottom 8px over the button's top.
pub fn menu_layer(menu: AnyElement, anchor: Anchor) -> impl IntoElement {
    let corner = div().absolute().top_0();
    let corner = if anchor == Anchor::BottomRight {
        corner.right_0()
    } else {
        corner.left_0()
    };
    corner.child(
        deferred(
            anchored()
                .anchor(anchor)
                .offset(point(px(0.), px(-8.)))
                .snap_to_window_with_margin(px(12.))
                .child(menu),
        )
        .with_priority(1),
    )
}

/// A hairline between a menu's groups. Moved from the app's Code dock (`workspace/code_dock.rs`).
pub fn menu_divider(palette: Palette) -> Div {
    div().mx(px(6.)).my(px(4.)).h(px(1.)).bg(palette.border)
}

/// A 16px fade into the menu's fill at the foot of a scrolling list, so a row the edge cuts reads as "more below"
/// rather than as clipped.
pub fn bottom_fade(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(16.))
        .bg(linear_gradient(
            180.,
            linear_color_stop(color.opacity(0.), 0.),
            linear_color_stop(color, 1.),
        ))
}
