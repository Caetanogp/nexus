use super::*;
use crate::ui::buttons::focusable;
use chrono::Local;
use gpui_kit::component::text::{TextView, TextViewStyle};

/// A code sample is part of the post. Leave room at its right for Copy without a
/// separate language toolbar above it, and allow long lines to wrap with the post.
fn post_text(text: TextView, p: Palette) -> TextView {
    let block = StyleRefinement::default()
        .pl(px(14.))
        .pr(px(40.))
        .py(px(10.))
        .rounded(px(tokens::radius::CARD))
        .border_1()
        .border_color(p.control_ring(false))
        .bg(if p.dark { p.sidebar } else { p.background })
        .font_family(tokens::CODE_FONT)
        .text_size(px(12.5))
        .line_height(px(20.5));
    let mut table = StyleRefinement::default();
    table.overflow.x = Some(Overflow::Scroll);
    crate::ui::prose::prose_without_actions(text, p)
        .stream_fade(false)
        .style(TextViewStyle::default().code_block(block).table(table))
        .code_block_actions(move |block, _, _| {
            let code = block.code();
            div().relative().size(px(0.)).child(
                tool("copy-code", Lucide::Copy, "Copy code", p)
                    .absolute()
                    .top(px(-3.))
                    .right(px(-3.))
                    .on_click(move |_, _, cx| crate::ui::clipboard::write(code.to_string(), cx)),
            )
        })
}

fn divider(text: String, new: bool, p: Palette) -> Div {
    let color = if new { p.strong } else { p.control_ring(false) };
    h_flex()
        .w_full()
        .flex_none()
        .pt(px(15.))
        .pb(px(8.))
        .gap(px(10.))
        .child(horizontal(p).bg(color))
        .child(label(text, p).when(new, |s| s.font_weight(FontWeight::MEDIUM).text_color(p.strong)))
        .child(horizontal(p).bg(color))
}

fn grouped(prev: &Message, next: &Message) -> bool {
    !prev.deleted
        && !next.deleted
        && prev.by.actor == next.by.actor
        && date_time(&next.created_at)
            .zip(date_time(&prev.created_at))
            .is_some_and(|(to, from)| {
                from.date_naive() == to.date_naive() && (0..300).contains(&(to - from).num_seconds())
            })
}

fn reply_text(n: u64) -> String {
    match n {
        0 => "Reply".to_owned(),
        1 => "1 reply".to_owned(),
        _ => format!("{n} replies"),
    }
}

impl Channels {
    pub(super) fn messages(&self, thread: bool, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let state = if thread { &self.replies } else { &self.timeline };
        let view = cx.weak_entity();
        let items = list(state.clone(), move |index, _, cx| {
            view.update(cx, |this, cx| {
                let row = |i: usize| {
                    if thread {
                        this.thread.get(i).map(|m| (m, None))
                    } else {
                        this.roots.get(i).map(|r| (&r.message, Some(r)))
                    }
                };
                let (m, root) = row(index)?;
                let previous = index.checked_sub(1).and_then(row).map(|(prev, _)| prev);
                let new = !thread && this.first_new.as_ref() == Some(&m.id);
                let today = date_time(&m.created_at).map(|dt| dt.date_naive());
                let yesterday = previous
                    .and_then(|prev| date_time(&prev.created_at))
                    .map(|dt| dt.date_naive());
                let line = if new {
                    Some(divider("New".into(), true, p))
                } else if thread && index == 1 {
                    Some(
                        h_flex()
                            .w_full()
                            .gap(px(12.))
                            .py(px(10.))
                            .child(label(reply_text(this.thread.len().saturating_sub(1) as u64), p))
                            .child(horizontal(p)),
                    )
                } else if thread && index == 0 {
                    None
                } else {
                    today
                        .filter(|_| today != yesterday)
                        .map(|d| divider(day(d, Local::now().date_naive()), false, p))
                };
                let compact =
                    line.is_none() && previous.is_some_and(|prev| grouped(prev, m)) && !this.requests_session(&m.text);
                let item = v_flex()
                    .w_full()
                    .when(thread && index == 0, |el| el.pt(px(8.)))
                    .children(line.map(|line| div().px(px(if width < 520. { 12. } else { 24. })).child(line)))
                    .child(this.message_row(m, root, width, p, cx, compact));
                Some(item.into_any_element())
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| div().into_any_element())
        });
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(items.size_full())
    }

    fn open_reply(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(
            Destination {
                path: self.destination.path.clone(),
                root: Some(id.to_owned()),
            },
            w,
            cx,
        );
        self.focus_current(w, cx);
    }

    fn thread_summary(&self, root: &ThreadSummary, width: f32, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let id = root.message.id.clone();
        let label = reply_text(root.replies);
        let mut row = focusable(h_flex().id("thread-summary"), p)
            .aria_label(format!("Open thread, {label}"))
            .debug_selector(|| "board-open-thread".into())
            .rounded(px(tokens::radius::CONTROL))
            .cursor_pointer()
            .max_w_full()
            .h(px(26.))
            .pr(px(7.))
            .gap(px(7.))
            .mt(px(6.))
            .text_size(px(12.5))
            .text_color(p.strong)
            .hover(move |s| s.bg(p.hover))
            .on_click(cx.listener(move |this, _, w, cx| this.open_reply(&id, w, cx)));
        if let Some(last) = &root.last {
            let faces = std::iter::once(&root.message)
                .filter(|m| m.by.actor != last.by.actor)
                .chain(std::iter::once(last))
                .map(|m| (self.author_name(m), m.by.actor.as_str()));
            row = row.child(stack(faces, 21., p));
        }
        row = row.child(div().flex_none().font_weight(FontWeight::MEDIUM).child(label));
        if let Some(last) = &root.last
            && width > 365.
        {
            let time = clock(&last.created_at);
            if !time.is_empty() {
                row = row.child(super::parts::label(format!("Last reply at {time}"), p));
            }
        }
        row
    }

    fn show_reactions(&mut self, id: &str, cx: &mut Context<Self>) {
        self.channel_box.editor.picker = None;
        self.reply_box.editor.picker = None;
        self.reacting = (self.reacting.as_deref() != Some(id)).then(|| id.to_owned());
        cx.notify();
    }

    fn reaction_row(&self, m: &Message, p: Palette, cx: &Context<Self>) -> Div {
        let mut row = h_flex().flex_wrap().gap(px(6.)).mt(px(7.)).max_w_full();
        for (name, ids) in &m.reactions {
            if ids.is_empty() {
                continue;
            }
            let mine = self.session.as_ref().is_some_and(|s| ids.contains(&s.actor));
            let mark = emoji_mark(name);
            let message = m.clone();
            let emoji = name.clone();
            let tip = if mine {
                format!("Remove {mark}")
            } else {
                format!("React with {mark}")
            };
            let image = feed::emoji_image(&self.directory.emoji, name)
                .map(|url| crate::workspace::logo::logo(url.to_owned(), 16.));
            let chip = focusable(h_flex().id(SharedString::from(format!("react-{name}"))), p)
                .aria_label(format!("{tip}, {}", ids.len()))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .h(px(26.))
                .max_w_full()
                .px(px(9.))
                .gap(px(5.))
                .cursor_pointer()
                .rounded_full()
                .bg(p.control_fill(false))
                .text_size(px(13.))
                .border_1()
                .border_color(transparent_black())
                .when(mine, |r| {
                    r.border_color(p.strong).bg(canvas_color(p)).text_color(p.strong)
                })
                .hover(move |s| s.bg(p.selected))
                .when(image.is_none(), |r| r.child(div().truncate().child(mark.to_string())))
                .children(image)
                .child(
                    div()
                        .font_family(tokens::CODE_FONT)
                        .text_size(px(11.5))
                        .child(ids.len().to_string()),
                )
                .on_click(cx.listener(move |this, _, w, cx| this.react(&message, emoji.clone(), w, cx)));
            row = row.child(chip);
        }
        let id = m.id.clone();
        row.child(
            tool("more-reactions", Lucide::FaceSlightlySmiling, "Add reaction", p)
                .rounded_full()
                .size(px(26.))
                .bg(p.control_fill(false))
                .on_click(cx.listener(move |this, _, _, cx| this.show_reactions(&id, cx))),
        )
    }

    fn reaction_options(&self, m: &Message, p: Palette, cx: &Context<Self>) -> Div {
        let mut bar = h_flex()
            .flex_wrap()
            .max_w_full()
            .gap(px(2.))
            .absolute()
            .right(px(8.))
            .top_0()
            .p(px(3.))
            .occlude()
            .rounded(px(tokens::ROW_RADIUS))
            .bg(p.pop)
            .shadow(p.pop_shadow(p.pop_ring()));
        for name in ["+1", "eyes", "tada", "heart", "rocket", "white_check_mark"] {
            let msg = m.clone();
            let mark = emoji_mark(name);
            let mine = self.session.as_ref().is_some_and(|s| {
                m.reactions
                    .get(reaction_key(m, name))
                    .is_some_and(|ids| ids.contains(&s.actor))
            });
            bar = bar.child(
                action(format!("pick-{name}"), mark, p)
                    .aria_label(format!("Toggle {mark}"))
                    .text_size(px(14.5))
                    .when(mine, |r| r.bg(p.selected))
                    .on_click(cx.listener(move |this, _, w, cx| this.react(&msg, name.into(), w, cx))),
            );
        }
        bar.child(
            tool("cancel-reaction", Lucide::X, "Close reactions", p).on_click(cx.listener(|this, _, _, cx| {
                this.reacting = None;
                cx.notify()
            })),
        )
    }

    fn hover_tools(
        &self,
        m: &Message,
        root: bool,
        width: f32,
        p: Palette,
        cx: &Context<Self>,
        group: SharedString,
    ) -> Stateful<Div> {
        let mine = self.session.as_ref().is_some_and(|s| m.by.actor == s.actor);
        let id = m.id.clone();
        let mut bar = h_flex()
            .id("message-tools")
            .absolute()
            .top(px(-10.))
            .right(px(18.))
            .h(px(32.))
            .px(px(3.))
            .gap(px(1.))
            .bg(p.pop)
            .shadow(p.pop_shadow(p.pop_ring()))
            .rounded(px(tokens::ROW_RADIUS))
            .occlude()
            .opacity(0.)
            .group_hover(group, |s| s.opacity(1.))
            .child(
                tool("react", Lucide::FaceSlightlySmiling, "Add reaction", p)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_reactions(&id, cx))),
            );
        if root {
            let id = m.id.clone();
            bar = bar.child(
                tool("reply", Lucide::Reply, "Reply in thread", p)
                    .when(width >= 480., |r| {
                        r.w_auto().gap(px(6.)).px(px(7.)).text_size(px(12.5)).child("Reply")
                    })
                    .debug_selector(|| "board-open-thread".into())
                    .on_click(cx.listener(move |this, _, w, cx| this.open_reply(&id, w, cx))),
            );
        }
        if !m.deleted {
            if !m.text.is_empty() {
                let body = self.readable(&m.text);
                if self.directory.room(&m.channel).is_none() && root {
                    let root_id = m.id.clone();
                    let from = format!("#{} · {}", self.directory.name(&m.channel), self.author_name(m));
                    let quote = body
                        .lines()
                        .map(|line| format!("> {line}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    bar = bar.child(rule(p)).child(
                        tool("start-session", Lucide::Play, "Start session with this message", p)
                            .when(width > 615., |r| {
                                r.w_auto()
                                    .gap(px(5.))
                                    .px(px(7.))
                                    .text_color(p.strong)
                                    .text_size(px(12.5))
                                    .child("Start session")
                            })
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if this.session_channel() {
                                    this.open_reply(&root_id, w, cx);
                                    this.prepare_session_request(&root_id, w, cx);
                                } else {
                                    this.leave(Leave::FromMessage(format!("{from}\n{quote}")), cx);
                                }
                            })),
                    );
                }
                bar = bar.child(
                    tool("copy-message", Lucide::Copy, "Copy message", p)
                        .on_click(move |_, _, cx| crate::ui::clipboard::write(body.clone(), cx)),
                );
            }
            if mine {
                let pane = if root { Pane::Channel } else { Pane::Thread };
                let edit = m.clone();
                let remove = m.clone();
                bar = bar
                    .child(rule(p))
                    .child(
                        tool("edit", Lucide::Pencil, "Edit message", p)
                            .on_click(cx.listener(move |this, _, w, cx| this.edit(pane, &edit, w, cx))),
                    )
                    .child(tool("delete", Lucide::Trash, "Delete message", p).on_click(cx.listener(
                        move |this, _, w, cx| {
                            if this.deleting.is_none() {
                                this.remove(&remove, w, cx)
                            }
                        },
                    )));
            }
        }
        bar
    }

    fn attachment_row(&self, file: &nexus_board_client::Attachment, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let busy = self.download.as_ref().is_some_and(|job| job.id == file.id);
        let name = download::save_name(&file.name).to_owned();
        let details = if busy {
            "Downloading…".to_owned()
        } else {
            crate::ui::format::file_size(file.size)
        };
        let attachment = file.clone();
        focusable(h_flex().id(SharedString::from(format!("file-{}", file.id))), p)
            .aria_label(format!("Download {name}"))
            .debug_selector(|| "board-download".into())
            .mt(px(8.))
            .px(px(12.))
            .py(px(8.))
            .gap(px(10.))
            .w_full()
            .max_w(px(460.))
            .rounded(px(tokens::radius::CARD))
            .border_1()
            .border_color(p.control_ring(false))
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .child(glyph(Lucide::FileText, p.icon).size(px(17.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .child(label(details, p).font_family(tokens::CODE_FONT).text_size(px(11.))),
            )
            .child(glyph(Lucide::Download, p.icon))
            .on_click(cx.listener(move |this, _, _, cx| this.download(attachment.clone(), cx)))
    }

    fn message_row(
        &self,
        m: &Message,
        root: Option<&ThreadSummary>,
        width: f32,
        p: Palette,
        cx: &Context<Self>,
        compact: bool,
    ) -> Stateful<Div> {
        // Only a receipt identified by the service gets the Nexus mark. A
        // member-supplied profile name alone never proves a session started.
        let receipt = m.by.profile.as_deref() == Some("nexus")
            && m.re
                .as_ref()
                .and_then(|root| self.sessions.links.get(root))
                .and_then(|link| link.card.as_ref())
                == Some(&m.id);
        let accepted = root.is_none()
            && !m.deleted
            && m.edited_at.is_none()
            && m.re.as_ref().and_then(|id| self.sessions.acknowledged.get(id)) == Some(&m.id);
        let name = self.author_name(m);
        let bot = is_bot(m);
        let group = SharedString::from(format!("{}-{}", if root.is_some() { "root" } else { "reply" }, m.id));
        let face = if width < 345. { 25. } else { 32. };
        let head = h_flex()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .h(px(20.))
            .child(
                div()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.strong)
                    .child(name.to_string())
                    .id("author-name")
                    .when(!bot, |el| self.profile_trigger(el, m, cx).hover(|s| s.underline())),
            )
            .when(bot && !receipt, |h| {
                h.child(tag("bot", p)).when(width >= 510., |h| {
                    let owner =
                        m.by.principal
                            .strip_prefix("nexus:user:")
                            .and_then(|id| self.session.as_ref()?.handles.get(id));
                    h.when_some(owner, |h, owner| {
                        h.child(
                            tag(format!("agent of @{owner}"), p)
                                .bg(canvas_color(p))
                                .border_1()
                                .border_color(p.control_ring(false))
                                .max_w(relative(0.5))
                                .truncate(),
                        )
                    })
                })
            })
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
                label(clock(&m.created_at), p)
                    .flex_none()
                    .font_family(tokens::CODE_FONT)
                    .text_size(px(11.)),
            )
            .when(m.edited_at.is_some(), |h| h.child(label("Edited", p)))
            .when(accepted, |h| h.child(label("Sent to Nexus", p).text_size(px(11.5))))
            .when(receipt, |h| {
                h.when_some(self.sessions.target.repo.clone(), |h, repo| {
                    h.child(label(repo, p).min_w_0().text_size(px(11.5)))
                })
            });
        let mut content = v_flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(px(1.))
            .when(!compact, |el| el.child(head));
        if m.deleted {
            content = content.child(label("Message deleted", p));
        } else {
            if !m.text.is_empty() {
                let text =
                    crate::external_link::message_markdown("body", self.markdown(&m.text, p).into()).selectable(true);
                content = content.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .max_w_full()
                        .text_size(px(15.))
                        .line_height(px(22.))
                        .child(post_text(text, p)),
                );
            }
            content = content.children(m.attachments.iter().map(|file| self.attachment_row(file, p, cx)));
            if !m.reactions.is_empty() {
                content = content.child(self.reaction_row(m, p, cx));
            }
            if self.deleting.as_ref() == Some(&m.id) {
                let remove = m.clone();
                content = content.child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .mt(px(5.))
                        .child(label("Delete this message?", p))
                        .child(
                            action("cancel-delete", "Cancel", p).on_click(cx.listener(|this, _, _, cx| {
                                this.deleting = None;
                                cx.notify()
                            })),
                        )
                        .child(
                            action("confirm-delete", "Delete", p)
                                .text_color(p.destructive)
                                .on_click(cx.listener(move |this, _, w, cx| this.remove(&remove, w, cx))),
                        ),
                );
            }
        }
        if let Some(root) = root
            && root.replies > 0
        {
            content = content.child(self.thread_summary(root, width, p, cx));
        }
        let row = h_flex()
            .id(group.clone())
            .group(group.clone())
            .relative()
            .items_start()
            .w_full()
            .px(px(if width < 520. { 12. } else { 24. }))
            .py(px(if compact { 2. } else { 8. }))
            .gap(px(if width < 420. { 8. } else { 12. }))
            .hover(move |s| s.bg(p.hover))
            .when(!compact && !receipt, |r| {
                r.child(
                    avatar(name, &m.by.actor, bot, face, p)
                        .id("author-avatar")
                        .when(!bot, |el| self.profile_trigger(el, m, cx)),
                )
            })
            .when(!compact && receipt, |r| {
                r.child(
                    h_flex()
                        .size(px(face))
                        .flex_none()
                        .justify_center()
                        .rounded(px(tokens::ROW_RADIUS))
                        .bg(p.primary)
                        .child(
                            crate::motion::breathing_mark("board-session-receipt", face * 0.65, p.primary_foreground)
                                .breathing(false),
                        ),
                )
            })
            .when(compact, |r| {
                r.child(
                    label(clock(&m.created_at), p)
                        .w(px(face))
                        .flex_none()
                        .text_size(px(10.))
                        .opacity(0.)
                        .group_hover(group.clone(), |s| s.opacity(1.)),
                )
            })
            .child(content);
        row.when(!m.deleted, |row| {
            if self.reacting.as_ref() == Some(&m.id) {
                row.child(self.reaction_options(m, p, cx))
            } else {
                row.child(self.hover_tools(m, root.is_some(), width, p, cx, group))
            }
        })
    }
}
