//! The gallery's window: the stories on the left, the picked one on the right, and Light/Dark and Replay above it.
//! Ctrl+Shift+I opens GPUI's inspector (`nexus_desktop_ui::inspector`).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::buttons::button;
use nexus_desktop_ui::palette::Palette;

use crate::stage::Stage;
use crate::stories::STORIES;

pub struct Gallery {
    stage: Entity<Stage>,
}

impl Gallery {
    pub fn new(stage: Entity<Stage>, cx: &mut Context<Self>) -> Self {
        cx.observe(&stage, |_, _, cx| cx.notify()).detach();
        Gallery { stage }
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stage = self.stage.read(cx);
        let (picked, dark) = (stage.index(), stage.dark());
        let p = Palette::nexus(dark);
        let list = STORIES.iter().enumerate().map(|(ix, story)| {
            div()
                .id(ix)
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_color(if ix == picked { p.foreground } else { p.secondary })
                .when(ix == picked, |row| row.bg(p.selected))
                .hover(|style| style.bg(p.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.stage.update(cx, |stage, cx| stage.show(ix, cx))))
                .child(story.name)
        });
        h_flex()
            .size_full()
            .items_start()
            .bg(p.background)
            .text_color(p.foreground)
            .font_family(nexus_desktop_ui::tokens::UI_FONT)
            .text_size(px(13.))
            .child(
                v_flex()
                    .id("stories")
                    .w(px(200.))
                    .h_full()
                    .flex_none()
                    .p(px(8.))
                    .gap(px(1.))
                    .bg(p.sidebar)
                    .overflow_y_scroll()
                    .children(list),
            )
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w(px(0.))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .p(px(8.))
                            .border_b_1()
                            .border_color(p.border)
                            .child(
                                button("theme", if dark { "Light" } else { "Dark" }, p).on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.stage.update(cx, |stage, cx| stage.set_dark(!dark, window, cx))
                                    },
                                )),
                            )
                            .child(button("replay", "Replay", p).on_click(
                                cx.listener(|this, _, _, cx| this.stage.update(cx, |stage, cx| stage.replay(cx))),
                            ))
                            .child(
                                div()
                                    .text_color(p.faint)
                                    .child("Point at a piece for hover · Ctrl+Shift+I inspects"),
                            ),
                    )
                    .child(div().id("stage").flex_1().overflow_y_scroll().child(self.stage.clone())),
            )
    }
}
