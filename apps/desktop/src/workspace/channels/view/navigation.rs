use super::*;
use crate::i18n::tr;

// Channel rows are denser than the primary places in the same sidebar.
const NAV_HEIGHT: f32 = 28.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Section(&'static str),
    Group(usize, usize),
    Conversation(usize, Option<usize>),
}

impl Channels {
    fn nav_items(&self) -> Vec<Row> {
        let mut rows = vec![Row::Section("Channels")];
        let mut grouped = vec![Vec::new(); self.groups.items.len()];
        let mut loose = vec![];
        let mut private = vec![];
        let expanded = !self.folded.contains("Channels");
        // Only the current directory can supply a channel row. A saved path
        // never reveals a private or no-longer-accessible channel.
        for (index, channel) in self.directory.channels.iter().enumerate() {
            if self.directory.room(&channel.path).is_some() {
                private.push(Row::Conversation(index, None));
            } else if expanded {
                if let Some(group) = self.groups.index(&channel.path) {
                    grouped[group].push(Row::Conversation(index, Some(group)));
                } else {
                    loose.push(Row::Conversation(index, None));
                }
            }
        }
        if expanded {
            for (index, members) in grouped.into_iter().enumerate() {
                rows.push(Row::Group(index, members.len()));
                if !self.groups.items[index].folded {
                    rows.extend(members);
                }
            }
            rows.extend(loose);
        }
        if self.directory.rooms.is_some() {
            rows.push(Row::Section("Direct messages"));
            if !self.folded.contains("Direct messages") {
                rows.extend(private);
            }
        }
        rows
    }

    fn path_row(&self, row: Row, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (path, name, icon, group) = match row {
            Row::Section(section_name) => {
                let folded = self.folded.contains(section_name);
                let caption = if section_name == "Channels" {
                    tr("Channels")
                } else {
                    tr("Direct messages")
                };
                let header = h_flex()
                    .w_full()
                    .min_w_0()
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
                            .aria_label(format!("{} {caption}", if folded { tr("Show") } else { tr("Hide") }))
                            .hover(move |s| s.bg(p.hover))
                            .when(section_name == "Channels", |row| self.group_drop(row, None, p, cx))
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
                                nav_label(caption)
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
                        r.child(
                            tool("connections", Lucide::Settings, tr("Manage connection"), p).on_click(cx.listener(
                                |this, _, _, cx| {
                                    cx.emit(Leave::Show);
                                    this.nexus.open = false;
                                    this.link.expanded = true;
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when(section_name == "Channels", |r| {
                        r.child(
                            tool("new-channel", Lucide::Plus, "Create channel", p)
                                .debug_selector(|| "board-new-channel".into())
                                .on_click(cx.listener(|this, _, w, cx| {
                                    cx.emit(Leave::Show);
                                    this.change_panel(Some(Mode::Channel), w, cx)
                                })),
                        )
                        .child(
                            tool("new-channel-group", Lucide::FolderPlus, tr("New channel group"), p)
                                .debug_selector(|| "board-new-group".into())
                                .on_click(cx.listener(|this, _, w, cx| this.edit_group(None, None, w, cx))),
                        )
                        .child(
                            tool("refresh-board", Lucide::RefreshCw, tr("Refresh channels"), p)
                                .debug_selector(|| "board-refresh".into())
                                .on_click(cx.listener(|this, _, w, cx| this.reload_directory(w, cx))),
                        )
                    })
                    .when(section_name == "Direct messages", |r| {
                        r.child(
                            tool("new-dm", Lucide::Plus, tr("New direct message"), p)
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
            Row::Group(i, count) => return self.channel_group(i, count, p, cx),
            Row::Conversation(index, group) => {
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
                (path.clone(), name, icon, group)
            }
        };
        // A reply opens within its channel. Neither a new reply nor opening
        // that conversation should add a row or clear the channel selection.
        let selected = self.visible(cx)
            && self.destination.path.as_deref() == Some(path.as_str())
            && self.conversations.mode.is_none()
            && !self.link.expanded;
        let to = Destination {
            path: Some(path.clone()),
            root: None,
        };
        let hint = name.clone();
        let nav = nav_row(format!("board-nav-{path}"), name.clone(), p)
            .h(px(NAV_HEIGHT))
            .pl(px(if group.is_some() { 32. } else { 16. }))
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
            }));
        Some(if self.editable_channel(&path) {
            self.channel_actions(nav, path, group, p, cx)
        } else {
            nav.into_any_element()
        })
    }

    pub(super) fn navigation(&self, p: Palette, cx: &Context<Self>) -> Div {
        let items = self.nav_items();
        let mut group = v_flex().w_full().min_w_0().flex_none().pb(px(8.));
        // Let the native sidebar own scroll for normal groups. Virtualize long lists only.
        const VISIBLE_ROWS: usize = 12;
        if items.len() <= VISIBLE_ROWS {
            return group
                .children(items.into_iter().filter_map(|row| self.path_row(row, p, cx)))
                .children(self.group_editor(p, cx));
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
        group = group.child(list.h(px(VISIBLE_ROWS as f32 * NAV_HEIGHT)).w_full());
        group.children(self.group_editor(p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Channels, Row};
    use gpui_kit::TestAppContext;
    use nexus_board_client::{Channel, DirectMessage};

    #[gpui_kit::test]
    fn replies_never_add_sidebar_rows(cx: &mut TestAppContext) {
        super::super::super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|w, cx| Channels::new(None, w, cx));
        board.update(cx, |board, _| {
            board.directory.channels.push(Channel {
                path: "help".into(),
                messages: None,
                threads: None,
            });
            board.destination.path = Some("help".into());
            let before = board.nav_items();
            board.roots.push(
                serde_json::from_value(serde_json::json!({
                    "message": {
                        "id":"1", "channel":"help", "text":"Opening question",
                        "by":{"actor":"user:a","principal":"user:a"},
                        "createdAt":"2026-01-01T11:00:00Z", "version":1, "revision":1
                    },
                    "replies":4
                }))
                .expect("valid thread summary"),
            );
            assert_eq!(board.nav_items(), before);
            board.destination.root = Some("1".into());
            assert_eq!(board.nav_items(), before);
            board.roots[0].replies += 1;
            assert_eq!(board.nav_items(), before);
        });
    }

    #[gpui_kit::test]
    fn grouping_preserves_the_open_thread_and_drafts_and_never_includes_dms(cx: &mut TestAppContext) {
        super::super::super::init_test_window(cx);
        let (board, cx) = cx.add_window_view(|w, cx| Channels::new(None, w, cx));
        board.update_in(cx, |board, w, cx| {
            board.directory.channels = ["help", "plugins", "qa"]
                .into_iter()
                .map(|path| Channel {
                    path: path.into(),
                    messages: None,
                    threads: None,
                })
                .collect();
            board.directory.include(DirectMessage {
                path: "dm/peer".into(),
                members: vec!["peer".into()],
                synced: false,
                note: None,
            });
            board.destination.path = Some("help".into());
            board.destination.root = Some("thread".into());
            board
                .reply_box
                .input
                .update(cx, |input, cx| input.set_value("reply draft", w, cx));
            board.edit_group(None, Some("help".into()), w, cx);
            board
                .groups
                .editor
                .as_ref()
                .expect("group editor")
                .name
                .update(cx, |input, cx| input.set_value("Engineering", w, cx));
            board.save_group(w, cx);
            board.assign_group("qa", Some(0), cx);
            board.assign_group("dm/peer", Some(0), cx);
            board.assign_group("missing", Some(0), cx);
            assert_eq!(board.groups.items[0].paths.len(), 2);
            assert_eq!(
                board.nav_items(),
                vec![
                    Row::Section("Channels"),
                    Row::Group(0, 2),
                    Row::Conversation(0, Some(0)),
                    Row::Conversation(2, Some(0)),
                    Row::Conversation(1, None),
                    Row::Section("Direct messages"),
                    Row::Conversation(3, None),
                ]
            );
            board.groups.toggle(0);
            assert_eq!(
                board.nav_items(),
                vec![
                    Row::Section("Channels"),
                    Row::Group(0, 2),
                    Row::Conversation(1, None),
                    Row::Section("Direct messages"),
                    Row::Conversation(3, None),
                ]
            );
            board.folded.insert("Channels");
            assert_eq!(
                board.nav_items(),
                vec![
                    Row::Section("Channels"),
                    Row::Section("Direct messages"),
                    Row::Conversation(3, None),
                ]
            );
            board.folded.remove("Channels");
            board.edit_group(Some(0), None, w, cx);
            board.escape(w, cx);
            assert!(board.groups.editor.is_none());
            assert!(board.groups.items[0].folded);
            board.groups.remove(0);
            assert_eq!(board.nav_items()[1], Row::Conversation(0, None));
            assert_eq!(board.destination.path.as_deref(), Some("help"));
            assert_eq!(board.destination.root.as_deref(), Some("thread"));
            assert_eq!(board.reply_box.input.read(cx).value().to_string(), "reply draft");
        });
    }
}
