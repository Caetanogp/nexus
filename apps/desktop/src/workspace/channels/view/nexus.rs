use super::*;
use crate::agent::Entry;
use gpui_kit::component::input::Textarea;
use nexus_desktop_core::agent::Message as AgentMessage;

impl Channels {
    pub(super) fn nexus_panel(&self, layout: Layout, p: Palette, cx: &Context<Self>) -> Div {
        let split = layout.thread > 0.;
        let chat = self.nexus.chats.get(&self.destination);
        let busy = chat.is_some_and(|c| c.busy());
        let inset = if layout.compact { 12. } else { 18. };
        let ctx = h_flex()
            .w_full()
            .flex_none()
            .gap(px(7.))
            .overflow_hidden()
            .child(label("Looking at", p).flex_none())
            .child(
                label(format!("#{}", self.channel_title()), p)
                    .bg(p.hover)
                    .text_color(p.strong)
                    .rounded(px(tokens::radius::CONTROL))
                    .px(px(6.))
                    .min_w_0(),
            )
            .when(self.destination.root.is_some(), |row| row.child(tag("Thread", p)));
        let mut rows = v_flex()
            .id("private-turns")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(inset))
            .pb(px(10.))
            .gap(px(16.));
        if chat.is_none_or(|c| c.entries.is_empty()) {
            let suggestions = [
                (
                    "Summarize",
                    "Summarize the discussion and list any unanswered questions.",
                ),
                (
                    "Draft a reply",
                    "Draft a short reply to the latest question. Return just the reply.",
                ),
            ];
            rows = rows.child(
                v_flex()
                    .gap(px(6.))
                    .items_start()
                    .flex_none()
                    .child(label("Ask about the recent messages here.", p))
                    .children(suggestions.into_iter().map(|(name, text)| {
                        action(name, name, p)
                            .border_1()
                            .border_color(p.control_ring(false))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.nexus.input.update(cx, |input, cx| {
                                    input.insert(text, w, cx);
                                    input.focus(w, cx);
                                });
                                cx.notify();
                            }))
                    })),
            );
        }
        if let Some(chat) = chat {
            for (index, item) in chat.entries.iter().enumerate() {
                let mut turn = v_flex()
                    .id(("private-turn", index))
                    .gap(px(8.))
                    .w_full()
                    .min_w_0()
                    .flex_none();
                match item {
                    Entry::User(text) => {
                        turn = turn.items_end().child(
                            div()
                                .max_w_full()
                                .px(px(12.))
                                .py(px(9.))
                                .rounded(px(tokens::radius::CARD))
                                .bg(p.hover)
                                .child(text.clone()),
                        );
                    }
                    Entry::Agent(messages) => {
                        for (ix, message) in messages.iter().enumerate() {
                            let AgentMessage::Answer { text, model, .. } = message else {
                                continue;
                            };
                            let answer = text.clone();
                            let copy = text.clone();
                            let text = crate::external_link::message_markdown(
                                SharedString::from(format!("private-answer-{ix}")),
                                text.clone().into(),
                            )
                            .selectable(true);
                            turn = turn
                                .child(
                                    h_flex()
                                        .gap(px(7.))
                                        .child(
                                            crate::motion::breathing_mark(("private-mark", ix), 14., p.strong)
                                                .breathing(false),
                                        )
                                        .child(title("Nexus", p))
                                        .child(label(model.clone(), p)),
                                )
                                .child(div().w_full().min_w_0().child(crate::ui::prose::prose(text, p)))
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .when(
                                            self.writing.is_none()
                                                && self.pane(self.active_pane()).editor.edit.is_none(),
                                            |r| {
                                                r.child(
                                                    button(format!("insert-{ix}"), "Put in message box")
                                                        .bg(p.primary)
                                                        .text_color(p.primary_foreground)
                                                        .hover(move |s| s.bg(p.primary).opacity(0.86))
                                                        .focus_visible(move |s| s.shadow(vec![p.focus_ring()]))
                                                        .on_click(cx.listener(move |this, _, w, cx| {
                                                            this.insert_answer(&answer, w, cx)
                                                        })),
                                                )
                                            },
                                        )
                                        .child(
                                            action(format!("copy-{ix}"), "Copy", p).on_click(move |_, _, cx| {
                                                crate::ui::clipboard::write(copy.clone(), cx)
                                            }),
                                        ),
                                );
                        }
                    }
                    _ => continue,
                }
                rows = rows.child(turn);
            }
            if let Some(draft) = &chat.draft {
                rows = rows.child(div().w_full().flex_none().child(if draft.text.is_empty() {
                    draft.thinking_line().unwrap_or("Thinking…").to_owned()
                } else {
                    draft.text.clone()
                }));
            }
            if let Some(problem) = &chat.problem {
                rows = rows.child(
                    div()
                        .w_full()
                        .flex_none()
                        .text_color(p.destructive)
                        .child(format!("{} {}", problem.title, problem.detail)),
                );
            }
        }
        let input = self.nexus.input.read(cx).value().to_string();
        let too_long = input.chars().count() > 6000;
        let enabled = busy || (!input.trim().is_empty() && !too_long && !self.loading);
        let ask = v_flex()
            .mx(px(inset))
            .flex_none()
            .min_w_0()
            .p(px(8.))
            .gap(px(6.))
            .bg(p.hover)
            .rounded(px(18.))
            .border_1()
            .border_color(p.control_ring(false))
            .child(Textarea::new(&self.nexus.input).appearance(false))
            .child(
                h_flex()
                    .gap(px(6.))
                    .pl(px(6.))
                    .child(label(
                        if too_long {
                            "Limit your question to 6,000 characters."
                        } else {
                            "Private · Only you"
                        },
                        p,
                    ))
                    .child(div().flex_1())
                    .child(
                        crate::ui::buttons::focusable(h_flex().id("private-send"), p)
                            .aria_label(if busy { "Stop Nexus" } else { "Ask Nexus" })
                            .size(px(30.))
                            .rounded_full()
                            .justify_center()
                            .bg(p.primary)
                            .when(enabled, |b| b.cursor_pointer().hover(|s| s.opacity(0.85)))
                            .when(!enabled, |b| b.opacity(0.45))
                            .child(
                                glyph(
                                    if busy { Lucide::Square } else { Lucide::ArrowUp },
                                    p.primary_foreground,
                                )
                                .size(px(16.)),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if busy {
                                    this.stop_nexus(cx)
                                } else if enabled {
                                    this.ask_nexus(w, cx)
                                }
                            })),
                    ),
            );
        v_flex()
            .bg(p.background)
            .h_full()
            .min_w_0()
            .min_h_0()
            .gap(px(12.))
            .py(px(inset))
            .when(split, |s| {
                s.flex_none()
                    .w(px(layout.thread))
                    .border_l_1()
                    .border_color(p.control_ring(false))
            })
            .when(!split, |s| s.flex_1())
            .child(ctx.px(px(inset)))
            .child(rows)
            .child(ask)
            .when(!layout.compact, |s| {
                s.child(
                    label("Nothing posts until you send it.", p)
                        .mx(px(inset))
                        .text_size(px(11.)),
                )
            })
    }
}
