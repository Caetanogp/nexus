use super::*;

impl Channels {
    fn recent_people(&self, p: Palette) -> Div {
        let mut people = Vec::new();
        let mut ids = std::collections::HashSet::new();
        for entry in self.roots.iter().rev() {
            for m in entry.last.iter().chain(std::iter::once(&entry.message)) {
                if !m.deleted && !is_bot(m) && ids.insert(&m.by.actor) {
                    people.push((self.author_name(m), m.by.actor.as_str()));
                }
            }
        }
        let count = people.len();
        h_flex().flex_none().gap(px(8.)).when(count > 0, |row| {
            let names = people
                .iter()
                .take(8)
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ");
            row.child(
                h_flex()
                    .id("recent-authors")
                    .gap(px(7.))
                    .rounded(px(tokens::ROW_RADIUS))
                    .px(px(6.))
                    .py(px(3.))
                    .aria_label(format!("{count} recent contributors"))
                    .tooltip(move |w, cx| Tooltip::new(format!("Recent contributors · {names}")).build(w, cx))
                    .child(stack(people.into_iter(), 20., p))
                    .child(label(count.to_string(), p).font_family(tokens::CODE_FONT)),
            )
        })
    }

    pub(super) fn heading(&self, layout: Layout, p: Palette, cx: &Context<Self>) -> Div {
        let row = h_flex().size_full().min_w_0().overflow_hidden();
        if self.link.expanded || self.conversations.mode.is_some() {
            let name = if self.link.expanded {
                "Connections"
            } else if self.conversations.mode == Some(Mode::People) {
                "New direct message"
            } else if self.conversations.mode == Some(Mode::Channel) {
                "Create channel"
            } else if self.conversations.mode == Some(Mode::Profile) {
                "Profile"
            } else {
                "Search messages"
            };
            return row.px(px(20.)).child(title(name, p)).child(div().flex_1()).child(
                tool("back-to-board", Lucide::X, "Back to Board", p)
                    .on_click(cx.listener(|this, _, w, cx| this.escape(w, cx))),
            );
        }
        let thread = self.destination.root.is_some();
        let split = layout.thread > 0.;
        let show_main = split || (!thread && !self.nexus.open);
        let mut row = row;
        if show_main {
            row = row.child(self.channel_head(layout.pane, p, cx));
        }
        if self.nexus.open || thread {
            let mut side = h_flex()
                .h_full()
                .min_w_0()
                .gap(px(8.))
                .px(px(14.))
                .when(!split, |s| s.flex_1())
                .when(split, |s| {
                    s.w(px(layout.thread))
                        .flex_none()
                        .border_l_1()
                        .border_color(p.control_ring(false))
                });
            let private = self.nexus.open;
            let side_width = if split { layout.thread } else { layout.pane };
            let close = tool(
                if private { "nexus-close" } else { "thread-close" },
                if split { Lucide::X } else { Lucide::ArrowLeft },
                if private { "Close Nexus" } else { "Back to channel" },
                p,
            )
            .debug_selector(move || {
                if private {
                    "board-close-nexus".into()
                } else {
                    "board-close-thread".into()
                }
            })
            .on_click(cx.listener(move |this, _, w, cx| {
                if private {
                    this.toggle_nexus(w, cx)
                } else {
                    this.close_thread(w, cx)
                }
            }));
            let mut close = Some(close);
            if !split {
                side = side.children(close.take());
            }
            side = if private {
                side.child(crate::motion::breathing_mark("nexus-private-mark", 16., p.strong).breathing(false))
                    .child(title("Nexus", p))
                    .child(tag("Only you", p))
            } else {
                side.child(title("Thread", p).flex_none())
                    .when(split || side_width >= 410., |h| {
                        h.child(rule(p)).child(label(self.channel_title(), p).min_w_0())
                    })
                    .when(!split && side_width >= 274. && self.agent_available(), |h| {
                        h.child(self.nexus_button(if side_width < 420. { 0. } else { side_width }, p, cx))
                    })
            };
            side = side.child(div().flex_1());
            if !private && let Some(root) = self.destination.root.as_ref() {
                if self.sessions.pending.contains_key(root) {
                    side = side.child(label("Asking Nexus…", p));
                } else if let Some(link) = self.sessions.links.get(root) {
                    if self.sessions.target.sample {
                        side = side.child(tag(if side_width < 240. { "Sample" } else { "Local sample" }, p));
                    } else if let Some(id) = link.id.clone().filter(|id| nexus_client::sessions::valid_id(id)) {
                        side = side.child(
                            action(
                                "board-open-session",
                                if side_width < 240. { "Session" } else { "Open session" },
                                p,
                            )
                            .border_1()
                            .border_color(p.control_ring(false))
                            .flex_none()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.leave(Leave::OpenSession(id.clone()), cx)),
                            ),
                        );
                    } else {
                        side = side.child(label("Session", p));
                    }
                }
            }
            row = row.child(side.children(close));
        }
        row
    }

    fn channel_head(&self, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let path = self.destination.path.as_deref().unwrap_or_default();
        let room = self.directory.room(path);
        let history = self.directory.slack.as_ref().and_then(|s| s.history_url(path));
        let sign = if room.is_some() { Lucide::Lock } else { Lucide::Hash };
        let title_text = if self.nexus.open && self.destination.root.is_some() {
            format!("{}  ·  Thread", self.channel_title())
        } else {
            self.channel_title()
        };
        let mut head = h_flex()
            .min_w_0()
            .h_full()
            .flex_1()
            .pl(px(if width >= 520. { 24. } else { 12. }))
            .pr(px(if width >= 520. { 16. } else { 5. }))
            .gap(px(if width >= 360. { 8. } else { 4. }))
            .when(
                !path.is_empty() && (room.is_some() || history.is_none() || width >= 190.),
                |r| r.child(glyph(sign, p.icon).size(px(17.)).flex_none()),
            )
            .child(
                title(title_text, p)
                    .min_w_0()
                    .max_w(relative(0.46))
                    .text_size(px(15.5))
                    .font_weight(FontWeight::MEDIUM),
            )
            .when(width > 520. && !path.is_empty(), |r| {
                r.child(tag(if room.is_some() { "Private" } else { "Workspace" }, p))
            })
            .when(width > 715. && !path.is_empty(), |r| {
                let context = if let Some(room) = room {
                    format!("{} participants", room.members.len())
                } else {
                    self.session.as_ref().map(|s| s.name.clone()).unwrap_or_default()
                };
                r.child(rule(p).mx(px(4.)))
                    .child(label(context, p).text_size(px(13.)).min_w_0())
            })
            .child(div().flex_1())
            .when(width > 730. && room.is_none(), |r| {
                r.child(self.recent_people(p).mr(px(4.)))
            })
            .child(
                tool("channel-search", Lucide::Search, "Search messages", p)
                    .debug_selector(|| "board-search".into())
                    .on_click(cx.listener(|this, _, w, cx| this.change_panel(Some(Mode::Search), w, cx))),
            );
        if let Some(url) = history {
            head = head.child(
                tool("history", Lucide::SquareArrowOutUpRight, "Open earlier messages", p)
                    .on_click(move |_, _, cx| crate::external_link::open(&url, cx)),
            );
        }
        head.when(self.agent_available() && !self.nexus.open, |r| {
            r.child(self.nexus_button(width, p, cx))
        })
    }

    fn nexus_button(&self, width: f32, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        crate::ui::buttons::focusable(h_flex().id("board-nexus"), p)
            .flex_none()
            .h(px(30.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(tokens::ROW_RADIUS))
            .border_1()
            .border_color(p.control_ring(false))
            .cursor_pointer()
            .hover(move |r| r.bg(p.hover))
            .aria_label("Ask Nexus privately")
            .debug_selector(|| "board-nexus".into())
            .tooltip(|w, cx| Tooltip::new("Ask Nexus privately").build(w, cx))
            .child(crate::motion::breathing_mark("board-nexus-mark", 14., p.strong).breathing(false))
            .when(width >= 345., |r| {
                r.child(
                    label("Nexus", p)
                        .text_color(p.strong)
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(13.)),
                )
            })
            .when(width >= 445., |r| {
                r.child(label(if cfg!(target_os = "macos") { "⌘ J" } else { "Ctrl J" }, p).text_size(px(11.)))
            })
            .on_click(cx.listener(|this, _, w, cx| this.toggle_nexus(w, cx)))
    }

    pub(super) fn panel(&self, thread: bool, layout: Layout, p: Palette, cx: &Context<Self>) -> Div {
        let split = thread && !self.nexus.open && layout.thread > 0.;
        let width = if split { layout.thread } else { layout.pane };
        let mut panel = v_flex()
            .min_w_0()
            .h_full()
            .when(!split, |s| s.flex_1())
            .when(split, |s| {
                s.flex_none()
                    .w(px(width))
                    .border_l_1()
                    .border_color(p.control_ring(false))
            });
        if !thread
            && let Some(path) = self.destination.path.as_deref()
            && let Some(room) = self.directory.room(path)
        {
            let note = if room.synced {
                "Direct message synced with Slack"
            } else if self.link.status.is_some() {
                room.note
                    .as_deref()
                    .unwrap_or("Only the participants can read this conversation.")
            } else {
                "Only the participants can read this conversation."
            };
            panel = panel.child(label(note, p).px(px(20.)).py(px(7.)).flex_none());
        }
        let empty = if thread {
            self.thread.is_empty()
        } else {
            self.roots.is_empty()
        };
        if self.problem.is_some() || (empty && self.loading) {
            panel = panel.child(self.status(p, cx));
        }
        if empty && !self.loading && self.problem.is_none() {
            panel = panel.child(
                v_flex()
                    .flex_1()
                    .gap(px(6.))
                    .px(px(24.))
                    .pt(px(22.))
                    .child(title("No messages yet", p))
                    .child(label("Write the first message below.", p)),
            );
        } else {
            panel = panel.child(self.messages(thread, width, p, cx));
        }
        let pane = if thread { Pane::Thread } else { Pane::Channel };
        if thread
            && let Some(root) = &self.destination.root
            && let Some(note) = self.sessions.feedback.get(root)
        {
            let root = root.clone();
            let source = note.message.clone();
            let mut feedback = h_flex().w_full().gap(px(6.)).px(px(12.)).py(px(4.)).flex_none().child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(p.secondary)
                    .child(note.text),
            );
            if note.retry {
                let dest = root.clone();
                feedback = feedback.child(action("board-retry-session", "Retry", p).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.request_turn(dest.clone(), source.clone(), cx);
                    },
                )));
            }
            panel = panel.child(
                feedback.child(tool("dismiss-session", Lucide::X, "Dismiss", p).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.sessions.feedback.remove(&root);
                        cx.notify();
                    },
                ))),
            );
        }
        panel.child(self.composer(pane, width, layout.compact, p, cx))
    }
}
