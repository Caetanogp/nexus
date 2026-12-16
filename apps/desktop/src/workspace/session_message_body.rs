//! Expanded Markdown from an inbox message or subsession result.

use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::tr;
use crate::palette::Palette;

/// Keep descendant element IDs stable when the entrance animation ends.
pub(super) fn with_entrance<E: IntoElement, A: IntoElement>(
    body: E,
    id: impl Into<ElementId>,
    animate: bool,
    animation: impl FnOnce(E, ElementId) -> A,
) -> AnyElement {
    let id = id.into();
    if animate {
        animation(body, id).into_any_element()
    } else {
        div().id(id).w_full().min_w_0().child(body).into_any_element()
    }
}

pub(super) fn render(id: impl Into<SharedString>, raw: &str, palette: Palette) -> Stateful<Div> {
    let id = id.into();
    let raw = SharedString::from(raw.to_owned());
    let copy_id = format!("{id}-copy");
    let text_id = format!("{id}-text");
    let markdown = crate::external_link::message_markdown("markdown", raw.clone());
    v_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .gap_1()
        .child(
            crate::ui::buttons::ghost_button("copy", tr("Copy"), palette)
                .self_end()
                .role(Role::Button)
                .debug_selector(move || copy_id)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.write_to_clipboard(ClipboardItem::new_string(raw.to_string()));
                }),
        )
        .child(
            div()
                .debug_selector(move || text_id)
                .w_full()
                .min_w_0()
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(palette.foreground)
                .child(crate::ui::prose::prose(markdown, palette)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use gpui_kit::base::{TextSelection, TextSelectionLayer};

    struct Body;

    impl Render for Body {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            div()
                .size_full()
                .child(TextSelectionLayer)
                .child(div().w(px(180.)).child(render("message", RAW, palette)))
        }
    }

    const RAW: &str = "**First** \n\nA paragraph with several words that wrap inside the pane.\n\n```text\nA line of code\n```\n\nLast paragraph é.\n";

    #[gpui_kit::test]
    fn a_narrow_body_selects_rendered_text_and_copies_raw_markdown(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Body);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let text = cx.debug_bounds("message-text").unwrap();
        let copy = cx.debug_bounds("message-copy").unwrap();
        assert!(text.size.width <= px(180.));
        assert!(text.size.height > px(3. * 22.));
        assert!(copy.right() <= text.right());
        let start = text.origin + point(px(1.), px(10.));
        let end = text.bottom_right() - point(px(1.), px(2.));
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let selected = TextSelection::selected_text(window, cx);
            assert!(selected.starts_with("First"), "{selected:?}");
            assert!(selected.contains("Last paragraph é."), "{selected:?}");
        });
        cx.simulate_click(copy.center(), Modifiers::none());
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
                Some(RAW)
            )
        });
    }
}
