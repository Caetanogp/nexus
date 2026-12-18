//! Markdown answers as the Nexus app's `.prose` draws them: inline code, code blocks with their actions
//! (`code_block.rs`) and tables that fit the response column. The chat, the Code session and the chat bar draw their
//! answers through [`prose`].

use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::code_block::{self, RunCommand};
use crate::palette::Palette;

/// Markdown as the Nexus app's `.prose` draws code (`chat-css.ts`): inline code in a small grey box (1px 5px, a 1px
/// line, radius 4, the strongest ink, 0.84em mono), and a block as a soft filled card (12px 14px, radius 6, the edge,
/// mono 12px). Code blocks and tables stay within the response width: long code wraps, and a table's columns shrink
/// to fit, then the table scrolls sideways. A code block's corner has its language and Copy (`code_block.rs`).
pub fn prose(view: TextView, palette: Palette) -> TextView {
    prose_running(view, palette, None)
}

/// [`prose`], with Run on a shell block that `run` runs (a Code session's answers).
pub fn prose_running(view: TextView, palette: Palette, run: Option<RunCommand>) -> TextView {
    prose_without_actions(view, palette)
        .code_block_actions(move |block, _, _| code_block::actions(block, palette, run.as_ref()))
}

/// The same styles without clipboard or command actions on fenced code.
pub fn prose_without_actions(view: TextView, palette: Palette) -> TextView {
    let inline = StyleRefinement::default()
        .px(px(5.))
        .py(px(1.))
        .border_1()
        .border_color(palette.border)
        .rounded(px(4.))
        .bg(palette.sidebar)
        .text_color(palette.strong)
        .font_family("Geist Mono")
        .text_size(rems(0.84 * 14. / 16.));
    // A soft filled card with a 32 head for the language and actions (the design's code block):
    // the sidebar fill, radius 10, no outline, mono 13/20.
    let block = StyleRefinement::default()
        .px(px(12.))
        .pt(px(32.))
        .pb(px(12.))
        .rounded(px(10.))
        .border_0()
        .bg(palette.sidebar)
        .font_family("Geist Mono")
        .text_size(px(13.))
        .line_height(px(20.));
    // `overflow_x: scroll` is gpui-kit's adaptive table layout: columns fit their content, shrink to a floor, then
    // the table scrolls inside the response instead of growing past it.
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    let style = TextViewStyle::default().code_block(block).table(table);
    // Resolve code blocks' percentage widths against the response column, not their content.
    view.w_full()
        .min_w_0()
        .max_w_full()
        .inline_code_style(inline)
        .style(style)
}

#[cfg(test)]
mod prose_tests {
    use gpui_kit::component::text::{TextView, TextViewState};
    use gpui_kit::{
        AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
        Window, WindowAppearance, div, px,
    };

    use crate::palette::{Palette, ThemeChoice};

    struct Response {
        text: Entity<TextViewState>,
        width: f32,
    }

    impl Render for Response {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let palette = Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark);
            div().w(px(self.width)).child(super::prose(
                TextView::new(&self.text)
                    .table_actions(|_, _, _| div().debug_selector(|| "table-corner".into()).size(px(1.))),
                palette,
            ))
        }
    }

    #[gpui_kit::test]
    fn code_response_fits_after_streaming_and_resizing(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = format!("```rust\nlet value = \"{}\";\n```", "long_code_".repeat(60));
        let (response, cx) = cx.add_window_view(|_, cx| Response {
            text: cx.new(|cx| TextViewState::markdown("```rust\nlet value =", cx)),
            width: 680.,
        });
        for width in [680., 240., 480.] {
            response.update(cx, |response, cx| {
                response.width = width;
                response.text.update(cx, |text, cx| text.set_text(&source, cx));
                cx.notify();
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let bounds = response.read_with(cx, |response, cx| response.text.read(cx).bounds());
            assert_eq!(bounds.size.width, px(width), "code must fit the response column");
            let corner = cx.debug_bounds("code-actions").expect("code block is drawn");
            assert!(
                corner.right() <= bounds.right(),
                "code block must stay within the response: {corner:?} in {bounds:?}"
            );
            assert!(bounds.size.height > px(40.), "long code must wrap within the column");
        }
    }

    #[gpui_kit::test]
    fn table_response_fits_after_streaming_and_resizing(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let row = |cell: &str| format!("| {cell} | {cell} | {cell} |\n");
        let source = format!(
            "{}| --- | --- | --- |\n{}",
            row("Case"),
            row(&"a_long_unbroken_cell_value_".repeat(4)).repeat(3)
        );
        let (response, cx) = cx.add_window_view(|_, cx| Response {
            text: cx.new(|cx| TextViewState::markdown("| Case |", cx)),
            width: 680.,
        });
        for width in [680., 240., 480.] {
            response.update(cx, |response, cx| {
                response.width = width;
                response.text.update(cx, |text, cx| text.set_text(&source, cx));
                cx.notify();
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let bounds = response.read_with(cx, |response, cx| response.text.read(cx).bounds());
            assert_eq!(bounds.size.width, px(width), "the table must not widen the response");
            let corner = cx.debug_bounds("table-corner").expect("table is drawn");
            assert!(
                corner.left() >= bounds.left() && corner.right() <= bounds.right(),
                "table must stay within the response: {corner:?} in {bounds:?}"
            );
        }
    }
}
