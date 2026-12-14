//! The Overview's top while agents wait on the person: one card per waiting agent, the one waiting longest first. Each
//! says who waits, for how long and what it asks, with the way to answer. Past `model::WAITING_SHOWN` the rest say
//! "N more waiting": their rows in the tree keep their rings. A card that arrives rises into place (`motion::arrive`);
//! under less motion it shows in place.
use super::super::code_dock::text_button;
use super::rows::crew_mark;
use super::subsession_controls;
use super::*;
use crate::crew_route::route_of;
use crate::palette::Palette;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use nexus_workbench::event::Decision;

/// How new a request is for its card to rise in: the open tab reads the session every 3 s (`sync_agents_tool`), so a
/// request this young arrived while the person watched.
const ARRIVING_MS: i64 = 4_000;

impl Workspace {
    pub(super) fn render_needs_cards(&self, crew: &Crew, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waiting = model::waiting(crew);
        if waiting.is_empty() {
            return None;
        }
        let now = crate::code::now_ms();
        let mut cards = v_flex()
            .id("needs-you")
            .debug_selector(|| "needs-you".into())
            .w_full()
            .gap_2();
        for node in waiting.iter().take(model::WAITING_SHOWN) {
            cards = cards.child(self.needs_card(crew, node, now, p, cx));
        }
        let more = waiting.len().saturating_sub(model::WAITING_SHOWN);
        if more > 0 {
            cards = cards.child(
                div()
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(format!("{more} more waiting")),
            );
        }
        Some(cards.into_any_element())
    }

    fn needs_card(&self, crew: &Crew, node: &AgentNode, now: i64, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = node.id.clone();
        let lead = node.kind == AgentKind::Lead;
        let name = if lead {
            "Lead".to_string()
        } else if node.kind == AgentKind::Linked {
            format!("{} · {}", node.title, crew_fold::agent_name(node.provider))
        } else {
            node.title.clone()
        };
        let waited = crew_fold::elapsed((now - model::waiting_since(node)).max(0));
        let linked = (node.kind == AgentKind::Linked).then(|| node.id.clone());
        let open = node.id.clone();
        let card = v_flex()
            .id(SharedString::from(format!("needs-card-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("needs-card-{id}")
            })
            .w_full()
            .min_w(px(0.))
            .p(px(10.))
            .gap(px(6.))
            .rounded(px(12.))
            .bg(p.selected)
            .border_1()
            .border_color(p.border)
            .cursor_pointer()
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.))
                    .gap(px(10.))
                    .text_size(px(13.))
                    .child(crew_mark(node, route_of(crew, &node.id), p))
                    .child(div().flex_1().min_w(px(0.)).truncate().text_color(p.strong).child(name))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .font_features(rows::tabular())
                            .text_color(p.foreground)
                            .child(format!("Needs you · {waited}")),
                    ),
            )
            .child(
                div()
                    .pl(px(24.))
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(model::need_line(node)),
            )
            .child(self.needs_answer(node, linked, p, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.open_agent_detail(open.clone(), cx)));
        // Only a request that just opened moves: one that was waiting when the tab opened sits still.
        if cx.reduce_motion() || now - model::waiting_since(node) > ARRIVING_MS {
            card.into_any_element()
        } else {
            crate::motion::arrive(card, SharedString::from(format!("needs-arrive-{id}")), 4.).into_any_element()
        }
    }

    /// The card's answer: Don't allow and Allow once (the canon's approval words, design/coverage/MATRIX.md:244) for a subsession's tool request (`subsession_controls::card_answer`),
    /// else "Answer in conversation", which opens the lead's conversation or the subsession's node.
    fn needs_answer(&self, node: &AgentNode, linked: Option<String>, p: Palette, cx: &mut Context<Self>) -> Div {
        let id = &node.id;
        let controllable = subsession_controls::session_of(node).is_some_and(|session| self.runs(session).is_some());
        let row = h_flex().pl(px(24.)).gap(px(6.));
        if let subsession_controls::CardAnswer::InPlace { session, request } =
            subsession_controls::card_answer(node, controllable)
        {
            let answer = |decision: Decision| {
                let (session, request) = (session.clone(), request.clone());
                cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx: &mut Context<Self>| {
                    cx.stop_propagation();
                    if let Some(runs) = this.runs(&session) {
                        runs.approve(session.clone(), request.clone(), decision, None, None, None);
                    }
                    cx.notify();
                })
            };
            return row
                .child(
                    text_button(SharedString::from(format!("needs-deny-{id}")), "Don't allow", false, p)
                        .bg(p.background)
                        .on_click(answer(Decision::Deny)),
                )
                .child(
                    text_button(SharedString::from(format!("needs-allow-{id}")), "Allow once", true, p)
                        .bg(p.background)
                        .on_click(answer(Decision::Allow)),
                );
        }
        row.child(
            text_button(
                SharedString::from(format!("needs-answer-{id}")),
                "Answer in conversation",
                true,
                p,
            )
            .bg(p.background)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if let Some(id) = &linked {
                    // #778: switch to open_subsession_beside
                    this.select_agent(id.clone(), cx);
                } else {
                    this.answer_in_conversation(window, cx);
                }
            })),
        )
    }
}
