//! New-session starter prompts and the subscription setup hint.
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{View, Workspace, glyph};
use crate::palette::Palette;
use nexus_desktop_core::setup_line;

const STARTERS: [(Lucide, &str, &str); 3] = [
    (
        Lucide::FileText,
        "Turn a PDF or a link into a summary doc",
        "Turn this into a summary doc: ",
    ),
    (
        Lucide::ChartColumn,
        "Build a small dashboard from a spreadsheet",
        "Build a small dashboard from this spreadsheet: ",
    ),
    (
        Lucide::Globe,
        "Make a one-page site for a project",
        "Make a one-page site for ",
    ),
];

impl Workspace {
    pub(super) fn offer_setup_line(&self) -> bool {
        matches!(self.view, View::NewCode)
            && !self.cloud_ui.on
            && self.code_form.starting.is_none()
            && self
                .code_form
                .access
                .as_ref()
                .is_some_and(|access| access.subscriptions)
            && self.plan_probe.waiting().is_empty()
            && matches!(self.plan_probe.plans(), Some(plans) if !plans.iter().any(|plan| plan.signed_in))
            && self.code_form.setup_line.shown()
    }

    pub(super) fn note_setup_start(&mut self) {
        if self.offer_setup_line() {
            self.code_form.setup_line.note_started();
            crate::paths::save_setup_line(self.code_form.setup_line);
        }
    }

    pub(super) fn render_setup_line(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.offer_setup_line() {
            return None;
        }
        // One quiet centred line under the where line, for people with no plan linked yet.
        Some(
            h_flex()
                .w_full()
                .h(px(20.))
                .justify_center()
                .gap(px(2.))
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(palette.muted)
                .child("Use your Claude or ChatGPT plan at no extra cost")
                .child(div().text_color(palette.faint).child(" · "))
                .child(
                    div()
                        .id("setup-plan-link")
                        .cursor_pointer()
                        .text_color(palette.foreground)
                        .hover(|style| style.underline())
                        .child("Link a plan")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_native(crate::pages::PageId::Subscriptions, window, cx);
                        })),
                )
                .child(
                    div()
                        .id("setup-line-dismiss")
                        .ml(px(2.))
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .child(glyph(Lucide::X, palette.faint).size(px(14.)))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Hide this for good").build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.code_form.setup_line.dismiss();
                            crate::paths::save_setup_line(this.code_form.setup_line);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_starters(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let code_sessions = self
            .projects
            .iter()
            .map(|project| project.sessions.len())
            .sum::<usize>()
            + self.code_list.archived.len();
        if !setup_line::newcomer(
            self.chat_sessions.state(cx).loaded(),
            self.code_list.loaded,
            self.chat_sessions.state(cx).list().len(),
            code_sessions,
        ) {
            return None;
        }
        // The recents' slot and row recipe: a quiet header, then one 32 row per example.
        Some(
            v_flex()
                .w_full()
                .child(
                    div()
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child("Start from an example"),
                )
                .children(STARTERS.into_iter().enumerate().map(|(index, (icon, label, prompt))| {
                    h_flex()
                        .id(("starter", index))
                        .h(px(32.))
                        .gap(px(8.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(palette.foreground)
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .child(glyph(icon, palette.icon).size(px(16.)))
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.composer
                                .text
                                .update(cx, |state, cx| state.set_value(prompt, window, cx));
                            this.composer.edit(cx, |composer, _| composer.empty = false);
                            this.focus_composer(window, cx);
                            cx.notify();
                        }))
                }))
                .into_any_element(),
        )
    }
}

#[cfg(all(test, feature = "grok"))]
mod tests {
    use core::prelude::v1::test;
    use std::sync::Arc;

    use nexus_workbench::{api::AgentInfo, event::SessionAgent, plans::PlanUsage};

    use super::*;
    use crate::code_run::AgentAccess;
    use crate::workspace::machine_source::MachineSource;

    #[gpui_kit::test]
    fn an_installed_grok_without_a_plan_login_leaves_the_setup_hint_visible(cx: &mut TestAppContext) {
        let _agents = crate::code_run::fixture_agents(vec![AgentInfo {
            agent: crate::agents::grok_for_test(),
            path: Some("/fixture/grok".into()),
            version: None,
            models: None,
            problem: None,
        }]);
        cx.update(gpui_kit::init);
        let (gateway, _gateway_events) = crate::gateway::Gateway::start();
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            Workspace::with_machine_source(
                Arc::new(gateway),
                events,
                arrivals,
                false,
                MachineSource::isolated(),
                window,
                cx,
            )
        });
        workspace.update_in(cx, |workspace, _, cx| {
            workspace.view = View::NewCode;
            workspace.cloud_ui.on = false;
            workspace.code_form.agent = crate::agents::grok_for_test();
            workspace.code_form.access = Some(AgentAccess {
                subscriptions: true,
                answer: None,
            });
            workspace.code_form.setup_line = setup_line::State::default();
            workspace.plan_probe.clear_waiting();
            let mut grok = PlanUsage::signed_out(crate::agents::grok_for_test(), None);
            workspace.plan_probe.set_reading(Some(Ok(vec![grok.clone()])));
            assert!(workspace.offer_setup_line());
            let palette = Palette::for_choice(crate::palette::ThemeChoice::Dark, WindowAppearance::Dark);
            assert!(workspace.render_setup_line(palette, cx).is_some());

            grok.signed_in = true;
            workspace.plan_probe.set_reading(Some(Ok(vec![grok])));
            assert!(!workspace.offer_setup_line());
        });
    }
}
