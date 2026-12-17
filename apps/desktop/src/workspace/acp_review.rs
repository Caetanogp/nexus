//! Human confirmation for an agent-proposed local ACP profile.

use std::path::PathBuf;

use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::acp_profile::{REVIEW_WARNING, ToolGroup};
use uuid::Uuid;

use crate::pages::ui;
use crate::ui::{palette::Palette, tokens};
use crate::workspace::glass::FloatingGround;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Preparation {
    Ready,
    Blocked,
    Failed,
}

/// A local projection of the pending review. Environment values stay with the registry adapter.
pub(crate) struct ReviewDetails {
    pub name: String,
    pub executable: Result<PathBuf, &'static str>,
    pub args: Vec<String>,
    pub working_folder: Option<PathBuf>,
    pub environment_names: Vec<String>,
    pub preparation: Preparation,
    pub requested_groups: Vec<ToolGroup>,
    pub tools_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReviewDecision {
    ApproveAndSave,
    Decline,
    Dismissed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReviewSubmission {
    pub proposal_id: Uuid,
    pub decision: ReviewDecision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReviewError {
    Stale,
    SaveFailed,
}

type Submit = Box<dyn Fn(ReviewSubmission, &mut Window, &mut App) -> Task<Result<(), ReviewError>>>;

struct Open {
    id: Uuid,
    details: DisplayDetails,
    stage: Stage,
    hidden: bool,
    submit: Submit,
}

enum Stage {
    Pending,
    Submitting(ReviewDecision),
    Failed(ReviewError),
}

pub(crate) struct AcpReviewDialog {
    is_current: fn(Uuid, &App) -> bool,
    open: Option<Open>,
    retry: Option<(Uuid, bool)>,
    // The presentation also changes if the adapter presents the same proposal again.
    presentation: usize,
    previous_focus: Option<FocusHandle>,
    focus: FocusHandle,
    decline: FocusHandle,
    primary: FocusHandle,
    scroll: ScrollHandle,
}

impl AcpReviewDialog {
    pub(crate) fn new(is_current: fn(Uuid, &App) -> bool, cx: &mut Context<Self>) -> Self {
        Self {
            is_current,
            open: None,
            retry: None,
            presentation: 0,
            previous_focus: None,
            focus: cx.focus_handle(),
            decline: cx.focus_handle(),
            primary: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// The callback rechecks the owner epoch and exact review before committing. Approval returns
    /// success after the registry write. The callback must not update this entity synchronously.
    pub(crate) fn present(
        &mut self,
        proposal_id: Uuid,
        details: ReviewDetails,
        submit: impl Fn(ReviewSubmission, &mut Window, &mut App) -> Task<Result<(), ReviewError>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.id == proposal_id && matches!(open.stage, Stage::Submitting(_)))
        {
            return;
        }
        if !self.is_open() {
            self.previous_focus = window.focused(cx);
        }
        self.retry = None;
        self.presentation += 1;
        self.scroll = ScrollHandle::new();
        self.open = Some(Open {
            id: proposal_id,
            details: DisplayDetails::new(details),
            stage: Stage::Pending,
            hidden: false,
            submit: Box::new(submit),
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn retry_load(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.retry = Some((id, true));
        cx.notify();
    }

    /// Drop a withdrawn review. The adapter revokes its authority before calling this method.
    pub(crate) fn invalidate(&mut self, proposal_id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.retry.is_some_and(|(id, _)| id == proposal_id) {
            self.retry = None;
            cx.notify();
        }
        if self.open.as_ref().is_some_and(|open| open.id == proposal_id) {
            self.close(window, cx);
        }
    }

    #[cfg(test)]
    fn has_review(&self) -> bool {
        self.open.is_some()
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.as_ref().is_some_and(|review| !review.hidden)
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.restore_focus(window, cx);
        cx.notify();
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous_focus = self.previous_focus.take();
        if self.focus.contains_focused(window, cx)
            && let Some(previous) = previous_focus
        {
            previous.focus(window, cx);
        }
    }

    fn submit(&mut self, presentation: usize, decision: ReviewDecision, window: &mut Window, cx: &mut Context<Self>) {
        if presentation != self.presentation {
            return;
        }
        let Some(open) = &mut self.open else { return };
        if open.hidden {
            return;
        }
        match open.stage {
            Stage::Submitting(_) if decision == ReviewDecision::Dismissed => {
                open.hidden = true;
                self.restore_focus(window, cx);
                cx.notify();
                return;
            }
            _ if decision == ReviewDecision::Dismissed => {
                self.retry = Some((open.id, false));
                self.close(window, cx);
                return;
            }
            Stage::Pending | Stage::Failed(ReviewError::SaveFailed)
                if decision != ReviewDecision::ApproveAndSave || open.details.can_approve() => {}
            _ => return,
        }
        open.stage = Stage::Submitting(decision);
        let submission = ReviewSubmission {
            proposal_id: open.id,
            decision,
        };
        self.focus.focus(window, cx);
        cx.notify();

        let proposal_id = submission.proposal_id;
        let answer = (open.submit)(submission, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = answer.await;
            // The originating window or review can disappear while the registry finishes.
            this.update_in(cx, |this, window, cx| {
                if this.presentation != presentation {
                    return;
                }
                if !(this.is_current)(proposal_id, cx) {
                    this.close(window, cx);
                    return;
                }
                let Some(open) = &mut this.open else { return };
                match result {
                    Ok(()) => this.close(window, cx),
                    Err(error) => {
                        open.stage = Stage::Failed(error);
                        if std::mem::take(&mut open.hidden) {
                            this.previous_focus = window.focused(cx);
                            this.focus.focus(window, cx);
                        }
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_key(&event.keystroke, event.is_held, window, cx) {
            window.prevent_default();
        }
    }

    #[cfg(test)]
    fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.handle_key(key, false, window, cx)
    }

    fn handle_key(&mut self, key: &Keystroke, held: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.open.as_ref().filter(|open| !open.hidden) else {
            return false;
        };
        if app_shortcut(key, cx) {
            return false;
        }
        let presentation = self.presentation;
        let pending = matches!(open.stage, Stage::Pending | Stage::Failed(ReviewError::SaveFailed));
        let primary_enabled =
            pending && (open.details.can_approve() || open.details.preparation == Preparation::Failed);
        let plain = !key.modifiers.modified();
        let tab = key.modifiers.number_of_modifiers() == u8::from(key.modifiers.shift);
        match key.key.as_str() {
            _ if plain && self.scroll_details(&key.key, cx) => {}
            _ if held => {}
            "escape" if plain => self.submit(presentation, ReviewDecision::Dismissed, window, cx),
            "tab" if tab && primary_enabled => {
                let next = if self.decline.is_focused(window) || (self.focus.is_focused(window) && key.modifiers.shift)
                {
                    &self.primary
                } else {
                    &self.decline
                };
                next.focus(window, cx);
            }
            "tab" if tab && (pending || matches!(open.stage, Stage::Failed(_))) => self.decline.focus(window, cx),
            "enter" | "space" if plain => {
                if self.primary.is_focused(window) && primary_enabled {
                    self.primary_action(presentation, window, cx);
                } else if self.decline.is_focused(window) {
                    let decision = if pending {
                        ReviewDecision::Decline
                    } else {
                        ReviewDecision::Dismissed
                    };
                    self.submit(presentation, decision, window, cx);
                }
            }
            _ => {}
        }
        cx.stop_propagation();
        true
    }

    fn primary_action(&mut self, presentation: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        if presentation != self.presentation || open.hidden {
            return;
        }
        if open.details.preparation == Preparation::Failed && matches!(open.stage, Stage::Pending) {
            crate::windows::acp_review::reopen(open.id, window, cx);
        } else {
            self.submit(presentation, ReviewDecision::ApproveAndSave, window, cx);
        }
    }

    fn scroll_details(&self, key: &str, cx: &mut Context<Self>) -> bool {
        let offset = self.scroll.offset();
        let bottom = -self.scroll.max_offset().y;
        let page = self.scroll.bounds().size.height;
        let row = px(tokens::ROW_HEIGHT);
        let y = match key {
            "up" => offset.y + row,
            "down" => offset.y - row,
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.),
            "end" => bottom,
            _ => return false,
        }
        .clamp(bottom, px(0.));
        if y != offset.y {
            self.scroll.set_offset(point(offset.x, y));
            cx.notify();
        }
        true
    }
}

pub(crate) fn app_shortcut(key: &Keystroke, cx: &App) -> bool {
    let modifiers = key.modifiers;
    if modifiers.number_of_modifiers() != 1 {
        return false;
    }
    match key.key.as_str() {
        "w" | "q" => modifiers.secondary(cx),
        "f4" => !cx.platform_info().is_mac() && modifiers.alt,
        _ => false,
    }
}

struct DisplayDetails {
    name: SharedString,
    executable: Result<SharedString, &'static str>,
    args: SharedString,
    working_folder: Option<SharedString>,
    environment_names: SharedString,
    preparation: Preparation,
    environment_missing: bool,
    requested_groups: SharedString,
    tools_enabled: bool,
}

impl DisplayDetails {
    fn new(details: ReviewDetails) -> Self {
        Self {
            name: details.name.into(),
            executable: details.executable.map(|path| literal(path).into()),
            args: lines(details.args.iter().map(literal)),
            working_folder: details.working_folder.map(|path| literal(path).into()),
            environment_names: lines(details.environment_names.iter().map(literal)),
            preparation: details.preparation,
            environment_missing: !details.environment_names.is_empty() && details.preparation != Preparation::Ready,
            requested_groups: lines(details.requested_groups.iter().map(group_name)),
            tools_enabled: details.tools_enabled,
        }
    }

    fn can_approve(&self) -> bool {
        self.executable.is_ok() && self.preparation == Preparation::Ready
    }
}

fn lines(values: impl IntoIterator<Item = impl std::borrow::Borrow<str>>) -> SharedString {
    let text = values.into_iter().collect::<Vec<_>>().join("\n");
    if text.is_empty() { "None".into() } else { text.into() }
}

fn group_name(group: &ToolGroup) -> &'static str {
    match group {
        ToolGroup::Subsessions => "Subsessions",
        ToolGroup::Memory => "Memory",
        ToolGroup::Terminal => "Terminal",
        ToolGroup::App => "App",
    }
}

fn field(label: &'static str, value: SharedString, mono: bool, palette: Palette) -> Div {
    v_flex()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .text_sm()
                .line_height(px(18.))
                .text_color(palette.muted)
                .child(label),
        )
        .child(
            div()
                .text_sm()
                .line_height(px(18.))
                .whitespace_normal()
                .when(mono, |line| line.font_family(tokens::CODE_FONT))
                .child(value),
        )
}

/// Quotes keep empty entries, whitespace and entry boundaries visible.
fn literal(value: impl std::fmt::Debug) -> String {
    format!("{value:?}")
}

impl Render for AcpReviewDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = self.open.as_ref().filter(|open| !open.hidden) else {
            let Some((id, failed)) = self.retry else {
                return div().into_any_element();
            };
            let label = if failed {
                "Retry ACP profile review"
            } else {
                "Review pending ACP profile"
            };
            let button = ui::permission_button("acp-review-reopen", label, false, true, crate::pages::palette(cx))
                .occlude()
                .on_click(move |_, window, cx| crate::windows::acp_review::reopen(id, window, cx));
            return deferred(
                div()
                    .absolute()
                    .top(px(tokens::ROW_HEIGHT * 2.))
                    .right_4()
                    .child(button),
            )
            .with_priority(3)
            .into_any_element();
        };
        let palette = crate::pages::palette(cx);
        let details = &open.details;
        let presentation = self.presentation;
        let pending = matches!(open.stage, Stage::Pending | Stage::Failed(ReviewError::SaveFailed));
        let failed = matches!(open.stage, Stage::Failed(ReviewError::Stale));
        let retry = details.preparation == Preparation::Failed;
        let primary_enabled = pending && (details.can_approve() || retry);

        let launch = v_flex()
            .flex_none()
            .gap_3()
            .p_3()
            .rounded(px(tokens::radius::CARD))
            .bg(ui::inset(palette))
            .child(match &details.executable {
                Ok(path) => field("Resolved executable", path.clone(), true, palette),
                Err(error) => {
                    field("Resolved executable", (*error).into(), false, palette).text_color(palette.destructive)
                }
            })
            .child(field("Literal arguments", details.args.clone(), true, palette));

        let mut body = v_flex()
            .id("acp-review-details")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .min_h_0()
            .gap_3()
            .child(launch);
        if let Some(folder) = &details.working_folder {
            body = body.child(field("Working folder", folder.clone(), true, palette).flex_none());
        }
        body = body
            .child(field("Environment names", details.environment_names.clone(), true, palette).flex_none())
            .child(
                field(
                    if details.tools_enabled {
                        "Requested Nexus tool groups"
                    } else {
                        "Requested Nexus tool groups (off, none granted)"
                    },
                    details.requested_groups.clone(),
                    false,
                    palette,
                )
                .flex_none(),
            );
        let details_pane = v_flex().relative().min_h_0().child(body.pr_3()).child(
            div().absolute().inset_0().child(
                Scrollbar::vertical(&self.scroll)
                    .id("acp-review-scrollbar")
                    .mode(ScrollbarMode::Always)
                    .viewport_from_layout(),
            ),
        );

        let status = match open.stage {
            Stage::Pending if retry => Some((
                "Nexus could not prepare this profile for approval.",
                palette.destructive,
            )),
            Stage::Pending if details.environment_missing => Some((
                "Desktop cannot save this profile until local configuration for its environment values is available.",
                palette.muted,
            )),
            Stage::Pending => None,
            Stage::Submitting(ReviewDecision::ApproveAndSave) => {
                Some(("Saving profile… Press Escape to hide this review.", palette.muted))
            }
            Stage::Submitting(_) => Some(("Closing review…", palette.muted)),
            Stage::Failed(ReviewError::Stale) => Some(("This proposal is no longer current.", palette.destructive)),
            Stage::Failed(ReviewError::SaveFailed) => {
                Some(("Nexus could not save this profile. Try again.", palette.destructive))
            }
        };

        let dismiss =
            cx.listener(move |this, _, window, cx| this.submit(presentation, ReviewDecision::Dismissed, window, cx));
        let decline = ui::permission_button(
            "acp-review-decline",
            if failed { "Close" } else { "Decline" },
            false,
            pending || failed,
            palette,
        )
        .track_focus(&self.decline)
        .when(pending || failed, |button| {
            button.on_click(cx.listener(move |this, _, window, cx| {
                let decision = if failed {
                    ReviewDecision::Dismissed
                } else {
                    ReviewDecision::Decline
                };
                this.submit(presentation, decision, window, cx);
            }))
        });
        let primary = ui::permission_button(
            if retry {
                "acp-review-retry"
            } else {
                "acp-review-approve"
            },
            if retry {
                "Retry review"
            } else if matches!(open.stage, Stage::Failed(ReviewError::SaveFailed)) {
                "Try again"
            } else {
                "Approve and save"
            },
            true,
            primary_enabled,
            palette,
        )
        .track_focus(&self.primary)
        .when(primary_enabled, |button| {
            button.on_click(cx.listener(move |this, _, window, cx| this.primary_action(presentation, window, cx)))
        });

        let card = v_flex()
            .id(("acp-review-dialog", presentation))
            .track_focus(&self.focus)
            .occlude()
            .w(px(520.))
            .max_w(relative(0.94))
            .max_h(relative(0.94))
            .p_6()
            .gap_4()
            .rounded(px(tokens::radius::MODAL))
            .floating_ground(tokens::radius::MODAL, palette.pop, false, &palette)
            .shadow(palette.pop_shadow(palette.border))
            .font_family(tokens::UI_FONT)
            .text_color(palette.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if presentation == this.presentation {
                    this.key_down(event, window, cx);
                } else {
                    cx.stop_propagation();
                }
            }))
            .child(
                v_flex()
                    .flex_none()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Review local ACP profile"),
                    )
                    .child(div().text_sm().text_color(palette.muted).child(details.name.clone())),
            )
            .child(details_pane)
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .line_height(px(18.))
                    .text_color(palette.muted)
                    .child(format!(
                        "Approve only if you trust this executable. It manages its own permissions. {REVIEW_WARNING}"
                    )),
            )
            .when_some(status, |card, (message, color)| {
                card.child(div().flex_none().text_sm().text_color(color).child(message))
            })
            .child(
                h_flex()
                    .flex_none()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(decline)
                    .when(!failed, |row| row.child(primary)),
            );

        deferred(
            div()
                .absolute()
                .inset_0()
                .size_full()
                .occlude()
                .bg(palette.scrim)
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, dismiss)
                .child(card),
        )
        .with_priority(5)
        .into_any_element()
    }
}

#[cfg(test)]
#[path = "acp_review_tests.rs"]
mod tests;
