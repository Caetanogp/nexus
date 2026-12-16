use super::*;
use crate::palette::Palette;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;

impl Workspace {
    pub(in crate::workspace) fn render_agents_tool(
        &self,
        p: Palette,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.side.agents.as_ref().is_some_and(|s| s.map.is_some()) {
            return self.render_crew_map(p, cx);
        }
        let Some(state) = &self.side.agents else {
            return div()
                .size_full()
                .p_4()
                .text_size(px(13.))
                .text_color(p.foreground)
                .child(super::loading::crew_loading(p, cx.reduce_motion()))
                .into_any_element();
        };
        if state.detail_in_pane {
            return self.render_agent_panel(p, cx);
        }
        // The tab is a column: the agents scroll on top, and the session's facts sit in a dock pinned under them, so
        // they stay in one place however long the list grows (`facts.rs`).
        let tool = v_flex()
            .id("agents-tool")
            .size_full()
            .min_w(px(0.))
            .track_focus(&state.focus)
            .tab_index(0)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if let Some(state) = &this.side.agents {
                        state.focus.focus(window, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.side.agents.as_ref().is_some_and(|s| s.focus.is_focused(window))
                    && this.agent_key(&event.keystroke.key, cx)
                {
                    cx.stop_propagation();
                }
            }));
        let mut body = v_flex()
            .id("agents-overview")
            .debug_selector(|| "agents-overview".into())
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_y_scroll()
            .track_scroll(&state.overview_scroll)
            .px_2()
            .py_2()
            .gap_2()
            .text_size(px(13.))
            .text_color(p.foreground);
        if let Some(error) = &state.error {
            body = body.child(div().text_color(p.destructive).child(error.clone()));
        }
        if let Some(error) = &state.action_error {
            body = body.child(div().text_color(p.destructive).child(error.clone()));
        }
        if self.runs(&state.id).is_none() {
            body = body.child("Read-only while the Nexus app owns the store. Take over to control agents here.");
        }
        if let Some(error) = &self.side.side_chat_error {
            body = body.child(div().text_color(p.destructive).child(error.clone()));
        }

        let Some(crew) = &state.crew else {
            return tool
                .child(
                    body.child(super::loading::crew_loading(p, cx.reduce_motion()))
                        .children(self.render_pull_section(p, cx)),
                )
                .into_any_element();
        };
        // What waits on the person stays pinned on top, whatever the list below scrolls to: the agents that ask, and a
        // pull request that needs a fix. Then one fold per kind, most urgent first: the agents, their commands, the
        // pull requests, the side chats. The lead's row always shows, so the tab is never empty. The session's facts
        // follow in the dock.
        let needs: Vec<AnyElement> = self
            .render_needs_cards(crew, p, cx)
            .into_iter()
            .chain(self.render_pull_fix(p, cx))
            .collect();
        let zone = (!needs.is_empty()).then(|| {
            v_flex()
                .id("needs-you-zone")
                .flex_none()
                .max_h(relative(0.4))
                .overflow_y_scroll()
                .px_2()
                .pt_2()
                .gap_2()
                .text_size(px(13.))
                .text_color(p.foreground)
                .children(needs)
        });
        let focused = state.focus.is_focused(window);
        body = body.child(self.render_agents_section(crew, state, p, width, focused, cx));
        body = body.children(self.render_commands_section(crew, state, p, width, cx));
        body = body.children(self.render_pull_section(p, cx));
        body = body.child(self.render_side_chats(state, p, cx));
        tool.children(zone)
            .child(body)
            .children(self.render_agent_facts(p, cx))
            .into_any_element()
    }
}
