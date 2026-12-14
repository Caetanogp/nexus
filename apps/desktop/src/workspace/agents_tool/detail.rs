//! The agent's activity inside the Agents panel. Back restores the overview's scroll and cursor.
use super::*;
use crate::pages::ui;
use crate::palette::Palette;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;

impl Workspace {
    pub(super) fn render_agent_panel(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let state = self.side.agents.as_ref().unwrap();
        let node = state
            .selected
            .as_deref()
            .and_then(|id| state.crew.as_ref()?.resolve(id));
        let mut page = v_flex()
            .id("agent-panel")
            .size_full()
            .min_w(px(0.))
            .track_focus(&state.focus)
            .text_size(px(13.))
            .text_color(p.foreground)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    this.back_to_agents(window, cx);
                    cx.stop_propagation();
                }
            }));
        let back = Button::new("agent-panel-back")
            .ghost()
            .icon(Lucide::ArrowLeft)
            .label("Overview")
            .tooltip("Back to Overview (Esc)")
            .h(px(32.))
            .on_click(cx.listener(|this, _, window, cx| this.back_to_agents(window, cx)));
        let bar = h_flex().h(px(48.)).flex_none().px_3().child(back);
        let Some(node) = node else {
            // A subsession opened beside its parent waits for the parent's first crew read.
            let note = if state.crew.is_none() {
                "Reading the agent…"
            } else {
                "Agent is no longer available."
            };
            return page
                .child(bar)
                .child(div().p_4().text_color(p.muted).child(note))
                .into_any_element();
        };
        let crew = state.crew.as_ref().unwrap();
        let caps = state.summary.as_ref().and_then(|s| s.capabilities.as_deref());
        let controls = crew_fold::controls_of(node, caps);
        let controllable = self.runs(&state.id).is_some();
        // A subsession's head: Stop and ↗ (`subsession_view.rs`).
        let child = super::super::subsession_view::session_of(&node.id).map(str::to_string);
        let reach = child.as_deref().is_some_and(|child| self.runs(child).is_some());
        let actions = super::super::subsession_view::header_actions(node.kind, node.status.is_live(), reach);
        let head_actions = child.map(|child| {
            let stop_child = child.clone();
            h_flex()
                .flex_none()
                .gap_1()
                .when(actions.stop, |bar| {
                    bar.child(
                        agent_view::head_action("subsession-stop", "Stop", p)
                            .text_color(p.destructive)
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(super::super::subsession_view::STOP_TIP)
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| this.stop_subsession(&stop_child, cx))),
                    )
                })
                .when(actions.full_size, |bar| {
                    bar.child(
                        super::super::code_block::icon_button(
                            "subsession-open-full",
                            Lucide::ArrowUpRight,
                            super::super::subsession_view::OPEN_FULL,
                            p,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| this.open_code(&child, window, cx))),
                    )
                })
        });
        page = page.child(bar.child(div().flex_1()).children(head_actions));
        // The lead's detail belongs to the conversation already open: nothing to open.
        let open_label = match node.kind {
            AgentKind::Lead => None,
            AgentKind::Shell => Some("Open output"),
            AgentKind::Subagent | AgentKind::Linked => Some("Open conversation"),
        };
        let content = v_flex()
            .id(SharedString::from(format!("agent-panel-activity-{}", node.id)))
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_y_scroll()
            .px_4()
            .pb_4()
            .gap_3()
            .child(self.render_agent_head(node, &controls, controllable, p, cx))
            .child(self.render_agent_work(node, crew, p, cx));
        page = page.child(content).child(
            h_flex()
                .flex_none()
                .flex_wrap()
                .gap_2()
                .p_4()
                .border_t_1()
                .border_color(p.border)
                .children(open_label.map(|label| {
                    ui::primary_button("agent-panel-conversation", label, p).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.open_agent_conversation(window, cx);
                        },
                    ))
                }))
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.faint)
                        .child("Esc Back to Overview"),
                ),
        );
        page.into_any_element()
    }
}
