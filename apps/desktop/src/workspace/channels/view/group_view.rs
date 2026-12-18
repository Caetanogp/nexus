//! Channel organization lives entirely in the sidebar. The editor is a
//! floating layer so opening it never reflows the conversation or its draft.
use super::*;
use crate::i18n::tr;
use gpui_kit::component::{
    input::Input,
    menu::{ContextMenuExt, PopupMenuItem},
};

#[derive(Clone)]
struct DragChannel {
    board: EntityId,
    path: String,
    label: String,
}

impl Render for DragChannel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::pages::palette(cx).solid();
        h_flex()
            .rounded(px(tokens::ROW_RADIUS))
            .py(px(5.))
            .px(px(10.))
            .gap(px(6.))
            .max_w(px(220.))
            .bg(p.pop)
            .shadow(p.pop_shadow(p.pop_ring()))
            .text_color(p.strong)
            .text_size(px(13.))
            .child(glyph(Lucide::Hash, p.icon).size(px(14.)))
            .child(div().min_w_0().truncate().child(self.label.clone()))
    }
}

impl Channels {
    /// A group and each of its channels are drop targets. Dropping on Channels
    /// itself returns a channel to the ungrouped list.
    pub(super) fn group_drop(
        &self,
        row: Stateful<Div>,
        target: Option<usize>,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let board = cx.entity_id();
        row.drag_over::<DragChannel>(move |style, drag, _, _| {
            if drag.board == board {
                style.bg(p.selected)
            } else {
                style
            }
        })
        .on_drop(cx.listener(move |this, drag: &DragChannel, _, cx| {
            if drag.board == cx.entity_id() {
                this.assign_group(&drag.path, target, cx);
                cx.stop_propagation();
            }
        }))
    }

    pub(super) fn channel_actions(
        &self,
        row: Stateful<Div>,
        path: String,
        group: Option<usize>,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        let drag = DragChannel {
            board: cx.entity_id(),
            label: self.directory.name(&path).to_string(),
            path: path.clone(),
        };
        self.group_drop(row, group, p, cx)
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .context_menu(move |mut menu, _, cx| {
                let Some(board) = weak.upgrade() else { return menu };
                let groups = &board.read(cx).groups;
                if !groups.items.is_empty() {
                    menu = menu.label(tr("Move to group"));
                    for (i, group) in groups.items.iter().enumerate() {
                        let path = path.clone();
                        let owner = weak.clone();
                        menu = menu.item(
                            PopupMenuItem::new(group.name.clone())
                                .checked(group.paths.contains(&path))
                                .on_click(move |_, _, cx| {
                                    let _ = owner.update(cx, |this, cx| this.assign_group(&path, Some(i), cx));
                                }),
                        );
                    }
                    if groups.index(&path).is_some() {
                        let owner = weak.clone();
                        let path = path.clone();
                        menu = menu.item(PopupMenuItem::new(tr("Remove from group")).on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| this.assign_group(&path, None, cx));
                        }));
                    }
                    menu = menu.separator();
                }
                let owner = weak.clone();
                let path = path.clone();
                menu.item(PopupMenuItem::new(tr("New group…")).on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |this, cx| this.edit_group(None, Some(path.clone()), w, cx));
                }))
            })
            .into_any_element()
    }

    pub(super) fn channel_group(&self, i: usize, count: usize, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let group = self.groups.items.get(i)?;
        let folded = group.folded;
        let id = SharedString::from(format!("board-channel-group-{i}"));
        let editor = tool(
            format!("edit-channel-group-{i}"),
            Lucide::Pencil,
            tr("Edit channel group"),
            p,
        )
        .debug_selector(move || format!("board-group-edit-{i}"))
        .opacity(0.)
        .group_hover(id.clone(), |s| s.opacity(1.))
        .focus_visible(|s| s.opacity(1.))
        .on_click(cx.listener(move |this, _, w, cx| {
            cx.stop_propagation();
            this.edit_group(Some(i), None, w, cx);
        }));
        let button = crate::ui::buttons::focusable(h_flex().id(id.clone()), p)
            .debug_selector(move || format!("board-group-fold-{i}"))
            .h(px(28.))
            .flex_1()
            .min_w_0()
            .pl(px(17.))
            .pr(px(5.))
            .gap(px(6.))
            .rounded(px(tokens::ROW_RADIUS))
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .aria_label(format!(
                "{} {}",
                if folded { tr("Show") } else { tr("Hide") },
                group.name
            ))
            .child(
                glyph(
                    if folded {
                        Lucide::ChevronRight
                    } else {
                        Lucide::ChevronDown
                    },
                    p.icon,
                )
                .size(px(14.)),
            )
            .child(
                nav_label(group.name.clone())
                    .text_color(p.text_2())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.)),
            )
            .when(folded || count == 0, |r| {
                r.child(label(count.to_string(), p).flex_none())
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.groups.toggle(i);
                cx.notify();
            }));
        Some(
            h_flex()
                .group(id)
                .w_full()
                .min_w_0()
                .h(px(28.))
                .pr(px(3.))
                .child(self.group_drop(button, Some(i), p, cx))
                .child(editor)
                .into_any_element(),
        )
    }

    fn group_choice(&self, i: usize, p: Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let edit = self.groups.editor.as_ref()?;
        let path = self.directory.channels.get(i)?.path.clone();
        if !self.editable_channel(&path) {
            return None;
        }
        let selected = edit.selected.contains(&path);
        let owner = self.groups.index(&path).filter(|&n| Some(n) != edit.target);
        let title = self.directory.name(&path).to_string();
        let id = path.clone();
        Some(
            crate::ui::buttons::focusable(h_flex().id(("group-choice", i)), p)
                .debug_selector(move || format!("board-group-channel-{id}"))
                .w_full()
                .min_w_0()
                .h(px(30.))
                .px(px(7.))
                .gap(px(7.))
                .rounded(px(tokens::radius::CONTROL))
                .cursor_pointer()
                .aria_label(format!(
                    "{} #{title}",
                    if selected { tr("Remove") } else { tr("Include") }
                ))
                .hover(move |s| s.bg(p.hover))
                .child(
                    h_flex()
                        .flex_none()
                        .justify_center()
                        .size(px(15.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(p.control_ring(false))
                        .when(selected, |c| {
                            c.bg(p.primary)
                                .child(glyph(Lucide::Check, p.primary_foreground).size(px(12.)))
                        }),
                )
                .child(glyph(Lucide::Hash, p.icon).size(px(14.)))
                .child(nav_label(title).text_color(p.strong).text_size(px(13.5)))
                .when_some(owner, |r, n| {
                    r.child(label(self.groups.items[n].name.clone(), p).max_w(relative(0.4)))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(edit) = &mut this.groups.editor {
                        if !edit.selected.remove(&path) {
                            edit.selected.insert(path.clone());
                        }
                        cx.notify();
                    }
                })),
        )
    }

    pub(super) fn group_editor(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let edit = self.groups.editor.as_ref()?;
        let target = edit.target;
        let title_text = if target.is_some() {
            tr("Edit channel group")
        } else {
            tr("New channel group")
        };
        let choices: Vec<_> = self
            .directory
            .channels
            .iter()
            .enumerate()
            .filter(|(_, c)| self.editable_channel(&c.path))
            .map(|(i, _)| i)
            .collect();
        let count = choices.len();
        let view = cx.weak_entity();
        let items = uniform_list("board-group-choices", count, move |range, _, cx| {
            view.update(cx, |this, cx| {
                range
                    .filter_map(|n| this.group_choice(*choices.get(n)?, p, cx))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        })
        .w_full()
        .h(px(30. * count.min(6) as f32));
        let mut heading = h_flex()
            .w_full()
            .items_center()
            .h(px(26.))
            .child(title(title_text, p).text_size(px(14.)).flex_1());
        if let Some(i) = edit.order {
            if self.groups.items.len() > 1 {
                heading = heading.child(label(format!("{} / {}", i + 1, self.groups.items.len()), p));
            }
            for (dest, icon, hint) in [
                (i.checked_sub(1), Lucide::ArrowUp, "Move group up"),
                (Some(i + 1), Lucide::ArrowDown, "Move group down"),
            ] {
                if let Some(to) = dest.filter(|to| *to < self.groups.items.len()) {
                    heading = heading.child(tool(hint, icon, tr(hint), p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(editor) = &mut this.groups.editor {
                                editor.order = Some(to);
                            }
                            cx.notify();
                        },
                    )));
                }
            }
        }
        let actions = h_flex()
            .gap(px(6.))
            .w_full()
            .when_some(target, |a, i| {
                a.child(
                    action("group-remove", tr("Ungroup"), p)
                        .debug_selector(|| "board-group-remove".into())
                        .tooltip(|w, cx| Tooltip::new(tr("Remove the group and keep all its channels")).build(w, cx))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.groups.remove(i);
                            this.close_group_editor(w, cx);
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                action("group-cancel", tr("Cancel"), p)
                    .on_click(cx.listener(|this, _, w, cx| this.close_group_editor(w, cx))),
            )
            .child(
                button(
                    "group-save",
                    if target.is_some() {
                        tr("Save")
                    } else {
                        tr("Create group")
                    },
                )
                .debug_selector(|| "board-group-save".into())
                .bg(p.primary)
                .text_color(p.primary_foreground)
                .on_click(cx.listener(|this, _, w, cx| this.save_group(w, cx))),
            );
        let content = v_flex()
            .id("board-group-editor")
            .w(px(324.))
            .p(px(12.))
            .gap(px(8.))
            .bg(p.pop)
            .text_color(p.strong)
            .rounded(px(tokens::radius::CARD))
            .shadow(p.pop_shadow(p.pop_ring()))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.groups.editor = None;
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" {
                    this.close_group_editor(w, cx);
                    cx.stop_propagation();
                }
            }))
            .child(heading)
            .child(Input::new(&edit.name))
            .when_some(edit.error.clone(), |r, error| {
                r.child(label(error, p).text_color(p.destructive))
            })
            .when(count > 0, |r| r.child(items))
            .child(actions);
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .position(point(edit.position.x + px(8.), edit.position.y + px(6.)))
                    .snap_to_window_with_margin(px(10.))
                    .child(content),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }
}
