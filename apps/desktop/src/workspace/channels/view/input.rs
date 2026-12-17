use super::*;
use gpui_kit::component::input::Textarea;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
enum Format {
    Wrap(&'static str),
    List,
    Link,
}

impl Format {
    /// The selection uses byte offsets, just like TextareaState. With no selection the caret
    /// goes between the two marks. A link leaves the URL selected for the next paste.
    fn apply(self, text: &str) -> (String, std::ops::Range<usize>) {
        match self {
            Self::Wrap(mark) => {
                if let Some(inner) = text.strip_prefix(mark).and_then(|s| s.strip_suffix(mark)) {
                    return (inner.into(), 0..inner.len());
                }
                let end = mark.len() + text.len();
                let selection = if text.is_empty() { end..end } else { 0..end + mark.len() };
                (format!("{mark}{text}{mark}"), selection)
            }
            Self::List => {
                let undo = text.lines().all(|line| line.starts_with("- ")) && !text.is_empty();
                let output = text
                    .split('\n')
                    .map(|line| {
                        if undo {
                            line.strip_prefix("- ").unwrap_or(line).to_owned()
                        } else {
                            format!("- {line}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let end = output.len();
                (output, if text.is_empty() { end..end } else { 0..end })
            }
            Self::Link => {
                let title = if text.is_empty() { "link" } else { text };
                let start = title.len() + 3;
                (format!("[{title}](https://)"), start..start + 8)
            }
        }
    }
}

impl Channels {
    fn choices(&self, picker: char) -> Vec<String> {
        if picker != '@' {
            return ["👍", "👀", "❤️", "🎉", "✅", "🙂", "🚀", "🔥", "👏", "😂"]
                .into_iter()
                .map(String::from)
                .chain(self.directory.emoji.keys().map(|s| format!(":{s}:")))
                .collect();
        }
        let mut handles = BTreeSet::new();
        let room = self
            .destination
            .path
            .as_deref()
            .and_then(|path| self.directory.room(path));
        if let Some(s) = &self.session {
            for (id, handle) in &s.handles {
                if s.people.contains_key(id) && room.is_none_or(|room| room.members.contains(id)) {
                    handles.insert(format!("@{handle}"));
                }
            }
        }
        for message in self.roots.iter().map(|r| &r.message).chain(self.thread.iter()) {
            if let Some(a) = &message.author
                && !a.handle.is_empty()
                && self.session.as_ref().is_none_or(|s| s.actor != message.by.actor)
            {
                handles.insert(format!("@{}", a.handle));
            }
        }
        if self.session_channel() {
            handles.retain(|handle| !handle.eq_ignore_ascii_case("@nexus"));
            std::iter::once("@nexus".to_owned()).chain(handles).collect()
        } else {
            handles.into_iter().collect()
        }
    }

    fn picker(&self, pane: Pane, picker: char, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let mut choices = self.choices(picker);
        if picker == '@' {
            let field = self.pane(pane);
            let input = field.input.read(cx);
            let prefix = composer::mention_prefix(&input.value(), input.selected_range().end);
            if let Some(start) = prefix {
                let filter = input.value()[start..input.selected_range().end].to_lowercase();
                choices.retain(|s| s.to_lowercase().starts_with(&filter));
            }
            if field.editor.edit.is_some() {
                choices.retain(|s| s != "@nexus");
            }
        }
        let columns = if picker == '@' || !self.directory.emoji.is_empty() {
            1
        } else {
            ((width - 60.) / 38.).floor().clamp(1., 10.) as usize
        };
        let n = choices.len().div_ceil(columns);
        let view = cx.weak_entity();
        let list = uniform_list("board-picker", n, move |range, _, cx| {
            view.update(cx, |this, cx| {
                range
                    .map(|i| {
                        let mut row = h_flex().h(px(32.)).gap(px(2.));
                        for (j, label) in choices.iter().skip(i * columns).take(columns).enumerate() {
                            let label = label.clone();
                            let image = feed::emoji_image(&this.directory.emoji, label.trim_matches(':'))
                                .map(|url| crate::workspace::logo::logo(url.to_owned(), 16.));
                            row = row.child(
                                action(format!("pick-{i}-{j}"), label.clone(), p)
                                    .when(label == "@nexus", |button| {
                                        button.debug_selector(|| "board-pick-nexus".into())
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .h(px(30.))
                                    .children(image)
                                    .when(label == "@nexus" && this.session_channel(), |button| {
                                        button.child(super::parts::label("Thread session", p).ml(px(4.)))
                                    })
                                    .when(columns == 1, |a| a.w_full().truncate().text_size(px(13.5)))
                                    .when(columns > 1, |a| a.text_size(px(16.)).w(px(36.)).justify_center())
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        if this.writing.is_some() {
                                            return;
                                        }
                                        this.pane(pane).input.update(cx, |input, cx| {
                                            let selection = input.selected_range();
                                            let cursor = selection.end;
                                            if picker == '@'
                                                && selection.is_empty()
                                                && let Some(start) = composer::mention_prefix(&input.value(), cursor)
                                            {
                                                input.set_selected_range(start..cursor, cx);
                                            }
                                            input.replace(format!("{label} "), w, cx);
                                            input.focus(w, cx)
                                        });
                                        let editor = &mut this.pane_mut(pane).editor;
                                        editor.picker = None;
                                        editor.completing = false;
                                        cx.notify();
                                    })),
                            );
                        }
                        row
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        });
        div()
            .absolute()
            .bottom(relative(1.))
            .left_0()
            .mb(px(6.))
            .occlude()
            .w_full()
            .max_w(px(if picker == '@' { 310. } else { 404. }))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(tokens::ROW_RADIUS))
            .bg(p.pop)
            .shadow(p.pop_shadow(p.pop_ring()))
            .when(n == 0, |d| d.child(label("No teammates available to mention.", p)))
            .when(n != 0, |d| {
                d.child(div().h(px(32. * n.min(3) as f32)).child(list.size_full()))
            })
    }

    fn formats(&self, pane: Pane, p: Palette, cx: &Context<Self>) -> Div {
        let mut bar = h_flex()
            .h(px(36.))
            .px(px(8.))
            .gap(px(2.))
            .w_full()
            .flex_none()
            .rounded_t(px(tokens::radius::CARD - 1.))
            .bg(p.control_fill(false))
            .border_b_1()
            .border_color(p.control_ring(false));
        let formats = [
            ("Bold", Lucide::Bold, Format::Wrap("**")),
            ("Italic", Lucide::Italic, Format::Wrap("_")),
            ("Strikethrough", Lucide::Strikethrough, Format::Wrap("~~")),
            ("Link", Lucide::Link, Format::Link),
            ("Bulleted list", Lucide::List, Format::List),
            ("Inline code", Lucide::Code, Format::Wrap("`")),
        ];
        for (title, icon, format) in formats {
            if title == "Link" {
                bar = bar.child(rule(p).mx(px(3.)))
            }
            bar = bar.child(tool(title, icon, title, p).on_click(cx.listener(move |this, _, w, cx| {
                if this.writing.is_some() {
                    return;
                }
                this.pane(pane).input.update(cx, |input, cx| {
                    let start = input.selected_range().start;
                    let (new, sel) = format.apply(&input.selected_value());
                    input.replace(new, w, cx);
                    input.set_selected_range(start + sel.start..start + sel.end, cx);
                    input.focus(w, cx)
                });
            })));
        }
        bar
    }

    fn send_bar(&self, pane: Pane, width: f32, p: Palette, cx: &Context<Self>) -> Div {
        let editing = self.pane(pane).editor.edit.is_some();
        let mentioned = !editing && sessions::tagged(&self.pane(pane).input.read(cx).value());
        let tagged = mentioned && self.can_request_turn(pane);
        let busy = self.writing.is_some() || self.destination.path.is_none() || (tagged && self.turn_pending(pane));
        let enabled = !busy && self.pane(pane).has_draft(cx);
        let send = if busy {
            "Working…"
        } else if editing {
            "Save changes"
        } else if tagged {
            "Send and ask Nexus in this thread"
        } else if pane == Pane::Thread {
            "Reply"
        } else {
            "Send"
        };
        let mut bar = h_flex()
            .flex_none()
            .w_full()
            .px(px(8.))
            .pb(px(8.))
            .gap(px(4.))
            .when(!editing, |r| {
                r.child(
                    tool("attach", Lucide::Plus, "Attach a file", p)
                        .rounded_full()
                        .bg(p.control_fill(false))
                        .size(px(30.))
                        .debug_selector(|| "board-attach".into())
                        .on_click(cx.listener(move |this, _, w, cx| this.attach(pane, w, cx))),
                )
            });
        for (hint, icon, kind) in [
            ("Emoji", Lucide::FaceSlightlySmiling, ':'),
            ("Mention a teammate or Nexus", Lucide::AtSign, '@'),
        ] {
            bar = bar.child(
                tool(hint, icon, hint, p)
                    .when(self.pane(pane).editor.picker == Some(kind), |button| {
                        button.bg(p.selected)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.writing.is_some() {
                            return;
                        }
                        this.reacting = None;
                        this.pane_mut(pane).editor.picker =
                            (this.pane_mut(pane).editor.picker != Some(kind)).then_some(kind);
                        this.pane(pane).input.update(cx, |state, cx| state.focus(w, cx));
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(div().flex_1());
        if editing {
            bar = bar.child(
                action("cancel-edit", "Cancel", p).on_click(cx.listener(move |this, _, w, cx| {
                    if this.writing.is_none() {
                        this.restore_draft(pane, w, cx)
                    }
                })),
            );
        } else if tagged {
            let running = pane == Pane::Thread
                && self
                    .destination
                    .root
                    .as_ref()
                    .is_some_and(|id| self.sessions.links.contains_key(id));
            let hint = match (self.sessions.target.sample, running) {
                (true, false) => "Start local sample",
                (true, true) => "Continue sample",
                (_, true) => "Continue session",
                _ if width >= 475. => "Start cloud session · Workspace credits",
                _ => "Use workspace credits",
            };
            bar = bar.child(label(hint, p).min_w_0().mr(px(6.)).text_size(px(11.5)));
        } else if mentioned {
            let hint = if self.session_channel() {
                "Only the starter can ask"
            } else {
                "Message only"
            };
            bar = bar.child(label(hint, p).min_w_0().mr(px(6.)).text_size(px(11.5)));
        } else if width >= 490. {
            bar = bar.child(
                label("Enter to send · Shift+Enter for a new line", p)
                    .text_size(px(11.5))
                    .mr(px(8.)),
            );
        }
        bar.child(
            crate::ui::buttons::focusable(h_flex().id("send"), p)
                .aria_label(send)
                .debug_selector(move || {
                    if pane == Pane::Thread {
                        "board-send-reply".into()
                    } else {
                        "board-send".into()
                    }
                })
                .w(px(36.))
                .h(px(30.))
                .flex_none()
                .justify_center()
                .rounded(px(tokens::radius::CONTROL))
                .bg(p.primary)
                .when(enabled, |b| b.cursor_pointer().hover(|s| s.opacity(0.85)))
                .when(!enabled, |s| s.cursor_default())
                .tooltip(move |w, cx| Tooltip::new(send).build(w, cx))
                .child(
                    glyph(
                        if editing { Lucide::Check } else { Lucide::ArrowRight },
                        p.primary_foreground,
                    )
                    .size(px(17.)),
                )
                .on_click(cx.listener(move |this, _, w, cx| this.send(pane, w, cx))),
        )
    }

    pub(super) fn composer(&self, pane: Pane, width: f32, compact: bool, p: Palette, cx: &Context<Self>) -> Div {
        let busy = self.writing.is_some() || self.destination.path.is_none();
        let inset = if width < 520. || compact { 12. } else { 24. };
        let panel = v_flex()
            .id(if pane == Pane::Thread {
                "thread-compose"
            } else {
                "channel-compose"
            })
            .relative()
            .mx(px(inset))
            .mt(px(7.))
            .mb(px(if compact { 9. } else { 20. }))
            .flex_none()
            .min_w_0()
            .rounded(px(tokens::radius::CARD))
            .border_1()
            .border_color(p.strong.opacity(if p.dark { 0.25 } else { 0.23 }))
            .bg(p.raised)
            .when(width >= 278., |s| s.child(self.formats(pane, p, cx)))
            .children(
                self.pane(pane)
                    .editor
                    .picker
                    .map(|picker| self.picker(pane, picker, width, p, cx)),
            )
            .when(self.pane(pane).editor.edit.is_some(), |s| {
                s.child(label("Editing message", p).mx(px(12.)).mt(px(5.)))
            })
            .child(
                div()
                    .px(px(5.))
                    .py(px(4.))
                    .min_h(px(38.))
                    .child(Textarea::new(&self.pane(pane).input).appearance(false).disabled(busy)),
            )
            .children(
                self.pane(pane)
                    .editor
                    .problem
                    .clone()
                    .map(|s| div().mx(px(12.)).text_size(px(12.)).text_color(p.destructive).child(s)),
            );
        let mut panel = panel;
        if !self.pane(pane).editor.draft.files.is_empty() {
            let mut files = h_flex()
                .id("attached-files")
                .overflow_x_scroll()
                .px(px(8.))
                .pb(px(6.))
                .gap(px(5.))
                .flex_none();
            for (index, file) in self.pane(pane).editor.draft.files.iter().enumerate() {
                files = files.child(
                    action(format!("remove-file-{index}"), format!("{}  ×", file.name), p)
                        .aria_label(format!("Remove {}", file.name))
                        .bg(p.hover)
                        .max_w(px(200.))
                        .truncate()
                        .flex_none()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.writing.is_none() && index < this.pane_mut(pane).editor.draft.files.len() {
                                this.pane_mut(pane).editor.draft.files.remove(index);
                                cx.notify();
                            }
                        })),
                );
            }
            panel = panel.child(files);
        }
        div().flex_none().child(panel.child(self.send_bar(pane, width, p, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::Format;

    #[test]
    fn formats_utf8_selections_and_starts_inside_empty_delimiters() {
        let bold = Format::Wrap("**");
        assert_eq!(bold.apply(""), ("****".into(), 2..2));
        let (text, range) = bold.apply("ação");
        assert_eq!(&text[range], "**ação**");
        assert_eq!(bold.apply(&text).0, "ação");
        let (text, range) = Format::Link.apply("日本語");
        assert_eq!(&text[range], "https://");
        assert_eq!(Format::List.apply("first\nsecond").0, "- first\n- second");
    }
}
