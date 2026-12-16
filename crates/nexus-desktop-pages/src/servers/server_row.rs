//! One server's row in Settings › Servers: its name and a pill (a dot and a word), its destination, one line of
//! message, its one action, a chevron for its details and a "…" menu. `state::row_view` says what the connection
//! shows; the page's own state wins over it, in this order: a confirm, an action on its way, an action that failed.
//!
//! An action on its way keeps its button's label and width and takes no clicks; after `motion::HOLD_OFF` its label
//! shimmers, so an answer that comes sooner never flickers. A confirm is a strip under the row that says what happens
//! and names the result on its button. Success has no message of its own: the pill changes.

use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::settings::MachineSetting;
use nexus_remote::machine::Status;

use super::super::{row as list, ui};
use super::ServersPage;
use super::state::{Facts, RowView, Slot, Tone, row_view};
use crate::motion::TweenExt as _;
use crate::palette::Palette;
use nexus_desktop_ui::menu::MenuTrigger as _;

/// What a row asks once more before it acts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    Remove,
    /// Update now, while sessions run there: they stop.
    Update,
}

impl ServersPage {
    /// The row's state now: its connection, with the page's facts.
    pub(super) fn view_of(&self, server: &MachineSetting) -> (Status, usize, RowView) {
        let machine = self.machine(&server.id);
        let status = machine.map_or(Status::Closed, |machine| machine.status.clone());
        let busy = machine.map_or(0, |machine| machine.busy);
        let waited = self
            .seen
            .get(&server.id)
            .map_or_else(Default::default, |(_, since)| since.elapsed());
        let view = row_view(&Facts {
            status: &status,
            busy,
            new: self.new.contains(&server.id),
            waited,
        });
        (status, busy, view)
    }

    pub(super) fn render_server(&self, server: &MachineSetting, palette: Palette, cx: &mut Context<Self>) -> Div {
        let (status, busy, view) = self.view_of(server);
        let confirm = self
            .confirm
            .as_ref()
            .filter(|(id, _)| *id == server.id)
            .map(|(_, confirm)| *confirm);
        let open = self.open.contains(&server.id);
        let head = ui::card_row()
            .items_start()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(self.render_name(server, palette, cx))
                            .child(pill(&server.id, view.label, view.tone, palette)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_family(ui::MONO)
                            .text_color(palette.faint)
                            .truncate()
                            .child(match &view.meta {
                                Some(meta) => format!("{} · {meta}", server.ssh),
                                None => server.ssh.clone(),
                            }),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(4.))
                    .children(self.slot_button(server, &view, palette, cx))
                    .child(self.chevron(server, open, palette, cx))
                    .child(self.menu(server, &status, &view, palette, cx)),
            );
        let message = self.message(server, &view, confirm, busy, palette, cx);
        let details = open.then(|| self.render_details(server, &status, palette, cx).into_any_element());
        let row = v_flex()
            .child(head)
            .child(crate::motion::reveal(
                SharedString::from(format!("server-message-{}", server.id)),
                message.is_some(),
                message,
            ))
            // The details open and close in the layout: their height eases over COLLAPSE.
            .child(crate::motion::reveal(
                SharedString::from(format!("server-details-area-{}", server.id)),
                open,
                details,
            ));
        // A removed row fades and collapses before it leaves the list (`remove`).
        let leaving = self.leaving.contains(&server.id);
        v_flex().child(crate::motion::reveal(
            SharedString::from(format!("server-row-{}", server.id)),
            !leaving,
            Some(row.into_any_element()),
        ))
    }

    /// The row's one action, or an action on its way.
    fn slot_button(
        &self,
        server: &MachineSetting,
        view: &RowView,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let slot = view.slot?;
        let (label, primary) = match slot {
            Slot::TryNow => ("Try now", false),
            Slot::TryAgain => ("Try again", false),
            Slot::Update { required } => ("Update", required),
            Slot::SignIn => ("Sign in", true),
        };
        let id = SharedString::from(format!("server-slot-{}", server.id));
        if let Some(since) = self.acting.get(&server.id) {
            return Some(pending_button(id, label, *since, palette).into_any_element());
        }
        let blocked = match slot {
            Slot::SignIn => self.account.is_none() || self.sign_in.is_some(),
            Slot::Update { .. } | Slot::TryNow | Slot::TryAgain => false,
        };
        if blocked || self.saving {
            return Some(ui::disabled_button(id, label, palette).into_any_element());
        }
        let button = if primary {
            ui::primary_button(id, label, palette)
        } else {
            ui::button(id, label, palette)
        };
        let target = server.id.clone();
        Some(
            button
                .on_click(cx.listener(move |this, _, window, cx| match slot {
                    Slot::TryNow | Slot::TryAgain => this.try_now(target.clone(), cx),
                    Slot::Update { .. } => this.update(target.clone(), window, cx),
                    Slot::SignIn => this.take_sign_in_for(target.clone(), cx),
                }))
                .into_any_element(),
        )
    }

    /// The details' chevron: it turns a quarter, on the details' own curve, as they open.
    fn chevron(&self, server: &MachineSetting, open: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let target = server.id.clone();
        let turn = crate::motion::Tween::new(crate::motion::COLLAPSE, crate::motion::ease_out);
        let icon = ui::icon(Lucide::ChevronRight, palette.icon).with_tween(
            SharedString::from(format!("server-chevron-{}", server.id)),
            if open { 0.25 } else { 0. },
            turn,
            |icon, quarter| icon.transform(Transformation::rotate(percentage(quarter))),
        );
        ui::focusable(
            h_flex().id(SharedString::from(format!("server-details-{}", server.id))),
            palette,
        )
        .flex_none()
        .size(px(ui::CONTROL_HEIGHT))
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .when(open, |button| button.bg(ui::thumb(palette)))
        .hover(|style| style.bg(ui::thumb(palette)))
        .aria_label("Details")
        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Details").build(window, cx))
        .child(icon)
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_sign_ins(target.clone(), cx)))
        .into_any_element()
    }

    /// The "…" menu: what the row does less often, Remove last.
    fn menu(
        &self,
        server: &MachineSetting,
        status: &Status,
        view: &RowView,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.menu.as_deref() == Some(server.id.as_str());
        let item_id = |what: &str| SharedString::from(format!("server-menu-{what}-{}", server.id));
        let mut items: Vec<AnyElement> = Vec::new();
        if crate::desktop_settings::writable() && !self.saving {
            let target = server.id.clone();
            items.push(
                list::menu_item(item_id("rename"), "Rename", false, 0, palette)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        this.start_rename(target.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        let command = format!("ssh {}", server.ssh);
        let copied_key = format!("menu-ssh-{}", server.id);
        items.push(
            list::menu_item(item_id("copy"), "Copy SSH command", false, 0, palette)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.copy(copied_key.clone(), command.clone(), cx);
                }))
                .into_any_element(),
        );
        let target = server.id.clone();
        items.push(
            list::menu_item(item_id("check"), "Check again", false, 0, palette)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.open.insert(target.clone());
                    this.check(target.clone(), cx);
                }))
                .into_any_element(),
        );
        let acting = self.acting.contains_key(&server.id);
        if view.update_in_menu && !acting {
            let target = server.id.clone();
            let version = match status {
                Status::Connected {
                    update: Some(version), ..
                } => version.clone(),
                _ => String::new(),
            };
            items.push(
                list::menu_item(item_id("update"), "Update host", false, 0, palette)
                    .child(div().text_size(px(12.)).text_color(palette.faint).child(version))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        this.update(target.clone(), window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if crate::desktop_settings::writable() && !self.saving && !acting {
            let target = server.id.clone();
            items.push(
                div()
                    .h(px(1.))
                    .mx(px(6.))
                    .my(px(4.))
                    .bg(palette.border)
                    .into_any_element(),
            );
            items.push(
                list::menu_item(item_id("remove"), "Remove…", false, 0, palette)
                    .text_color(palette.destructive)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        this.ask(target.clone(), Confirm::Remove, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        let key = server.id.clone();
        let toggle = server.id.clone();
        // The menu opens over MENU_IN and leaves over MENU_OUT, fading back toward its trigger (`motion::presence`).
        let phase = crate::motion::presence(format!("server-menu-{}", server.id), open, cx);
        let menu = phase.map(|phase| {
            let body = v_flex()
                .occlude()
                .min_w(px(220.))
                .p(px(4.))
                .rounded(px(12.))
                .bg(palette.menu)
                .shadow(ui::lift(palette))
                .text_size(px(13.))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if this.menu.take().is_some() {
                        cx.notify();
                    }
                }))
                .children(items);
            div().absolute().right_0().top(px(ui::CONTROL_HEIGHT)).child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .offset(point(px(0.), px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(phase.menu(format!("server-menu-pop-{}", server.id), -4., body)),
                )
                .with_priority(1),
            )
        });
        div()
            .relative()
            .child(
                list::icon_button(item_id("more"), Lucide::Ellipsis, "More", palette).menu_trigger(
                    open,
                    cx,
                    move |this: &ServersPage| this.menu.as_deref() == Some(key.as_str()),
                    move |this, _, cx| {
                        this.menu = (this.menu.as_deref() != Some(toggle.as_str())).then(|| toggle.clone());
                        cx.notify();
                    },
                ),
            )
            .children(menu)
            .into_any_element()
    }

    /// The line under the row: a confirm, else an action's error, else what the state says.
    #[allow(clippy::too_many_arguments)]
    fn message(
        &self,
        server: &MachineSetting,
        view: &RowView,
        confirm: Option<Confirm>,
        busy: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let body = v_flex().px(px(16.)).pb(px(12.)).mt(px(-4.)).gap(px(6.));
        if let Some(confirm) = confirm {
            return Some(
                body.child(self.confirm_strip(server, confirm, busy, palette, cx))
                    .into_any_element(),
            );
        }
        // The menu closed on Copy SSH command: the row says it was copied, for as long as a Copy button would.
        if self.copied(&format!("menu-ssh-{}", server.id)) {
            return Some(
                body.child(
                    h_flex()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child(ui::icon(Lucide::Check, Palette::success()).size(px(12.)))
                        .child(format!("Copied: ssh {}", server.ssh)),
                )
                .into_any_element(),
            );
        }
        if let Some(problem) = self.problems.get(&server.id) {
            return Some(
                body.child(crate::motion::arrive(
                    ui::error_line(problem.clone(), palette).text_size(px(12.)),
                    ElementId::Name(format!("server-problem-{}-{problem}", server.id).into()),
                    4.,
                ))
                .into_any_element(),
            );
        }
        if view.message.is_none() && view.retry_in.is_none() {
            return None;
        }
        let line = h_flex()
            .gap(px(8.))
            .items_start()
            .text_size(px(12.))
            .children(
                view.message
                    .clone()
                    .map(|message| div().flex_1().min_w(px(0.)).text_color(palette.muted).child(message)),
            )
            .children(view.retry_in.map(|left| {
                div()
                    .flex_none()
                    .text_color(palette.faint)
                    .child(format!("Next try in {left} s"))
            }));
        Some(body.child(line).into_any_element())
    }

    fn confirm_strip(
        &self,
        server: &MachineSetting,
        confirm: Confirm,
        busy: usize,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = &server.name;
        let (text, action, danger) = match confirm {
            Confirm::Remove => {
                let running = match busy {
                    0 => String::new(),
                    1 => " and the session running there".into(),
                    n => format!(" and the {n} sessions running there"),
                };
                (
                    format!(
                        "Remove {name} from this app? Its Nexus host{running} keep running there. You can add it back later."
                    ),
                    "Remove".to_string(),
                    true,
                )
            }
            Confirm::Update => {
                let (sessions, after) = if busy == 1 {
                    ("the session".to_string(), "It shows")
                } else {
                    (format!("the {busy} sessions"), "Each shows")
                };
                (
                    format!("Updating stops {sessions} running on {name}, as quitting does. {after} Continue after."),
                    format!("Update and stop {busy}"),
                    false,
                )
            }
        };
        let id = |what: &str| SharedString::from(format!("server-confirm-{what}-{}", server.id));
        let target = server.id.clone();
        let act = if danger {
            ui::primary_button(id("go"), action, palette)
                .bg(palette.status_failed)
                .text_color(white())
        } else {
            ui::primary_button(id("go"), action, palette)
        }
        .on_click(cx.listener(move |this, _, _, cx| {
            this.confirm = None;
            match confirm {
                Confirm::Remove => this.remove(target.clone(), cx),
                Confirm::Update => this.update_now(target.clone(), cx),
            }
        }));
        let edge = if danger {
            palette.status_failed.opacity(0.28)
        } else {
            palette.border
        };
        h_flex()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(edge)
            .when(danger, |strip| strip.bg(palette.status_failed.opacity(0.07)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_color(palette.foreground)
                    .child(text),
            )
            .child(
                // The strip's focus starts here (`ask`): Enter cancels, and Esc does too (the page's `escape`).
                ui::ghost_button(id("cancel"), "Cancel", palette)
                    .track_focus(&self.confirm_focus)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })),
            )
            .child(act)
    }
}

/// The pill: a dot by tone and a word.
pub(super) fn pill(id: &str, label: &'static str, tone: Tone, palette: Palette) -> Div {
    h_flex()
        .flex_none()
        .h(px(20.))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(10.))
        .bg(if palette.dark { palette.selected } else { palette.hover })
        .text_size(px(12.))
        .text_color(palette.muted)
        .child(dot(&format!("server-pill-{id}"), tone, palette))
        .child(label)
}

/// A tone's dot: solid for Ok, Warn and Error, a hollow ring for Off. Busy's dot breathes, as the sidebar's working
/// dot does. The row's pill and the details' items use the same marks.
pub(super) fn dot(id: &str, tone: Tone, palette: Palette) -> AnyElement {
    let dot = div().flex_none().size(px(7.)).rounded_full();
    match tone {
        Tone::Ok => dot.bg(Palette::success()).into_any_element(),
        Tone::Warn => dot.bg(palette.waiting()).into_any_element(),
        Tone::Error => dot.bg(palette.destructive).into_any_element(),
        Tone::Off => dot.border_1().border_color(palette.steel()).into_any_element(),
        Tone::Busy => dot
            .bg(palette.foreground)
            .with_animation(
                SharedString::from(id.to_string()),
                Animation::new(crate::motion::PULSE)
                    .repeat()
                    .with_max_fps(crate::motion::LOOP_FPS)
                    .with_easing(pulsating_between(0.3, 1.0)),
                |dot, delta| dot.opacity(delta),
            )
            .into_any_element(),
    }
}

/// A button whose action is on its way: the same label and width, no clicks, and after `HOLD_OFF` its label
/// shimmers.
pub(super) fn pending_button(id: SharedString, label: &'static str, since: Instant, palette: Palette) -> Div {
    let shown = since.elapsed() >= crate::motion::HOLD_OFF;
    h_flex()
        .flex_none()
        .h(px(ui::CONTROL_HEIGHT))
        .px(px(12.))
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.hover)
        .cursor(CursorStyle::OperationNotAllowed)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.muted)
        .map(|button| {
            if shown {
                button.child(crate::motion::shimmer(
                    SharedString::from(format!("{id}-wait")),
                    label,
                    palette.faint,
                    palette.strong,
                ))
            } else {
                button.child(label)
            }
        })
}
