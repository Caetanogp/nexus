use super::*;
use crate::{palette::Palette, workspace::glass::FloatingGround};
use gpui_kit::component::{h_flex, input::Textarea, v_flex};

pub(super) fn button(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id.into())
        .cursor_pointer()
        .rounded(px(crate::tokens::radius::CONTROL))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(12.))
        .child(text.into())
}

pub(super) fn action(id: impl Into<SharedString>, text: impl Into<SharedString>, p: Palette) -> Stateful<Div> {
    button(id, text).text_color(p.secondary).hover(move |s| s.bg(p.hover))
}

pub(super) fn title(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_color(p.strong)
        .font_weight(FontWeight::SEMIBOLD)
        .truncate()
        .child(text.into())
}

fn author(message: &Message) -> String {
    message
        .author
        .as_ref()
        .map(|a| a.name.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| message.by.actor.clone())
}

impl Channels {
    fn sidebar(&self, p: Palette, cx: &Context<Self>) -> Div {
        let view = cx.weak_entity();
        let selected = self
            .directory
            .channels
            .iter()
            .position(|c| Some(&c.path) == self.destination.path.as_ref());
        let nested = self.roots.iter().filter(|root| root.replies > 0).count();
        let channels = uniform_list(
            "board-paths",
            self.directory.channels.len() + nested,
            move |range, _, cx| {
                view.update(cx, |this, cx| {
                    range
                        .filter_map(|i| {
                            let row = tree_row(i, selected, nested);
                            let index = match row {
                                Row::Channel(index) => index,
                                Row::Thread(index) => {
                                    let root = &this.roots.iter().filter(|r| r.replies > 0).nth(index)?.message;
                                    let id = root.id.clone();
                                    let selected = this.destination.root.as_ref() == Some(&id);
                                    let text = if root.deleted {
                                        "Message deleted"
                                    } else if root.text.is_empty() {
                                        "Attachment"
                                    } else {
                                        root.text.lines().next().unwrap_or_default()
                                    };
                                    return Some(
                                        action(format!("path-{i}"), format!("↳ {text}"), p)
                                            .w_full()
                                            .pl(px(20.))
                                            .truncate()
                                            .when(selected, |r| r.bg(p.selected))
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                this.navigate(
                                                    Destination {
                                                        path: this.destination.path.clone(),
                                                        root: Some(id.clone()),
                                                    },
                                                    w,
                                                    cx,
                                                )
                                            })),
                                    );
                                }
                            };
                            let path = this.directory.channels.get(index)?.path.clone();
                            let selected = this.destination.path.as_ref() == Some(&path);
                            let label = this.path_label(&path);
                            Some(
                                action(format!("path-{i}"), label, p)
                                    .w_full()
                                    .truncate()
                                    .when(selected, |r| r.bg(p.selected))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.navigate(
                                            Destination {
                                                path: Some(path.clone()),
                                                root: None,
                                            },
                                            window,
                                            cx,
                                        )
                                    })),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
            },
        );
        v_flex()
            .w(px(crate::tokens::SIDEBAR))
            .h_full()
            .p(px(10.))
            .gap(px(8.))
            .border_r_1()
            .border_color(p.border)
            .child(title(
                self.session.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
                p,
            ))
            .child(self.conversation_actions(p, cx))
            .child(
                h_flex().justify_between().child("Channels").child(
                    action("refresh-board", "Refresh", p)
                        .debug_selector(|| "board-refresh".into())
                        .on_click(cx.listener(|this, _, w, cx| this.reload_directory(w, cx))),
                ),
            )
            .child(channels.flex_1().min_h(px(0.)))
    }

    fn messages(&self, thread: bool, p: Palette, cx: &Context<Self>) -> Div {
        let state = if thread { &self.replies } else { &self.timeline };
        let view = cx.weak_entity();
        let items = list(state.clone(), move |index, _, cx| {
            view.update(cx, |this, cx| {
                let row = if thread {
                    this.thread.get(index).map(|m| (m, None))
                } else {
                    this.roots.get(index).map(|t| (&t.message, Some(t.replies)))
                };
                row.map(|(m, n)| this.message(m, n, p, cx).into_any_element())
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| div().into_any_element())
        });
        div().flex_1().min_h(px(0.)).child(items.size_full())
    }

    fn message(&self, m: &Message, count: Option<u64>, p: Palette, cx: &Context<Self>) -> Div {
        let mine = self.session.as_ref().is_some_and(|s| m.by.actor == s.actor);
        let key = format!("{}-{}", if count.is_some() { "root" } else { "reply" }, m.id);
        let mut actions = h_flex().flex_wrap().gap(px(2.));
        if let Some(n) = count {
            let root = m.id.clone();
            actions = actions.child(
                action(
                    format!("{key}-reply"),
                    match n {
                        0 => "Reply".into(),
                        1 => "1 reply".into(),
                        _ => format!("{n} replies"),
                    },
                    p,
                )
                .debug_selector(|| "board-open-thread".into())
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.navigate(
                        Destination {
                            path: this.destination.path.clone(),
                            root: Some(root.clone()),
                        },
                        w,
                        cx,
                    )
                })),
            );
        }
        if !m.deleted {
            for emoji in m
                .reactions
                .keys()
                .map(String::as_str)
                .chain(["+1", "eyes"].into_iter().filter(|e| !m.reactions.contains_key(*e)))
            {
                let mark = match emoji {
                    "+1" => "👍",
                    "eyes" => "👀",
                    other => other,
                };
                let label = match m.reactions.get(emoji) {
                    Some(ids) => format!("{mark} {}", ids.len()),
                    None => mark.to_string(),
                };
                let message = m.clone();
                let emoji = emoji.to_string();
                actions = actions.child(
                    action(format!("{key}-react-{emoji}"), label, p)
                        .on_click(cx.listener(move |this, _, w, cx| this.react(&message, emoji.clone(), w, cx))),
                );
            }
            if mine {
                let edit = m.clone();
                let remove = m.clone();
                let confirm = self.editor.delete.as_ref() == Some(&m.id);
                actions = actions
                    .child(
                        action(format!("{key}-edit"), "Edit", p)
                            .on_click(cx.listener(move |this, _, w, cx| this.edit(&edit, w, cx))),
                    )
                    .child(
                        action(
                            format!("{key}-delete"),
                            if confirm { "Confirm delete" } else { "Delete" },
                            p,
                        )
                        .on_click(cx.listener(move |this, _, w, cx| this.remove(&remove, w, cx))),
                    )
                    .when(confirm, |a| {
                        a.child(
                            action(format!("{key}-cancel"), "Cancel", p).on_click(cx.listener(|this, _, _, cx| {
                                this.editor.delete = None;
                                cx.notify()
                            })),
                        )
                    });
            }
        }
        v_flex()
            .w_full()
            .px(px(16.))
            .py(px(8.))
            .gap(px(4.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(title(author(m), p))
                    .when(m.by.actor.starts_with("slack:user:"), |h| {
                        h.children(crate::assets::connector("Slack").map(|(path, color)| {
                            svg()
                                .path(path)
                                .size(px(14.))
                                .flex_none()
                                .text_color(color.unwrap_or(p.muted))
                        }))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.faint)
                            .truncate()
                            .child(m.created_at.clone()),
                    )
                    .when(m.edited_at.is_some(), |h| h.child("Edited")),
            )
            .child(if m.deleted {
                "Message deleted".to_owned()
            } else {
                m.text.clone()
            })
            .children(m.attachments.iter().map(|file| {
                let name = download::save_name(&file.name);
                let busy = self.download.as_ref().is_some_and(|job| job.id == file.id);
                let label = if busy {
                    format!("Downloading {name}…")
                } else {
                    format!("Download {name}")
                };
                let attachment = file.clone();
                action(format!("{key}-file-{}", file.id), label, p)
                    .debug_selector(|| "board-download".into())
                    .truncate()
                    .when(self.download.is_some(), |row| row.cursor_default().opacity(0.6))
                    .on_click(cx.listener(move |this, _, _, cx| this.download(attachment.clone(), cx)))
            }))
            .child(actions)
    }

    fn panel(&self, thread: bool, p: Palette, cx: &Context<Self>) -> Div {
        let path = self.destination.path.as_deref().unwrap_or_default();
        let name = if thread {
            "Thread".to_string()
        } else {
            self.path_label(path)
        };
        let history = self
            .directory
            .slack
            .as_ref()
            .and_then(|s| s.history_url(path))
            .filter(|_| !thread);
        v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .when(thread, |s| s.border_l_1().border_color(p.border))
            .child(
                h_flex()
                    .justify_between()
                    .px(px(16.))
                    .h(px(42.))
                    .border_b_1()
                    .border_color(p.border)
                    .child(title(name, p))
                    .when(thread, |h| {
                        h.child(
                            action("thread-close", "Close thread", p).on_click(cx.listener(|this, _, w, cx| {
                                this.navigate(
                                    Destination {
                                        path: this.destination.path.clone(),
                                        root: None,
                                    },
                                    w,
                                    cx,
                                )
                            })),
                        )
                    }),
            )
            .when(!thread, |column| {
                column.children(self.directory.room(path).map(|room| {
                    let note = if room.synced {
                        "Direct message synced with Slack"
                    } else {
                        room.note
                            .as_deref()
                            .unwrap_or("Only the participants can see this conversation in Nexus.")
                    };
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(p.secondary)
                        .child(note.to_string())
                }))
            })
            .children(history.map(|url| {
                action("history", "Open earlier messages in Slack ↗", p).on_click(move |_, _, cx| cx.open_url(&url))
            }))
            .when(
                !thread && !self.loading && self.roots.is_empty() && self.problem.is_none(),
                |s| s.child(div().p(px(16.)).text_color(p.muted).child("No messages yet.")),
            )
            .child(self.messages(thread, p, cx))
            .when(thread == self.destination.root.is_some(), |s| {
                s.child(self.composer(p, cx))
            })
    }

    fn picker(&self, picker: char, p: Palette, cx: &Context<Self>) -> Div {
        let mut choices = Vec::new();
        if picker == '@' {
            for m in self.roots.iter().map(|r| &r.message).chain(&self.thread) {
                if let Some(a) = &m.author {
                    let name = format!("@{}", a.handle);
                    if !choices.contains(&name) {
                        choices.push(name)
                    }
                }
            }
        } else {
            choices.extend(["👍", "👀", "❤️", "🎉", "✅", "🙂"].map(String::from));
            choices.extend(self.directory.emoji.keys().map(|k| format!(":{k}:")));
        }
        let view = cx.weak_entity();
        let list = uniform_list("board-picker", choices.len(), move |range, _, cx| {
            view.update(cx, |this, cx| {
                range
                    .filter_map(|i| {
                        let label = choices.get(i)?.clone();
                        let image = feed::emoji_image(&this.directory.emoji, label.trim_matches(':'))
                            .map(|url| crate::workspace::logo::logo(url.to_owned(), 16.));
                        Some(
                            action(format!("pick-{i}"), label.clone(), p)
                                .flex()
                                .gap(px(6.))
                                .items_center()
                                .h(px(26.))
                                .children(image)
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if this.writing.is_none() {
                                        this.input.update(cx, |s, cx| {
                                            s.insert(format!("{label} "), w, cx);
                                            s.focus(w, cx)
                                        });
                                        this.editor.picker = None;
                                        cx.notify()
                                    }
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        });
        div().h(px(104.)).child(list.size_full())
    }

    fn composer(&self, p: Palette, cx: &Context<Self>) -> Div {
        let busy = self.writing.is_some();
        let editing = self.editor.edit.is_some();
        let mut bar = h_flex().flex_wrap().gap(px(2.));
        for (label, mark) in [("Bold", "**"), ("Italic", "_"), ("Code", "`")] {
            bar = bar.child(action(label, label, p).on_click(cx.listener(move |this, _, w, cx| {
                if this.writing.is_none() {
                    this.input.update(cx, |s, cx| {
                        s.replace(format!("{mark}{}{mark}", s.selected_value()), w, cx);
                        s.focus(w, cx)
                    })
                }
            })));
        }
        for (label, picker) in [("@ Mention", '@'), ("Emoji", ':')] {
            bar = bar.child(action(label, label, p).on_click(cx.listener(move |this, _, _, cx| {
                this.editor.picker = (this.editor.picker != Some(picker)).then_some(picker);
                cx.notify()
            })));
        }
        bar = bar
            .when(!editing, |h| {
                h.child(
                    action("attach", "Attach", p)
                        .debug_selector(|| "board-attach".into())
                        .on_click(cx.listener(|this, _, w, cx| this.attach(w, cx))),
                )
            })
            .when(editing, |h| {
                h.child(
                    action("cancel-edit", "Cancel edit", p).on_click(cx.listener(|this, _, w, cx| {
                        if this.writing.is_none() {
                            this.restore_draft(w, cx)
                        }
                    })),
                )
            })
            .child(
                button(
                    "send",
                    if busy {
                        "Working…"
                    } else if editing {
                        "Save"
                    } else if self.destination.root.is_some() {
                        "Reply"
                    } else {
                        "Send"
                    },
                )
                .debug_selector(|| "board-send".into())
                .bg(p.primary)
                .text_color(p.primary_foreground)
                .hover(|s| s.opacity(0.85))
                .on_click(cx.listener(|this, _, w, cx| this.send(w, cx))),
            );
        v_flex()
            .m(px(12.))
            .p(px(8.))
            .gap(px(6.))
            .rounded(px(crate::tokens::radius::CARD))
            .border_1()
            .border_color(p.border)
            .flex_none()
            .children(self.editor.picker.map(|picker| self.picker(picker, p, cx)))
            .child(Textarea::new(&self.input).appearance(false).disabled(busy))
            .children(self.editor.draft.files.iter().enumerate().map(|(i, file)| {
                action(format!("remove-file-{i}"), format!("{} ×", file.name), p).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.writing.is_none() && i < this.editor.draft.files.len() {
                            this.editor.draft.files.remove(i);
                            cx.notify()
                        }
                    },
                ))
            }))
            .children(
                self.editor
                    .problem
                    .clone()
                    .map(|e| div().text_color(p.status_failed).child(e)),
            )
            .child(bar)
    }
}

impl Render for Channels {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::pages::palette(cx);
        let panel = v_flex()
            .id("board")
            .occlude()
            .w(relative(0.96))
            .h(relative(0.9))
            .floating_ground(crate::tokens::radius::MODAL, p.pop, false, &p)
            .text_size(px(14.))
            .text_color(p.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(12.))
                    .h(px(40.))
                    .flex_none()
                    .border_b_1()
                    .border_color(p.border)
                    .justify_between()
                    .child(title("Channels", p))
                    .when(self.loading, |h| h.child("Loading…"))
                    .children(
                        self.problem
                            .clone()
                            .map(|error| div().truncate().text_color(p.status_failed).child(error)),
                    )
                    .when(self.problem.is_some(), |h| {
                        h.child(action("retry", "Retry", p).on_click(cx.listener(|this, _, w, cx| this.refresh(w, cx))))
                    })
                    .child(action("channels-close", "Close", p).on_click(cx.listener(|_, _, _, cx| cx.emit(Close)))),
            );
        let panel = if self.session.is_none() {
            panel.child("Sign in and check the configured Board URL.")
        } else if self.link.expanded {
            panel.child(self.slack_settings(p, cx))
        } else {
            panel.children(self.slack_banner(p, cx)).child(
                h_flex()
                    .flex_1()
                    .min_h(px(0.))
                    .child(self.sidebar(p, cx))
                    .when(self.conversations.mode.is_some(), |s| {
                        s.child(self.conversation_panel(p, cx))
                    })
                    .when(
                        self.conversations.mode.is_none() && self.destination.path.is_some(),
                        |s| s.child(self.panel(false, p, cx)),
                    )
                    .when(
                        self.conversations.mode.is_none() && self.destination.root.is_some(),
                        |s| s.child(self.panel(true, p, cx)),
                    )
                    .when(
                        self.conversations.mode.is_none()
                            && self.destination.path.is_none()
                            && !self.loading
                            && self.problem.is_none(),
                        |s| {
                            s.child(
                                action("start-general", "Start #general with a public message", p)
                                    .debug_selector(|| "board-start".into())
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.directory.channels.push(nexus_board_client::Channel {
                                            path: "general".into(),
                                            messages: None,
                                            threads: None,
                                        });
                                        this.destination.path = Some("general".into());
                                        this.restore_draft(w, cx);
                                    })),
                            )
                        },
                    ),
            )
        };
        div()
            .id("channels-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(p.scrim)
            .flex()
            .items_center()
            .justify_center()
            .child(panel)
    }
}

#[derive(Debug, PartialEq)]
enum Row {
    Channel(usize),
    Thread(usize),
}

fn tree_row(i: usize, selected: Option<usize>, nested: usize) -> Row {
    match selected {
        Some(index) if i > index && i <= index + nested => Row::Thread(i - index - 1),
        Some(index) if i > index => Row::Channel(i - nested),
        _ => Row::Channel(i),
    }
}

#[cfg(test)]
mod tests {
    use super::{Channels, Row, tree_row};
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn the_composer_builds_in_channel_and_thread_modes(cx: &mut TestAppContext) {
        super::super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|window, cx| Channels::new(None, window, cx));
        board.update(cx, |board, cx| {
            board.destination.path = Some("general".into());
            for root in [None, Some("1".into())] {
                board.destination.root = root;
                let _composer = board.composer(crate::pages::palette(cx), cx);
            }
        });
    }

    #[test]
    fn only_expand_the_selected_channel() {
        assert_eq!(tree_row(0, Some(1), 2), Row::Channel(0));
        assert_eq!(tree_row(1, Some(1), 2), Row::Channel(1));
        assert_eq!(tree_row(2, Some(1), 2), Row::Thread(0));
        assert_eq!(tree_row(3, Some(1), 2), Row::Thread(1));
        assert_eq!(tree_row(4, Some(1), 2), Row::Channel(2));
        assert_eq!(tree_row(2, Some(1), 0), Row::Channel(2));
    }
}
