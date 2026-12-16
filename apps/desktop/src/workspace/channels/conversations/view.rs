use super::super::view::{action, button, title};
use super::{Channels, Destination, Mode};
use crate::{palette::Palette, tokens};
use gpui_kit::{
    component::{h_flex, input::Input, v_flex},
    prelude::*,
    *,
};

impl Channels {
    pub(in crate::workspace::channels) fn conversation_actions(&self, p: Palette, cx: &Context<Self>) -> Div {
        h_flex()
            .items_center()
            .justify_between()
            .flex_none()
            .child(
                action("find-message", "Search", p)
                    .debug_selector(|| "board-search".into())
                    .on_click(cx.listener(|this, _, w, cx| this.change_panel(Some(Mode::Search), w, cx))),
            )
            .when(self.directory.rooms.is_some(), |row| {
                row.child(
                    action("new-dm", "New DM", p)
                        .debug_selector(|| "board-new-dm".into())
                        .on_click(cx.listener(|this, _, w, cx| this.change_panel(Some(Mode::People), w, cx))),
                )
            })
    }

    pub(in crate::workspace::channels) fn conversation_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let panel = &self.conversations;
        let people = panel.mode == Some(Mode::People);
        let busy = panel.running.is_some();
        let label = if busy {
            "Working…"
        } else if people {
            "Open conversation"
        } else {
            "Search"
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(title(
                        if people {
                            "New direct message"
                        } else {
                            "Search messages"
                        },
                        p,
                    ))
                    .child(
                        action("back-to-board", "Back to channels", p)
                            .on_click(cx.listener(|this, _, w, cx| this.change_panel(None, w, cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(Input::new(&panel.input)))
                    .child(
                        button("submit-panel", label)
                            .bg(p.primary)
                            .text_color(p.primary_foreground)
                            .hover(|s| s.opacity(0.85))
                            .debug_selector(|| "board-submit-panel".into())
                            .on_click(cx.listener(|this, _, w, cx| this.submit_panel(w, cx))),
                    ),
            )
            .children(
                panel
                    .error
                    .clone()
                    .map(|text| div().text_color(p.status_failed).child(text)),
            )
            .child(if people {
                self.people_list(p, cx)
            } else {
                self.search_results(p, cx)
            })
    }

    fn people_list(&self, p: Palette, cx: &Context<Self>) -> Div {
        let Some(session) = &self.session else { return div() };
        let panel = &self.conversations;
        let filter = panel.input.read(cx).value().trim().to_lowercase();
        let selected = panel
            .selected
            .iter()
            .filter_map(|id| session.people.get(id))
            .cloned()
            .collect::<Vec<_>>();
        let mut rows = v_flex().id("dm-people").flex_1().min_h_0().overflow_y_scroll().gap_1();
        let mut count = 0;
        for (id, name) in &session.people {
            if !name.to_lowercase().contains(&filter) {
                continue;
            }
            count += 1;
            let checked = panel.selected.contains(id);
            let unavailable = panel.running.is_some() || (!checked && selected.len() == 2);
            let id = id.clone();
            rows = rows.child(
                action(format!("board-peer-{id}"), name.clone(), p)
                    .debug_selector(|| "board-peer".into())
                    .h(px(tokens::ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(checked, |row| row.bg(p.selected).text_color(p.strong).child("✓"))
                    .when(unavailable, |row| row.opacity(0.6).cursor_default())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let panel = &mut this.conversations;
                        if panel.running.is_some() {
                            return;
                        }
                        if let Some(i) = panel.selected.iter().position(|peer| peer == &id) {
                            panel.selected.remove(i);
                        } else if panel.selected.len() < 2 {
                            panel.selected.push(id.clone());
                        }
                        panel.error = None;
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .gap_2()
            .flex_1()
            .min_h_0()
            .child(div().text_color(p.secondary).child(if selected.is_empty() {
                "Choose one or two teammates.".to_string()
            } else {
                format!("To {}", selected.join(", "))
            }))
            .when(count == 0, |list| {
                list.child(if session.people.is_empty() {
                    "No teammates loaded. Reopen Channels after the team list loads."
                } else {
                    "No matching teammates."
                })
            })
            .child(rows)
    }

    fn search_results(&self, p: Palette, cx: &Context<Self>) -> Div {
        let panel = &self.conversations;
        let Some(results) = &panel.results else {
            return div()
                .text_color(p.secondary)
                .when(panel.running.is_none() && panel.error.is_none(), |row| {
                    row.child("Search channels and direct messages you can read.")
                });
        };
        let mut rows = v_flex()
            .id("board-matches")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .child(title("In this workspace", p))
            .when(results.messages.is_empty(), |rows| rows.child("No matching messages."));
        for message in &results.messages {
            let to = Destination {
                path: Some(message.channel.clone()),
                root: Some(message.re.clone().unwrap_or_else(|| message.id.clone())),
            };
            rows = rows.child(
                v_flex()
                    .id(SharedString::from(format!("match-{}", message.id)))
                    .debug_selector(|| "board-match".into())
                    .p_2()
                    .gap_1()
                    .flex_none()
                    .rounded(px(tokens::radius::CONTROL))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .child(title(self.path_label(&message.channel), p))
                    .child(div().truncate().child(message.text.clone()))
                    .on_click(cx.listener(move |this, _, w, cx| this.navigate(to.clone(), w, cx))),
            );
        }
        if let Some(slack) = &results.slack {
            rows = rows.child(title("From Slack", p));
            if slack.error.is_some() {
                rows = rows.child("Slack search is unavailable. Try again later.");
            } else if slack.matches.is_empty() {
                rows = rows.child("No matching Slack messages.");
            }
            for (i, hit) in slack.matches.iter().enumerate() {
                let Some(url) = hit.archive_url() else { continue };
                let channel = hit.channel_name.as_deref().unwrap_or(&hit.channel_id);
                rows = rows.child(
                    action(format!("slack-hit-{i}"), format!("#{channel} · {} ↗", hit.text), p)
                        .truncate()
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
        } else if self.link.status.as_ref().is_some_and(|s| !s.linked && !s.unlinking) {
            rows = rows.child(
                action("search-connect", "Connect Slack to search earlier messages", p).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.link.expanded = true;
                        cx.notify();
                    },
                )),
            );
        }
        v_flex().flex_1().min_h_0().child(rows)
    }
}
