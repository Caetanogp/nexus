//! Pending tool requests above the composer. Every decision targets its original request.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::Decision;
use serde_json::json;

use super::code_dock::{Menu, PLAN_TOOL, QUESTION_TOOL, answer_button, describe_all, reason_field, text_button};
use super::code_view::{CodeView, CodeViewEvent};
use super::{View, Workspace, glyph};
use crate::code::Block;
pub(super) use crate::models::permission_rules::{
    ALLOW, ALLOW_ALWAYS, ALLOW_SESSION, DENY, DENY_WITH_REASON, RunsOn, directory, needs_label, payload, place_line,
    session_suggestion, tool_request,
};
use crate::pages::ui::{ghost_button, permission_button};
use crate::palette::Palette;
pub(super) use crate::ui::permission_cards::*;

#[derive(Default)]
pub(super) struct PermissionQueue {
    pub(super) open: Option<String>,
    busy: HashSet<String>,
    settled: HashSet<String>,
    seen: HashSet<String>,
    errors: HashMap<String, String>,
    initialized: bool,
    pub(super) collapsed: bool,
    pub(super) reviewing: bool,
    compact: std::cell::Cell<bool>,
    pub(super) keep_focus: bool,
    /// "Deny with a reason…" opened the reason field under the open request; TR-X2: the reason follows Deny.
    pub(super) noting: bool,
    scroll: ScrollHandle,
}

/// The card's title: "Claude Code wants to run a command".
pub(super) fn ask_title(agent: &str, tool: &str) -> String {
    format!("{agent} wants to {}", super::code_view::ask_verb(tool))
}

impl PermissionQueue {
    pub(super) fn pending<'a>(&self, blocks: &'a [Block]) -> Vec<&'a Block> {
        blocks
            .iter()
            .filter(|block| tool_request(block).is_some_and(|id| !self.settled.contains(id)))
            .collect()
    }

    pub(super) fn selected<'a>(&self, blocks: &'a [Block]) -> Option<&'a Block> {
        if self.collapsed || (self.compact.get() && !self.reviewing) {
            return None;
        }
        self.pending(blocks)
            .into_iter()
            .find(|block| tool_request(block) == self.open.as_deref())
    }

    /// Questions and plans retain their existing dock priority over tool decisions.
    pub(super) fn current<'a>(&self, blocks: &'a [Block]) -> Option<&'a Block> {
        match crate::code::pending_approval(blocks) {
            Some(block @ Block::Approval { tool, .. }) if tool == QUESTION_TOOL || tool == PLAN_TOOL => Some(block),
            _ => self.selected(blocks),
        }
    }

    pub(super) fn follow(&mut self, blocks: &[Block]) {
        let before = self.open.clone();
        let ids: HashSet<_> = blocks.iter().filter_map(tool_request).map(str::to_owned).collect();
        self.busy.retain(|id| ids.contains(id));
        self.settled.retain(|id| ids.contains(id));
        self.errors.retain(|id, _| ids.contains(id));
        let pending = self.pending(blocks);
        // A request that just arrived opens when none is open; one the person closed stays closed.
        let arrived = pending
            .iter()
            .filter_map(|block| tool_request(block))
            .find(|id| !self.seen.contains(*id))
            .map(str::to_owned);
        self.seen = pending
            .iter()
            .filter_map(|block| tool_request(block))
            .map(str::to_owned)
            .collect();
        if self.initialized
            && self.open.is_none()
            && let Some(id) = arrived
        {
            self.open = Some(id);
        } else if !self.initialized
            || self
                .open
                .as_deref()
                .is_some_and(|id| !pending.iter().any(|block| tool_request(block) == Some(id)))
        {
            self.open = pending.first().and_then(|block| tool_request(block)).map(str::to_owned);
        }
        self.initialized = !pending.is_empty();
        if self.open != before {
            self.noting = false;
        }
        if !self.initialized {
            self.reviewing = false;
            self.keep_focus = false;
        }
    }

    fn begin(&mut self, blocks: &[Block], id: &str) -> bool {
        if !self.pending(blocks).iter().any(|block| tool_request(block) == Some(id)) {
            return false;
        }
        if !self.busy.insert(id.to_string()) {
            return false;
        }
        self.errors.remove(id);
        true
    }

    fn finish(&mut self, id: String, result: Result<(), String>) {
        self.keep_focus = true;
        self.busy.remove(&id);
        match result {
            Ok(()) => {
                self.settled.insert(id);
                self.noting = false;
            }
            Err(error) => {
                self.errors.insert(id, error);
            }
        }
    }
}

/// Allow and Deny on a collapsed request's row, so it is answered without opening it. The row shows what it runs.
fn quick_actions(request_id: &str, busy: bool, palette: Palette, cx: &mut Context<Workspace>) -> Div {
    let deny = request_id.to_string();
    let allow = request_id.to_string();
    let (deny_selector, allow_selector) = (
        format!("permission-quick-deny-{request_id}"),
        format!("permission-quick-allow-{request_id}"),
    );
    h_flex()
        .flex_none()
        .gap(px(6.))
        .child(
            permission_button(
                SharedString::from(format!("permission-quick-allow-{request_id}")),
                ALLOW,
                true,
                !busy,
                palette,
            )
            .h(px(26.))
            .debug_selector(move || allow_selector)
            .when(!busy, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.emit_code_view(CodeViewEvent::Approve { request: allow.clone() }, cx)
                }))
            }),
        )
        .child(
            permission_button(
                SharedString::from(format!("permission-quick-deny-{request_id}")),
                DENY,
                false,
                !busy,
                palette,
            )
            .h(px(26.))
            .debug_selector(move || deny_selector)
            .when(!busy, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.emit_code_view(CodeViewEvent::Deny { request: deny.clone() }, cx)
                }))
            }),
        )
}

impl Workspace {
    fn toggle_permission_group(&mut self, review: bool, small: bool, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let queue = &mut view.dock.permissions;
        if queue.reviewing {
            queue.reviewing = false;
        } else if review {
            queue.collapsed = false;
            queue.open = queue
                .pending(&view.blocks)
                .first()
                .and_then(|block| tool_request(block))
                .map(str::to_owned);
            queue.reviewing = small;
            queue.scroll.set_offset(point(px(0.), px(0.)));
        } else {
            queue.collapsed = !queue.collapsed;
        }
        view.dock.menu = None;
        view.dock.permissions.keep_focus = true;
        view.dock.keys.card.focus(window, cx);
        cx.notify();
    }

    pub(super) fn toggle_permission(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        if !view.blocks.iter().any(|block| tool_request(block) == Some(id.as_str())) {
            return;
        }
        view.dock.permissions.keep_focus = true;
        view.dock.keys.card.focus(window, cx);
        view.dock.permissions.open = (view.dock.permissions.open.as_ref() != Some(&id)).then_some(id);
        view.dock.permissions.noting = false;
        view.dock.menu = None;
        view.dock.reason.update(cx, |state, cx| state.set_value("", window, cx));
        let pending = view.dock.permissions.current(&view.blocks);
        view.dock.follow(pending, cx);
        self.dock_request_changed(cx);
        cx.notify();
    }

    /// Allow always… opens the open request's rules, or closes them. They come after its long command, under the
    /// tray's fold, so the tray scrolls until they show.
    fn toggle_rules(&mut self, cx: &mut Context<Self>) {
        self.toggle_dock_menu(Menu::Always, cx);
        let View::Code(view) = &self.view else { return };
        let queue = &view.dock.permissions;
        if view.dock.menu == Some(Menu::Always)
            && let Some(ix) = queue
                .pending(&view.blocks)
                .iter()
                .position(|block| tool_request(block) == queue.open.as_deref())
        {
            queue.scroll.scroll_to_item(ix + 1);
        }
    }

    /// Where the open session runs, for the card's location line.
    fn approval_place(&self, thread: &str) -> RunsOn {
        let machines = crate::machines::get();
        match machines.machine_of(thread) {
            None => RunsOn::Here,
            Some(machine) if machines.is_cloud(&machine) => RunsOn::Cloud,
            Some(machine) => machines
                .servers()
                .into_iter()
                .find(|server| server.id == machine)
                .map_or(RunsOn::Here, |server| RunsOn::Server(server.name.clone())),
        }
    }

    /// "Deny with a reason…": the reason field shows under the open request and takes the keys; Enter in it denies.
    pub(super) fn open_deny_reason(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        view.dock.permissions.noting = true;
        view.dock.permissions.keep_focus = true;
        view.dock.menu = None;
        let reason = view.dock.reason.clone();
        reason.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// The reason field closes, empty, and the keys go back to the card.
    pub(super) fn close_deny_reason(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        view.dock.permissions.noting = false;
        let (reason, card) = (view.dock.reason.clone(), view.dock.keys.card.clone());
        reason.update(cx, |state, cx| state.set_value("", window, cx));
        window.focus(&card, cx);
        cx.notify();
    }

    pub(super) fn answer_tool_request(
        &mut self,
        id: String,
        decision: Decision,
        suggestion: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.answer_tool_request_with_message(id, decision, suggestion, None, cx);
    }

    pub(super) fn answer_tool_request_with_message(
        &mut self,
        id: String,
        decision: Decision,
        suggestion: Option<usize>,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let View::Code(view) = &self.view else { return };
        let thread = view.id.clone();
        let Some(runs) = self.runs(&thread) else { return };
        let View::Code(view) = &mut self.view else { return };
        if !view.dock.permissions.begin(&view.blocks, &id) {
            return;
        }
        view.dock.menu = None;
        let result = runs.call(
            "wb_approve",
            json!({
                "threadId": thread, "requestId": id, "decision": decision,
                "suggestion": suggestion, "message": message, "answers": null,
            }),
        );
        cx.spawn(async move |this, cx| {
            let result = result
                .await
                .unwrap_or_else(|_| Err("The session runner stopped.".into()))
                .map(|_| ());
            let _ = this.update(cx, |this, cx| {
                if let View::Code(view) = &mut this.view
                    && view.id == thread
                {
                    view.dock.permissions.finish(id, result);
                    view.dock.permissions.follow(&view.blocks);
                    let pending = view.dock.permissions.current(&view.blocks);
                    view.dock.follow(pending, cx);
                    this.dock_request_changed(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_permission_queue(
        &self,
        view: &CodeView,
        palette: Palette,
        limit: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = view.dock.permissions.pending(&view.blocks);
        if pending.is_empty() {
            return None;
        }
        let label = needs_label(&pending);
        let compact = limit < crate::command_tray::REVIEW_MIN && !view.dock.permissions.reviewing;
        view.dock.permissions.compact.set(compact);
        let shown = !view.dock.permissions.collapsed && !compact;
        let agent = self.code_session().map(|session| session.agent);
        let agent_label = agent.map_or("The agent", super::code_title::code_meter::agent_name);
        let mut footer = None;
        let rows: Vec<_> = pending
            .into_iter()
            .flat_map(|block| {
                let Block::Approval {
                    request_id,
                    tool,
                    summary,
                    input,
                    description,
                    suggestions,
                    ..
                } = block
                else {
                    unreachable!()
                };
                let id = request_id.clone();
                let open = view.dock.permissions.open.as_ref() == Some(request_id);
                let busy = view.dock.permissions.busy.contains(request_id);
                let title = open.then(|| {
                    let mark = match agent {
                        Some(agent) => super::model_menu::maker_mark(super::new_code::agent_maker(agent), 14., palette),
                        None => glyph(super::code_view::tool_icon(tool), palette.icon).into_any_element(),
                    };
                    (mark, ask_title(agent_label, tool))
                });
                let header = request_head(request_id, tool, summary, title, open, busy, palette)
                    .on_click(cx.listener(move |this, _, window, cx| this.toggle_permission(id.clone(), window, cx)))
                    .when(!open, |head| head.child(quick_actions(request_id, busy, palette, cx)));
                let cwd = directory(input)
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.agents_folder_label(cx));
                let mut row = v_flex().w_full().gap(px(6.)).child(header);
                let mut remembered = None;
                if !open {
                    row = row.child(request_folder(request_id, cwd, palette));
                } else {
                    let allow = request_id.clone();
                    let session = request_id.clone();
                    let deny = request_id.clone();
                    let rules = describe_all(suggestions);
                    let for_session = session_suggestion(suggestions);
                    let noting = view.dock.permissions.noting;
                    row = row
                        .children(
                            description
                                .as_ref()
                                .map(|reason| request_reason(request_id, reason.clone(), palette)),
                        )
                        .child(exact_request(request_id, payload(tool, input), palette))
                        .child(request_folder(request_id, cwd, palette).pl(px(6.)).mt(px(0.)))
                        .children(
                            view.dock
                                .permissions
                                .errors
                                .get(request_id)
                                .map(|error| request_error(request_id, error.clone(), palette)),
                        )
                        .when(noting, |row| row.child(reason_field(&view.dock.reason, palette)))
                        // The rules menu and the reason are second steps, on one quiet line under the request.
                        .child(
                            h_flex()
                                .gap(px(4.))
                                .when(!rules.is_empty(), |line| {
                                    line.child(
                                        text_button(
                                            SharedString::from(format!("permission-always-{request_id}")),
                                            ALLOW_ALWAYS,
                                            false,
                                            palette,
                                        )
                                        .debug_selector({
                                            let selector = format!("permission-always-{request_id}");
                                            move || selector
                                        })
                                        .when(!busy, |button| {
                                            button.on_click(cx.listener(|this, _, _, cx| this.toggle_rules(cx)))
                                        }),
                                    )
                                })
                                .when(!noting, |line| {
                                    line.child(
                                        text_button(
                                            SharedString::from(format!("permission-reason-open-{request_id}")),
                                            DENY_WITH_REASON,
                                            false,
                                            palette,
                                        )
                                        .when(!busy, |button| {
                                            button.on_click(
                                                cx.listener(|this, _, window, cx| this.open_deny_reason(window, cx)),
                                            )
                                        }),
                                    )
                                }),
                        );
                    footer = Some(
                        card_footer(
                            place_line(&self.approval_place(&view.id)),
                            card_actions()
                                .child(
                                    allow_button(
                                        SharedString::from(format!("permission-allow-{request_id}")),
                                        !busy,
                                        palette,
                                    )
                                    .track_focus(&view.dock.keys.allow)
                                    .when(!busy, |button| {
                                        button.on_click(cx.listener(move |this, _, _, cx| {
                                            this.answer_tool_request(allow.clone(), Decision::Allow, None, cx)
                                        }))
                                    }),
                                )
                                .when_some(for_session, |actions, index| {
                                    actions.child(
                                        permission_button(
                                            SharedString::from(format!("permission-session-{request_id}")),
                                            ALLOW_SESSION,
                                            false,
                                            !busy,
                                            palette,
                                        )
                                        .when(!busy, |button| {
                                            button.on_click(cx.listener(move |this, _, _, cx| {
                                                this.answer_tool_request(
                                                    session.clone(),
                                                    Decision::AllowSession,
                                                    Some(index),
                                                    cx,
                                                )
                                            }))
                                        }),
                                    )
                                })
                                .child(
                                    ghost_button(
                                        SharedString::from(format!("permission-deny-{request_id}")),
                                        DENY,
                                        palette,
                                    )
                                    .h(px(32.))
                                    .when(!busy, |button| {
                                        button.on_click(cx.listener(move |this, _, window, cx| {
                                            let message = if let View::Code(view) = &mut this.view {
                                                let message = view.dock.reason.read(cx).value().trim().to_string();
                                                view.dock
                                                    .reason
                                                    .update(cx, |state, cx| state.set_value("", window, cx));
                                                Some(message).filter(|message| !message.is_empty())
                                            } else {
                                                None
                                            };
                                            this.answer_tool_request_with_message(
                                                deny.clone(),
                                                Decision::Deny,
                                                None,
                                                message,
                                                cx,
                                            )
                                        }))
                                    }),
                                ),
                            palette,
                        )
                        .into_any_element(),
                    );
                    if view.dock.menu == Some(Menu::Always) {
                        let mut list = v_flex().w_full().gap(px(6.));
                        for rule in rules {
                            let id = request_id.clone();
                            let title = match rule.code {
                                Some(code) => format!("{} {code}", rule.title),
                                None => rule.title,
                            };
                            list = list.child(remember_rule(
                                title,
                                rule.scope,
                                answer_button(
                                    SharedString::from(format!("permission-rule-{request_id}-{}", rule.index)),
                                    "Allow and remember",
                                    false,
                                    !busy,
                                    palette,
                                )
                                .rounded_full()
                                .debug_selector({
                                    let selector = format!("permission-rule-{request_id}-{}", rule.index);
                                    move || selector
                                })
                                .when(!busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.answer_tool_request(
                                            id.clone(),
                                            Decision::AllowSession,
                                            Some(rule.index),
                                            cx,
                                        )
                                    }))
                                }),
                                palette,
                            ));
                        }
                        remembered = Some(list.into_any_element());
                    }
                }
                // The rules are the body's next child, so opening them scrolls them into view (`toggle_rules`).
                std::iter::once(row.into_any_element()).chain(remembered)
            })
            .collect();
        let body = v_flex()
            .id("permission-queue")
            .track_scroll(&view.dock.permissions.scroll)
            .w_full()
            .min_h(px(0.))
            .max_h(px((limit - 112.).max(0.)))
            .overflow_y_scroll()
            .gap(px(4.));
        let body = if shown { body.children(rows) } else { body };
        let toggle = crate::pages::ui::focusable(h_flex().id("permission-group-toggle"), palette).on_click(
            cx.listener(move |this, _, window, cx| this.toggle_permission_group(compact, compact, window, cx)),
        );
        let review = (!shown || view.dock.permissions.reviewing).then(|| {
            let closing = view.dock.permissions.reviewing;
            crate::pages::ui::ghost_button(
                "permission-group-review",
                if closing { "Close" } else { "Review" },
                palette,
            )
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_permission_group(true, compact, window, cx)))
        });
        let header = needs_header(toggle, shown, label, review, palette);
        let footer = if shown { footer } else { None };
        let body = shown.then(|| body.into_any_element());
        Some(
            div()
                .track_focus(&view.dock.keys.card)
                .child(crate::command_tray::frame(
                    "permission-tray",
                    limit,
                    header.into_any_element(),
                    body,
                    footer,
                    palette,
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    fn request(id: &str, command: &str) -> Block {
        Block::Approval {
            request_id: id.into(),
            tool: "Bash".into(),
            summary: command.into(),
            description: None,
            input: json!({"command":command,"cwd":"/work"}),
            suggestions: vec![],
            answer: None,
            moved: false,
            message: None,
        }
    }
    #[test]
    fn decisions_remain_bound_to_the_original_request() {
        let mut queue = PermissionQueue::default();
        let blocks = vec![request("one", "echo one"), request("two", "echo two")];
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 2);
        assert!(queue.begin(&blocks, "one"));
        assert!(!queue.begin(&blocks, "one"));
        assert!(!queue.begin(&blocks, "missing"));
        queue.finish("one".into(), Ok(()));
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 1);
        assert_eq!(queue.open.as_deref(), Some("two"));
        assert!(!queue.begin(&blocks, "one"));
    }
    #[test]
    fn failed_and_cancelled_requests_do_not_resolve_other_rows() {
        let mut queue = PermissionQueue::default();
        let mut blocks = vec![request("one", "echo one"), request("two", "echo two")];
        queue.follow(&blocks);
        assert!(queue.begin(&blocks, "one"));
        queue.finish("one".into(), Err("offline".into()));
        assert!(queue.begin(&blocks, "one"));
        if let Block::Approval { answer, .. } = &mut blocks[0] {
            *answer = Some(Decision::Deny)
        }
        queue.follow(&blocks);
        assert!(!queue.begin(&blocks, "one"));
        assert_eq!(queue.open.as_deref(), Some("two"));
    }
    #[test]
    fn questions_and_plans_stay_outside_the_tool_queue() {
        let mut question = request("question", "");
        if let Block::Approval { tool, .. } = &mut question {
            *tool = QUESTION_TOOL.into();
        }
        let mut plan = request("plan", "");
        if let Block::Approval { tool, .. } = &mut plan {
            *tool = PLAN_TOOL.into();
        }
        let blocks = vec![request("command", "echo hello"), question, plan];
        let mut queue = PermissionQueue::default();
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 1);
        assert_eq!(queue.open.as_deref(), Some("command"));
        assert!(matches!(queue.current(&blocks), Some(Block::Approval { tool, .. }) if tool == PLAN_TOOL));
        assert!(matches!(queue.current(&blocks[..2]), Some(Block::Approval { tool, .. }) if tool == QUESTION_TOOL));
        assert!(
            matches!(queue.current(&blocks[..1]), Some(Block::Approval { request_id, .. }) if request_id == "command")
        );
        queue.open = None;
        queue.follow(&blocks);
        assert!(queue.selected(&blocks).is_none(), "a collapsed request stays collapsed");
    }

    #[test]
    fn a_new_request_opens_when_none_is_open() {
        let mut queue = PermissionQueue::default();
        let mut blocks = vec![request("one", "echo one")];
        queue.follow(&blocks);
        queue.open = None;
        queue.follow(&blocks);
        assert_eq!(queue.open, None, "a request the person closed stays closed");
        blocks.push(request("two", "echo two"));
        queue.follow(&blocks);
        assert_eq!(queue.open.as_deref(), Some("two"));
    }

    #[test]
    fn the_card_says_who_asks_what_and_where() {
        assert_eq!(ask_title("Claude Code", "Bash"), "Claude Code wants to run a command");
        assert_eq!(ask_title("Codex", "Edit"), "Codex wants to edit a file");
        assert_eq!(place_line(&RunsOn::Here), "On this computer");
        assert_eq!(place_line(&RunsOn::Cloud), "On a cloud machine");
        assert_eq!(place_line(&RunsOn::Server("build-box".into())), "On build-box");
        assert_eq!(
            (ALLOW, ALLOW_SESSION, DENY),
            ("Allow", "Allow for this session", "Deny")
        );
    }

    #[test]
    fn collapsed_group_preserves_requests_without_exposing_hidden_approval_keys() {
        let mut queue = PermissionQueue::default();
        let mut blocks = vec![request("one", "echo one")];
        queue.follow(&blocks);
        queue.collapsed = true;
        blocks.push(request("two", "echo two"));
        queue.follow(&blocks);
        assert_eq!(queue.pending(&blocks).len(), 2);
        assert!(queue.current(&blocks).is_none());
        assert_eq!(queue.open.as_deref(), Some("one"));
        queue.collapsed = false;
        queue.compact.set(true);
        assert!(
            queue.current(&blocks).is_none(),
            "short panes must not approve hidden requests"
        );
        queue.reviewing = true;
        assert!(
            queue.current(&blocks).is_some(),
            "full-height review restores the existing request"
        );
    }

    #[test]
    fn settling_a_request_preserves_group_collapse_and_does_not_arm_next_focus() {
        let mut queue = PermissionQueue::default();
        let blocks = vec![request("one", "echo one"), request("two", "echo two")];
        queue.follow(&blocks);
        queue.collapsed = true;
        queue.finish("one".into(), Ok(()));
        queue.follow(&blocks);
        assert!(queue.collapsed);
        assert!(queue.keep_focus);
        assert_eq!(queue.pending(&blocks).len(), 1);
        assert_eq!(queue.open.as_deref(), Some("two"));
        assert!(queue.selected(&blocks).is_none());
    }
}

#[cfg(test)]
mod view_tests;
