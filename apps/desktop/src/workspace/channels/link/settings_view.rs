use super::super::view::{action, title};
use super::*;
use crate::palette::Palette;
use gpui_kit::component::{h_flex, v_flex};

impl Channels {
    pub(in crate::workspace::channels) fn slack_banner(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        let label = if let Some(problem) = self.link.problem {
            problem
        } else if let Some(busy) = self.link.busy {
            busy.label()
        } else {
            let status = self.link.status.as_ref()?;
            if status.linked {
                "Slack connected"
            } else if status.unlinking {
                "Slack disconnection pending"
            } else {
                "Posts use the app with your name. Slack DMs stay in Slack."
            }
        };
        let button = if self.link.status.as_ref().is_some_and(|s| !s.linked && !s.unlinking) {
            "Connect Slack"
        } else {
            "Slack settings"
        };
        Some(
            h_flex()
                .px(px(12.))
                .py(px(5.))
                .gap(px(8.))
                .flex_none()
                .text_size(px(12.))
                .text_color(p.secondary)
                .bg(p.hover)
                .child(div().truncate().child(label))
                .when(self.link.busy.is_none() && self.writing.is_none(), |bar| {
                    bar.child(
                        action("slack-settings", button, p).on_click(cx.listener(|this, _, _, cx| {
                            this.link.expanded = true;
                            cx.notify();
                        })),
                    )
                }),
        )
    }

    pub(in crate::workspace::channels) fn slack_settings(&self, p: Palette, cx: &Context<Self>) -> Div {
        let status = self.link.status.as_ref();
        let mut form = v_flex()
            .w_full()
            .max_w(px(480.))
            .gap(px(14.))
            .p(px(24.))
            .text_color(p.secondary);
        let (heading, copy, button, operation) = match status {
            Some(s) if s.unlinking => (
                "Slack disconnection pending",
                "Nexus disabled the link. Retry to revoke the remaining access.",
                "Retry disconnect",
                Action::Disconnect,
            ),
            Some(s) if s.linked => (
                "Slack connected",
                "Disconnecting stops posts as you and revokes the Channels agent link.",
                "Disconnect Slack",
                Action::Disconnect,
            ),
            Some(_) => (
                "Connect Slack",
                "Post as yourself. Slack can grant access to send messages, open and read DMs, search messages, and update your status and Do Not Disturb settings.",
                "Allow and connect Slack",
                Action::Connect,
            ),
            None => (
                "Slack settings",
                "Check your connection to this workspace.",
                "Retry",
                Action::Retry,
            ),
        };
        form = form.child(title(heading, p)).child(copy);
        if let Some(user) = status.and_then(|s| s.slack_user_id.clone()) {
            form = form.child(format!("Slack user {user}"));
        }
        if operation == Action::Connect {
            form = form
                .child("By connecting, you also allow Nexus Channels to start, read and steer cloud sessions as you.")
                .child("Use the same email address for Slack and Nexus.");
        }
        if let Some(problem) = self.link.problem {
            form = form.child(div().text_color(p.status_failed).child(problem));
        }
        if let Some(busy) = self.link.busy {
            form = form.child(busy.label());
            if busy == Progress::Checking {
                form = form.child(
                    action("skip-check", "Continue without Slack", p)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_intro(cx))),
                );
            } else if busy == Progress::Waiting {
                form = form.child(
                    action("cancel-link", "Cancel connection", p)
                        .on_click(cx.listener(|this, _, w, cx| this.link_action(Action::Disconnect, w, cx))),
                );
            }
        } else {
            form = form.child(
                h_flex()
                    .gap(px(12.))
                    .child(
                        action("apply-link", button, p)
                            .bg(p.selected)
                            .text_color(p.strong)
                            .on_click(cx.listener(move |this, _, w, cx| this.link_action(operation, w, cx))),
                    )
                    .child(
                        action(
                            "skip-link",
                            if operation == Action::Connect {
                                "Skip for now"
                            } else {
                                "Back to Channels"
                            },
                            p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_intro(cx))),
                    ),
            );
        }
        v_flex().flex_1().items_center().justify_center().child(form)
    }
}
