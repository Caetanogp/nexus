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
    let text = SharedString::from(raw.to_owned());
    let markdown = crate::external_link::message_markdown("markdown", text.clone());
    render_body(
        id,
        crate::ui::prose::prose(markdown, palette),
        palette,
        tr("Copy"),
        write(text),
    )
}

pub(super) fn render_preview(id: impl Into<SharedString>, raw: &str, palette: Palette) -> Stateful<Div> {
    let text = SharedString::from(raw.to_owned());
    let markdown = crate::external_link::message_markdown("markdown", text.clone());
    render_body(
        id,
        crate::ui::prose::prose_without_actions(markdown, palette),
        palette,
        tr("Copy preview"),
        write(text),
    )
}

fn write(text: SharedString) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    move |_, _, cx| crate::ui::clipboard::write(text.to_string(), cx)
}

pub(super) fn render_retrieved(
    id: impl Into<SharedString>,
    body: &nexus_desktop_code_view::result_bodies::Loaded,
    palette: Palette,
    label: SharedString,
    copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let content = match &body.source {
        Some(source) => source_view(source, body.text.clone(), palette).into_any_element(),
        None => crate::ui::prose::prose_without_actions(
            crate::external_link::message_markdown("markdown", body.text.clone()),
            palette,
        )
        .into_any_element(),
    };
    render_body(id, content, palette, label, copy)
}

fn source_view(
    source: &nexus_desktop_code_view::result_source::ResultSource,
    text: SharedString,
    palette: Palette,
) -> impl IntoElement {
    let source = source.clone();
    let scrollbar = source.clone();
    let state = source.list.clone();
    let rows = list(state, move |index, _, _| {
        let (offset, text) = source.row(&text, index);
        div()
            .w_full()
            .min_w_0()
            .pr_3()
            .line_height(px(nexus_desktop_code_view::result_source::LINE_HEIGHT))
            .font_family("Geist Mono")
            .debug_selector(move || format!("result-source-row-{index}"))
            .child(
                crate::ui::message_text::MessageText::new(("result-source", index), text)
                    .with_source(source.selection.clone(), offset),
            )
            .into_any_element()
    });
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(div().text_sm().text_color(palette.muted).child(tr("Markdown source")))
        .child(
            div()
                .id("source-viewport")
                .relative()
                .w_full()
                .h(px(crate::ui::tokens::ROW_HEIGHT * 12.))
                .overflow_hidden()
                .child(rows.size_full())
                .child(
                    div().absolute().inset_0().child(
                        gpui_kit::base::Scrollbar::vertical(&scrollbar)
                            .id("source-scrollbar")
                            .viewport_from_layout(),
                    ),
                ),
        )
}

fn render_body(
    id: impl Into<SharedString>,
    content: impl IntoElement,
    palette: Palette,
    label: SharedString,
    copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let copy_id = format!("{id}-copy");
    let text_id = format!("{id}-text");
    v_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .gap_1()
        .child(
            crate::ui::buttons::ghost_button("copy", label, palette)
                .self_end()
                .role(Role::Button)
                .debug_selector(move || copy_id)
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    copy(event, window, cx);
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
                .child(content),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use gpui_kit::base::{ScrollbarHandle, TextSelection, TextSelectionLayer};
    use nexus_desktop_code_view::result_bodies::{Loaded, Prepared};
    use nexus_workbench::session_results::snapshot::{Body as Snapshot, MAX_RESULT_BYTES};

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

    struct Retrieved(Loaded);

    impl Render for Retrieved {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            div().size_full().child(TextSelectionLayer).child(render_retrieved(
                "result",
                &self.0,
                palette,
                tr("Copy"),
                |_, _, _| {},
            ))
        }
    }

    #[gpui_kit::test]
    fn a_dense_result_lays_out_only_the_visible_source_and_can_reach_the_end(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let first = "A visible paragraph with short words.\n\n";
        let paragraph = "x\n\n";
        let tail = "Last visible paragraph.";
        let text = format!(
            "{first}{}{tail}",
            paragraph.repeat((MAX_RESULT_BYTES - first.len() - tail.len()) / paragraph.len())
        );
        let bytes = text.len();
        let prepared = Prepared::from(Snapshot::new(text).unwrap());
        let setup_started = std::time::Instant::now();
        let body = Loaded::from(prepared);
        let setup = setup_started.elapsed();
        let source = body.source.as_ref().expect("dense result uses literal source").clone();
        let list = &source.list;
        let last = list.item_count() - 1;
        let (_, cx) = cx.add_window_view(|_, _| Retrieved(body));
        let started = std::time::Instant::now();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let shown = (0..64).filter(|index| list.bounds_for_item(*index).is_some()).count();
        println!(
            "Dense result layout: {bytes} bytes, {} rows, {shown} initially measured, {setup:?} list setup, {:?} draw",
            last + 1,
            started.elapsed()
        );
        assert!((1..24).contains(&shown));
        assert!(list.bounds_for_item(last).is_none());
        let row = cx.debug_bounds("result-source-row-0").unwrap();
        let start = row.origin + point(px(1.), px(10.));
        let end = point(row.right() - px(1.), start.y);
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(TextSelection::selected_text(window, cx).contains("visible paragraph"));
        });

        let end_offset = source.content_size().height - source.viewport_bounds().size.height;
        source.set_offset(point(px(0.), -end_offset));
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(list.bounds_for_item(0).is_none());
        assert!(list.bounds_for_item(last).unwrap().bottom() <= source.viewport_bounds().bottom());
    }

    #[gpui_kit::test]
    fn source_selection_copies_exact_unicode_and_blank_lines_across_rows_47_through_49(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let json = format!("  {{\"answer\":\"{}\"}}\n\n  last line  ", "🙂é".repeat(500));
        let raw = format!("{}{json}", "x\n".repeat(47 * 48));
        let body = Loaded::from(Prepared::from(Snapshot::new(raw).expect("source within budget")));
        let list = body.source.as_ref().expect("virtual source").list.clone();
        assert_eq!(list.item_count(), 50);
        let (_, cx) = cx.add_window_view(|_, _| Retrieved(body));
        cx.simulate_resize(size(px(2500.), px(700.)));
        list.scroll_to(ListOffset {
            item_ix: 47,
            offset_in_item: px(0.),
        });
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let first = cx.debug_bounds("result-source-row-47").expect("first source row");
        let last = cx.debug_bounds("result-source-row-49").expect("last source row");
        let start = first.origin + point(px(1.), px(10.));
        let end = last.bottom_right() - point(px(18.), px(3.));
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(TextSelection::selected_text(window, cx), json);
        });
    }

    #[gpui_kit::test]
    fn retrieved_markdown_keeps_text_selection_without_inline_code_copy(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let body = Loaded::from(Prepared::from(Snapshot::new(RAW.into()).unwrap()));
        let (_, cx) = cx.add_window_view(|_, _| Retrieved(body));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("result-copy").is_some());
        assert!(cx.debug_bounds("code-actions").is_none());
        let text = cx.debug_bounds("result-text").unwrap();
        let start = text.origin + point(px(1.), px(10.));
        let end = text.bottom_right() - point(px(1.), px(2.));
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(TextSelection::selected_text(window, cx).contains("A line of code"));
        });
    }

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
