//! The card of a Claude account's cloud approval (`subscriptions/cloud_step.rs`), under its row. Right after a
//! sign-in it is the sign-in's second step (page `pag_XCayg1FnmUri`, board A1); from the row's menu it names the
//! account to approve as (A2). It says why a cloud machine needs its own approval, never the token.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::subscriptions::cloud_step::{Approving, Step};
use super::super::{palette, ui};
use super::AgentsPage;
use super::sign_in_card::{Mark, mark};

/// Why a cloud machine can't use this computer's sign-in, in one line.
pub(super) const WHY: &str = "Your computer's sign-in can't be shared with a cloud machine: each would sign the other \
                              out. This approval is a separate sign-in that only runs Claude, kept in this computer's \
                              keychain and on your cloud machines.";

/// What the card draws, read from the approval once.
#[derive(Clone, Debug)]
pub(super) struct Shown {
    pub key: String,
    email: Option<String>,
    step: Step,
    link: Option<String>,
    after_sign_in: bool,
}

impl Shown {
    pub(super) fn of(approving: &Approving) -> Shown {
        Shown {
            key: approving.key(),
            email: approving.email.clone(),
            step: approving.step.clone(),
            link: approving.link.clone(),
            after_sign_in: approving.after_sign_in,
        }
    }
}

/// The second line of the waiting step.
pub(super) fn waiting_line(email: Option<&str>, after_sign_in: bool) -> String {
    let lasts = "It lets your cloud machines run Claude on this plan for one year.";
    match email.filter(|_| !after_sign_in) {
        Some(email) => format!("Approve as {email} in the browser that opened. {lasts}"),
        None => format!("Approve in the browser that just opened. {lasts}"),
    }
}

pub(super) fn card(page: &AgentsPage, shown: &Shown, reduce_motion: bool, cx: &mut Context<AgentsPage>) -> AnyElement {
    let palette = palette(cx);
    let id = |what: &str| SharedString::from(format!("plans-cloud-{what}-{}", shown.key));
    let plans = page.plans.clone();
    let action =
        |label: &'static str, what: &str, primary: bool, run: fn(&mut super::Plans, &mut Context<super::Plans>)| {
            let plans = plans.clone();
            let button = if primary {
                ui::button(id(what), label, palette)
            } else {
                ui::ghost_button(id(what), label, palette)
            };
            button
                .on_click(move |_, _, cx| plans.update(cx, run))
                .into_any_element()
        };
    let line = |mark_of: Mark, title: String, detail: Option<String>, what: &str| {
        h_flex()
            .gap(px(10.))
            .items_start()
            .child(mark(mark_of, id(what), reduce_motion, palette))
            .child(
                v_flex()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).text_color(palette.foreground).child(title))
                    .children(detail.map(|detail| ui::setting_detail(detail, palette))),
            )
    };
    let mut steps = v_flex().gap(px(8.));
    if shown.after_sign_in {
        let name = shown.email.clone().unwrap_or_else(|| "your Claude account".into());
        steps = steps.child(line(Mark::Done, format!("Signed in as {name}"), None, "signed-in"));
    }
    let body = match &shown.step {
        Step::Failed(why) => v_flex()
            .gap(px(12.))
            .child(steps)
            .child(ui::error_line(why.clone(), palette))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(action("Try again", "again", true, |plans, cx| plans.approve_again(cx)))
                    .child(div().flex_1())
                    .child(action("Close", "close", false, |plans, cx| plans.close_approval(cx))),
            ),
        Step::Saving => {
            v_flex()
                .gap(px(12.))
                .child(steps.child(line(Mark::Current, "Saving the approval".into(), None, "saving")))
        }
        Step::Waiting => {
            let open = shown.link.clone().map(|link| {
                ui::button(id("open"), "Open the browser again", palette)
                    .on_click(move |_, _, cx| crate::external_link::open(&link, cx))
                    .into_any_element()
            });
            v_flex()
                .gap(px(12.))
                .child(steps.child(line(
                    Mark::Current,
                    "Allow cloud sessions".into(),
                    Some(waiting_line(shown.email.as_deref(), shown.after_sign_in)),
                    "waiting",
                )))
                .child(
                    div()
                        .pl(px(10.))
                        .border_l_2()
                        .border_color(palette.border)
                        .child(ui::setting_detail(WHY, palette)),
                )
                .child(
                    h_flex()
                        .gap(px(8.))
                        .child(div().flex_1())
                        .child(action("Not now", "not-now", false, |plans, cx| {
                            plans.close_approval(cx)
                        }))
                        .children(open),
                )
        }
    };
    div()
        .debug_selector(|| "plans-cloud-card".into())
        .px(px(16.))
        .pb(px(14.))
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_waiting_step_names_whom_to_approve_as_unless_a_sign_in_just_did() {
        assert_eq!(
            waiting_line(Some("ana@personal.dev"), false),
            "Approve as ana@personal.dev in the browser that opened. It lets your cloud machines run Claude on this \
             plan for one year."
        );
        assert!(waiting_line(Some("ana@personal.dev"), true).starts_with("Approve in the browser that just opened."));
        assert!(!WHY.contains("token"), "the screens say approval, never token");
    }
}
