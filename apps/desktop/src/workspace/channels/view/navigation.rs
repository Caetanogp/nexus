use super::*;

// Channel rows are denser than the primary places in the same sidebar.
const NAV_HEIGHT: f32 = 28.;

#[derive(Clone, Copy)]
enum Row {
    Section(&'static str),
    Conversation(usize),
    Thread(usize),
}

impl Channels {
    fn nav_items(&self) -> Vec<Row> {
        let mut rows = vec![Row::Section("Channels")];
        let mut private = vec![];
        for (index, channel) in self.directory.channels.iter().enumerate() {
            if self.directory.room(&channel.path).is_some() {
                private.push(Row::Conversation(index));
            } else if !self.folded.contains("Channels") {
                rows.push(Row::Conversation(index));
            }
        }
        if self.directory.rooms.is_some() {
            rows.push(Row::Section("Direct messages"));
            if !self.folded.contains("Direct messages") {
                rows.extend(private);
            }
        }
        if self.roots.iter().any(|r| r.replies > 0) {
            rows.push(Row::Section("Threads"));
            if self.folded.contains("Threads") {
                return rows;
            }
            rows.extend(
                self.roots
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, r)| r.replies > 0)
                    .map(|(i, _)| Row::Thread(i)),
            );
        }
        rows
    }

    fn path_row(&self, row: Row, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (to, name, icon) = match row {
            Row::Section(section_name) => {
                let folded = self.folded.contains(section_name);
                let header =
                    h_flex()
                        .h(px(NAV_HEIGHT))
                        .pr(px(3.))
                        .child(
                            crate::ui::buttons::focusable(h_flex().id(section_name), p)
                                .h(px(28.))
                                .flex_1()
                                .min_w_0()
                                .px(px(8.))
                                .gap(px(8.))
                                .cursor_pointer()
                                .rounded(px(tokens::radius::CONTROL))
                                .aria_label(format!("{} {section_name}", if folded { "Show" } else { "Hide" }))
                                .hover(move |s| s.bg(p.hover))
                                .child(
                                    glyph(
                                        if folded {
                                            Lucide::ChevronRight
                                        } else {
                                            Lucide::ChevronDown
                                        },
                                        p.secondary,
                                    )
                                    .size(px(14.)),
                                )
                                .child(
                                    nav_label(section_name)
                                        .text_color(p.text_3())
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.folded.remove(section_name) {
                                        this.folded.insert(section_name);
                                    }
                                    cx.notify();
                                })),
                        )
                        .when(section_name == "Channels" && self.link.status.is_some(), |r| {
                            r.child(tool("connections", Lucide::Settings, "Manage connection", p).on_click(
                                cx.listener(|this, _, _, cx| {
                                    cx.emit(Leave::Show);
                                    this.nexus.open = false;
                                    this.link.expanded = true;
                                    cx.notify();
                                }),
                            ))
                        })
                        .when(section_name == "Channels", |r| {
                            r.child(
                                tool("refresh-board", Lucide::RefreshCw, "Refresh channels", p)
                                    .debug_selector(|| "board-refresh".into())
                                    .on_click(cx.listener(|this, _, w, cx| this.reload_directory(w, cx))),
                            )
                        })
                        .when(section_name == "Direct messages", |r| {
                            r.child(
                                tool("new-dm", Lucide::Plus, "New direct message", p)
                                    .debug_selector(|| "board-new-dm".into())
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        cx.emit(Leave::Show);
                                        this.link.expanded = false;
                                        this.change_panel(Some(Mode::People), w, cx)
                                    })),
                            )
                        });
                return Some(header.into_any_element());
            }
            Row::Conversation(index) => {
                let path = &self.directory.channels.get(index)?.path;
                let (name, icon) = if let Some(room) = self.directory.room(path) {
                    let session = self.session.as_ref()?;
                    let mut peers = room
                        .members
                        .iter()
                        .filter(|id| Some(id.as_str()) != session.actor.strip_prefix("nexus:user:"));
                    let peer = peers.next();
                    let name = self.path_label(path).trim_start_matches("@ ").to_owned();
                    let icon = if let Some(id) = peer
                        && peers.next().is_none()
                    {
                        avatar(&name, &format!("nexus:user:{id}"), false, 19., p).into_any_element()
                    } else {
                        glyph(Lucide::Users, p.icon).size(px(16.)).into_any_element()
                    };
                    (name, icon)
                } else {
                    (
                        self.directory.name(path).to_string(),
                        glyph(Lucide::Hash, p.icon).size(px(15.)).into_any_element(),
                    )
                };
                (
                    Destination {
                        path: Some(path.clone()),
                        root: None,
                    },
                    name,
                    icon,
                )
            }
            Row::Thread(index) => {
                let root = &self.roots.get(index)?.message;
                let to = Destination {
                    path: self.destination.path.clone(),
                    root: Some(root.id.clone()),
                };
                let mark =
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .bg(if self.destination == to { p.strong } else { p.steel() });
                (to, self.readable(&preview(root)), mark.into_any_element())
            }
        };
        let selected = self.visible(cx)
            && match row {
                Row::Thread(_) => self.destination == to,
                _ => {
                    self.destination.path == to.path
                        && self.conversations.mode.is_none()
                        && !self.link.expanded
                        && self.destination.root.is_none()
                }
            };
        let id = format!(
            "board-nav-{}-{}",
            to.path.as_deref().unwrap_or_default(),
            to.root.as_deref().unwrap_or_default()
        );
        let hint = name.clone();
        Some(
            nav_row(id, name.clone(), p)
                .h(px(NAV_HEIGHT))
                .pl(px(16.))
                .text_size(px(13.5))
                .when(selected, |r| {
                    r.bg(p.selected).text_color(p.strong).font_weight(FontWeight::MEDIUM)
                })
                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                .child(h_flex().w(px(19.)).flex_none().justify_center().child(icon))
                .child(nav_label(name))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.emit(Leave::Show);
                    this.link.expanded = false;
                    this.nexus.open = false;
                    this.navigate(to.clone(), w, cx);
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(super) fn navigation(&self, p: Palette, cx: &Context<Self>) -> Div {
        let items = self.nav_items();
        let mut group = v_flex().w_full().min_w_0().flex_none().pb(px(8.));
        // Let the native sidebar own scroll for normal groups. Virtualize long lists only.
        if items.len() <= 16 {
            return group.children(items.into_iter().filter_map(|row| self.path_row(row, p, cx)));
        }
        let view = cx.weak_entity();
        let list = uniform_list("board-paths", items.len(), move |range, _, cx| {
            view.update(cx, |this, cx| {
                range
                    .filter_map(|index| this.path_row(*items.get(index)?, p, cx))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        });
        group = group.child(list.h(px(12. * NAV_HEIGHT)).w_full());
        group
    }
}
