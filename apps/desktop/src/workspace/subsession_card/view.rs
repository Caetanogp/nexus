//! A subsession's block in its parent's transcript (board P1 of the "Subsessions in the parent" design page): the
//! canon's sub-agent row as its head, which folds the block, and under it, open, what the child does.
//!
//! - Running: the task card (the prompt the parent wrote, the child's branch, Open), the tools it used, what it last
//!   said, its plan, the step it runs now, then Message and Stop.
//! - Needs you: what it asks, and the approval card's answers.
//! - Finished: its result, branch and Tests line, then Merge, Review diff and Open PR, with Open and Discard in ⋯.
//!
//! Nothing here is a box with a fill: the task card and the plan are hairline outlines, so the block reads the same on
//! an opaque and a see-through window. The fold snaps the row's height, as the transcript's folds do
//! (`code_folds.rs`); the chevron turns over `COLLAPSE` and the body fades in over `UI_LONG` (`motion::arrive`).

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::MenuTrigger;
use super::super::code_dock::{action_button, agent_name, answer_button, menu_box, menu_row, todo_row};
use super::super::overlay::{Overlay, OverlaySlot};
use super::super::{View, Workspace, session_message_body};
use super::block::{self, Placed};
use super::rules::{CardState, SubsessionCardAction};
use super::{Card, card};
use crate::palette::Palette;
use crate::tokens;

/// Where the lines under the head start: past the head's padding, its mark and the gap, so they hang at the title.
const HANG: f32 = 32.;

/// The block for subsession `child`, at transcript row `ix`.
pub(in crate::workspace) fn render(
    ws: &Workspace,
    ix: usize,
    child: &str,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let View::Code(view) = &ws.view else {
        return div().into_any_element();
    };
    let cards = &view.subsessions;
    let card = card(ws, cards, child, crate::code::now_ms());
    let menu_open = ws.overlay.subsession_menu().is_some_and(|open| open == child);
    let body = card.open.map(|fold| {
        let body = v_flex()
            .w_full()
            .min_w(px(0.))
            .pl(px(HANG))
            .pr(px(8.))
            .pt(px(2.))
            .pb(px(6.))
            .gap(px(8.))
            .children(match card.state {
                CardState::Running => running(&card, ix, child, palette, cx),
                CardState::Needs => needs(&card, ix, child, palette, cx),
                _ => finished(ws, &card, ix, child, cards.results.get(child), menu_open, palette, cx),
            });
        session_message_body::with_entrance(
            body,
            ElementId::NamedInteger(format!("subsession-open-{child}").into(), fold.turn),
            fold.opened_recently(),
            |body, id| crate::motion::arrive(body, id, 4.),
        )
    });
    v_flex()
        .id(("subsession-card", ix))
        .debug_selector({
            let child = child.to_string();
            move || format!("subsession-card-{child}")
        })
        .my(px(2.))
        .w_full()
        .child(head(&card, ix, child, palette, cx))
        .children(body)
        .into_any_element()
}

/// The canon's sub-agent row: state, name, the agent's logo and model, what it changed, how it stands, its time and
/// the chevron. A click folds the block or opens it.
fn head(card: &Card, ix: usize, child: &str, palette: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
    let toggle = child.to_string();
    let selector = format!("subsession-card-head-{child}");
    let shows_result = !matches!(card.state, CardState::Running | CardState::Needs);
    h_flex()
        .id(("subsession-card-head", ix))
        .debug_selector(move || selector)
        .w_full()
        .min_w(px(0.))
        .h(px(tokens::ROW_HEIGHT))
        .gap(px(8.))
        .px(px(8.))
        .rounded(px(tokens::ROW_RADIUS))
        .text_size(px(13.5))
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .child(if card.cloud {
            // A cloud child leads with the cloud mark (board W2); its state is the words at the right end.
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(Lucide::Cloud).size(px(14.)).text_color(palette.icon))
                .into_any_element()
        } else {
            super::super::crew_line::mark_view(card.state.mark(), palette)
        })
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.foreground)
                .child(card.title.clone()),
        )
        .children(card.agent.map(|agent| {
            let name = match &card.model {
                Some(model) => format!("{} · {model}", agent_name(agent)),
                None => agent_name(agent).to_string(),
            };
            h_flex()
                .flex_none()
                .gap(px(4.))
                .text_size(px(12.5))
                .text_color(palette.text_2())
                .child(super::super::model_menu::maker_mark(
                    super::super::new_code::agent_maker(agent),
                    12.,
                    palette,
                ))
                .child(name)
        }))
        .child(div().flex_1())
        .children(card.changes.map(|changes| {
            h_flex()
                .flex_none()
                .gap(px(4.))
                .font_family("monospace")
                .text_size(px(11.5))
                .child(
                    div()
                        .text_color(Palette::success())
                        .child(format!("+{}", changes.added)),
                )
                .child(
                    div()
                        .text_color(palette.destructive)
                        .child(format!("\u{2212}{}", changes.removed)),
                )
        }))
        .children(card.state.word().map(|word| {
            div()
                .flex_none()
                .text_size(px(12.5))
                .text_color(if card.state == CardState::Needs {
                    palette.foreground
                } else {
                    palette.text_2()
                })
                .child(word)
        }))
        // Open, the step line under the head says it instead.
        .children(card.note.filter(|_| card.open.is_none()).map(|note| {
            div().flex_none().text_size(px(12.5)).child(crate::motion::shimmer(
                SharedString::from(format!("subsession-note-{ix}")),
                note.to_string(),
                palette.text_2(),
                palette.foreground,
            ))
        }))
        .children(card.time.clone().map(|time| faint(time, palette)))
        .child(super::super::disclosure(
            ("subsession-card-chevron", ix),
            card.open.is_some(),
            palette.icon,
        ))
        .on_click(cx.listener(move |this, _, _, cx| {
            let View::Code(view) = &mut this.view else { return };
            view.subsessions.toggle(&toggle);
            let place = nexus_desktop_code_view::result_bodies::Place::Card(toggle.clone());
            let open = view.subsessions.is_open(&toggle);
            if !open {
                view.result_bodies.close(&place);
            }
            view.list.remeasure_items(ix..ix + 1);
            cx.notify();
            if shows_result
                && open
                && let Some(result) = view.subsessions.results.get(&toggle).cloned()
            {
                super::super::session_result_body::opened(this, place, result, cx);
            }
        }))
}

/// A running child: its task card, the tools it used, what it last said, its plan, the step now, Message and Stop.
fn running(card: &Card, ix: usize, child: &str, palette: Palette, cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let mut parts = Vec::new();
    match &card.prompt {
        Some(prompt) => parts.push(task_card(card, prompt, ix, child, palette, cx).into_any_element()),
        None => parts.extend(
            card.branch
                .clone()
                .map(|branch| branch_line(branch, palette).into_any_element()),
        ),
    }
    if let Some(tools) = &card.tools {
        let open = child.to_string();
        parts.push(
            h_flex()
                .id(("subsession-tools", ix))
                .h(px(24.))
                .gap(px(2.))
                .text_size(px(13.5))
                .text_color(palette.text_2())
                .cursor_pointer()
                .hover(|style| style.text_color(palette.foreground))
                .child(tools.clone())
                .child(Icon::new(Lucide::ChevronRight).size(px(14.)).text_color(palette.icon))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.subsession_card_action(&open, SubsessionCardAction::Open, window, cx);
                }))
                .into_any_element(),
        );
    }
    if let Some(said) = &card.said {
        parts.push(sentence(said.clone(), palette).into_any_element());
    }
    if !card.plan.is_empty() {
        parts.push(
            v_flex()
                .w_full()
                .py(px(4.))
                .rounded(px(tokens::radius::CARD))
                .border_1()
                .border_color(palette.border)
                .children(card.plan.iter().map(|todo| todo_row(todo, palette).px(px(12.))))
                .into_any_element(),
        );
    }
    if let Some(step) = &card.step {
        parts.push(
            div()
                .h(px(24.))
                .flex()
                .items_center()
                .text_size(px(13.5))
                .child(crate::motion::shimmer(
                    SharedString::from(format!("subsession-step-{ix}")),
                    step.clone(),
                    palette.text_2(),
                    palette.foreground,
                ))
                .into_any_element(),
        );
    }
    parts.extend(actions_row(
        card,
        ix,
        child,
        &block::place(card.state, &card.actions),
        false,
        palette,
        cx,
    ));
    parts
}

/// A child that needs the person: what it asks, and the answers.
fn needs(card: &Card, ix: usize, child: &str, palette: Palette, cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let mut parts = Vec::new();
    if let Some(step) = &card.step {
        parts.push(sentence(step.clone(), palette).into_any_element());
    }
    parts.extend(actions_row(
        card,
        ix,
        child,
        &block::place(card.state, &card.actions),
        false,
        palette,
        cx,
    ));
    parts
}

/// A finished child: its result, branch and Tests line, then its actions.
#[allow(clippy::too_many_arguments)]
fn finished(
    ws: &Workspace,
    card: &Card,
    ix: usize,
    child: &str,
    result: Option<&nexus_workbench::session_results::ReadResult>,
    menu_open: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Vec<AnyElement> {
    use super::super::session_result_body;
    use nexus_desktop_code_view::result_bodies::Place;

    let mut parts = Vec::new();
    let place = Place::Card(child.to_string());
    if let Some(result) = result.filter(|result| !result.text.is_empty()) {
        let text = session_result_body::render(
            ws,
            place.clone(),
            format!("subsession-result-{child}"),
            result,
            palette,
            cx,
        );
        parts.push(session_message_body::with_entrance(
            text,
            ("subsession-finished", ix),
            card.finished_now,
            |body, id| crate::motion::arrive(body, id, 4.),
        ));
    }
    let body_tests = result.and_then(|result| session_result_body::body_tests(ws, &place, result));
    let tests = card.tests.as_ref().filter(|tests| Some(*tests) != body_tests.as_ref());
    if card.branch.is_some() || card.changes.is_some() || tests.is_some() {
        parts.push(
            h_flex()
                .w_full()
                .min_w(px(0.))
                .gap(px(8.))
                .children(card.branch.clone().map(|branch| branch_line(branch, palette)))
                .children(card.changes.map(|changes| faint(changes.files_label(), palette)))
                .children(tests.map(|tests| {
                    div()
                        .debug_selector(|| "subsession-tests".into())
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette.text_3())
                        .child(format!("· {tests}"))
                }))
                .into_any_element(),
        );
    }
    parts.extend(actions_row(
        card,
        ix,
        child,
        &block::place(card.state, &card.actions),
        menu_open,
        palette,
        cx,
    ));
    parts
}

/// The task card: the prompt the parent wrote (two lines, or all of it after "Show more"), and a foot with the
/// child's branch and Open.
fn task_card(
    card: &Card,
    prompt: &str,
    ix: usize,
    child: &str,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let folds = block::prompt_folds(prompt);
    let more = child.to_string();
    let open = child.to_string();
    v_flex()
        .w_full()
        .rounded(px(tokens::radius::CARD))
        .border_1()
        .border_color(palette.border)
        .child(
            div()
                .w_full()
                .px(px(14.))
                .pt(px(10.))
                .when(!folds, |text| text.pb(px(10.)))
                .text_size(px(13.5))
                .line_height(px(20.))
                .text_color(palette.text_2())
                .when(folds && !card.prompt_open, |text| text.line_clamp(2).text_ellipsis())
                .child(prompt.to_string()),
        )
        .when(folds, |task| {
            task.child(
                div()
                    .id(("subsession-prompt-more", ix))
                    .px(px(14.))
                    .pt(px(4.))
                    .pb(px(10.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground)
                    .cursor_pointer()
                    .child(if card.prompt_open { "Show less" } else { "Show more" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let View::Code(view) = &mut this.view {
                            view.subsessions.toggle_prompt(&more);
                            view.list.remeasure_items(ix..ix + 1);
                            cx.notify();
                        }
                    })),
            )
        })
        .child(
            h_flex()
                .w_full()
                .min_w(px(0.))
                .h(px(36.))
                .px(px(14.))
                .gap(px(8.))
                .border_t_1()
                .border_color(palette.border)
                .children(card.branch.clone().map(|branch| branch_line(branch, palette)))
                .child(div().flex_1())
                .child(
                    h_flex()
                        .id(("subsession-open", ix))
                        .flex_none()
                        .gap(px(2.))
                        .text_size(px(12.5))
                        .text_color(palette.text_2())
                        .cursor_pointer()
                        .hover(|style| style.text_color(palette.foreground))
                        .child(SubsessionCardAction::Open.label())
                        .child(Icon::new(Lucide::ArrowUpRight).size(px(13.)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.subsession_card_action(&open, SubsessionCardAction::Open, window, cx);
                        })),
                ),
        )
}

/// The row of buttons, and the ⋯ menu when `placed` has one. Merge is the one primary; the approval's Allow is its
/// main answer.
fn actions_row(
    card: &Card,
    ix: usize,
    child: &str,
    placed: &Placed,
    menu_open: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    if placed.row.is_empty() && placed.more.is_empty() {
        return None;
    }
    let buttons = placed.row.iter().map(|&action| {
        let child = child.to_string();
        let id = SharedString::from(format!("subsession-{ix}-{action:?}"));
        let button = if action.answers() {
            answer_button(
                id,
                action.label(),
                action == SubsessionCardAction::Allow,
                !card.answering,
                palette,
            )
        } else {
            let icon = match action {
                SubsessionCardAction::Message => Some(Lucide::MessageSquare),
                SubsessionCardAction::Stop => Some(Lucide::Square),
                SubsessionCardAction::Open => Some(Lucide::ArrowUpRight),
                SubsessionCardAction::OpenPr => Some(Lucide::GitPullRequest),
                SubsessionCardAction::ReviewDiff => Some(Lucide::FileDiff),
                _ => None,
            };
            action_button(id, icon, action.label(), action == SubsessionCardAction::Merge, palette)
        };
        button
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.subsession_card_action(&child, action, window, cx);
            }))
            .into_any_element()
    });
    let buttons: Vec<AnyElement> = buttons.collect();
    let more = (!placed.more.is_empty()).then(|| more_menu(&placed.more, ix, child, menu_open, palette, cx));
    Some(
        h_flex()
            .w_full()
            .pt(px(2.))
            .gap(px(4.))
            .flex_wrap()
            .children(buttons)
            .children(more)
            .into_any_element(),
    )
}

/// The ⋯ button and, open, its menu under it: Open the subsession, or Discard it (its branch stays).
fn more_menu(
    more: &[SubsessionCardAction],
    ix: usize,
    child: &str,
    open: bool,
    palette: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let is_open = child.to_string();
    let toggle = child.to_string();
    let trigger = h_flex()
        .id(("subsession-more", ix))
        .flex_none()
        .px(px(5.))
        .py(px(3.))
        .rounded(px(tokens::radius::CONTROL))
        .cursor_pointer()
        .when(open, |button| button.bg(palette.hover))
        .hover(|style| style.bg(palette.hover))
        .child(Icon::new(Lucide::Ellipsis).size(px(13.)).text_color(if open {
            palette.foreground
        } else {
            palette.muted
        }))
        .menu_trigger(
            open,
            cx,
            move |this: &Workspace| this.overlay.subsession_menu().is_some_and(|menu| *menu == is_open),
            move |this, _, cx| {
                if this.overlay.close_subsession_menu().is_none() {
                    this.open_overlay(Overlay::SubsessionMenu(toggle.clone()));
                }
                cx.notify();
            },
        );
    let menu = open.then(|| {
        let rows = more.iter().map(|&action| {
            let child = child.to_string();
            let (label, hint) = match action {
                SubsessionCardAction::Open => ("Open subsession", None),
                SubsessionCardAction::Discard => ("Discard", Some("Archives it. Its branch stays.")),
                other => (other.label(), None),
            };
            menu_row(
                SharedString::from(format!("subsession-menu-{ix}-{action:?}")),
                label.into(),
                hint.map(SharedString::from),
                false,
                palette,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.overlay.close_subsession_menu();
                this.subsession_card_action(&child, action, window, cx);
                cx.notify();
            }))
        });
        let rows: Vec<_> = rows.collect();
        div().absolute().left_0().top(px(26.)).child(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        menu_box("subsession-menu", 220., palette)
                            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                this.overlay.close_subsession_menu();
                                cx.notify();
                            }))
                            .children(rows),
                    ),
            )
            .with_priority(1),
        )
    });
    div().relative().child(trigger).children(menu).into_any_element()
}

/// One sentence of the child's in the block's body: what it last said, or what it asks.
fn sentence(text: String, palette: Palette) -> impl IntoElement {
    div()
        .w_full()
        .text_size(px(14.))
        .line_height(px(22.))
        .text_color(palette.foreground)
        .child(text)
}

/// The child's branch, with its mark: "nexus/rounding-fix-c3d4 → main".
fn branch_line(branch: String, palette: Palette) -> impl IntoElement {
    h_flex()
        .min_w(px(0.))
        .gap(px(6.))
        .text_color(palette.text_3())
        .child(Icon::new(Lucide::GitBranch).size(px(13.)).text_color(palette.text_3()))
        .child(faint(branch, palette).flex_initial().min_w(px(0.)).truncate())
}

/// Monospace meta text: a branch, a time.
fn faint(text: String, palette: Palette) -> Div {
    div()
        .flex_none()
        .font_family("monospace")
        .text_size(px(11.5))
        .text_color(palette.text_3())
        .child(text)
}
