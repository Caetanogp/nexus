//! The start card's "Runs on" chip and "Don't ask again" menu, drawn: what they show and what each pick sends.
use nexus_workbench::event::{PermissionMode, SessionAgent};
use nexus_workbench::linked::cloud::Location;
use nexus_workbench::session_choice::StartChoice;

use super::*;

fn start(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, location: Option<Location>, cloud: bool) {
    cx.update(|_, cx| cx.set_reduce_motion(true));
    workspace.update(cx, |workspace, _| {
        workspace.projects[0].sessions[0].start_choices.push(StartChoice {
            id: "c_1".into(),
            title: "Run the e2e suite".into(),
            prompt: "Run the e2e suite".into(),
            agent: SessionAgent::Codex,
            via: None,
            model: None,
            permission_mode: PermissionMode::Default,
            workspace: "/a/very/long/path/to/the/projects/folder/of/this/person/that/runs/past/the/card/edge/repo"
                .into(),
            can_remember: true,
            cross_project: false,
            review: None,
            location,
            cloud,
        })
    });
    draw(cx);
    present(cx);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let point = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    cx.simulate_click(point, Modifiers::none());
    draw(cx);
    present(cx);
}

/// The line beside the chip keeps to one row: no taller than the 28px chip, where two rows of text would be.
fn assert_one_row(cx: &mut VisualTestContext) {
    let height =
        |cx: &mut VisualTestContext, selector| f32::from(cx.debug_bounds(selector).expect("drawn").size.height);
    let (line, chip) = (height(cx, "start-runs-on-line"), height(cx, "start-runs-on"));
    assert!(line <= chip, "the line is {line}px, the chip {chip}px");
}

#[gpui_kit::test]
fn a_cloud_request_opens_on_cloud_and_new_session_sends_it(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        start(&workspace, cx, Some(Location::Cloud), true);
        assert!(
            cx.debug_bounds("start-runs-on").is_some(),
            "the chip replaces the place line"
        );
        assert_one_row(cx);
        click(cx, "start-new");
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"c_1","choice":"new","remember":false,"location":"cloud"})]
    );
}

#[gpui_kit::test]
fn this_computer_picked_on_the_chip_starts_it_here(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        start(&workspace, cx, Some(Location::Cloud), true);
        let chip = cx.debug_bounds("start-runs-on").unwrap().center();
        cx.simulate_mouse_down(chip, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(chip, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert!(cx.debug_bounds("start-runs-on-cloud").is_some(), "Cloud can be picked");
        click(cx, "start-runs-on-here");
        assert!(
            cx.debug_bounds("start-runs-on-here").is_none(),
            "a pick closes the menu"
        );
        // The long place line truncates on one row instead of wrapping.
        assert_one_row(cx);
        click(cx, "start-new");
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"c_1","choice":"new","remember":false,"location":"local"})]
    );
}

#[gpui_kit::test]
fn with_cloud_closed_dont_ask_again_greys_cloud_and_saves_the_agents_place(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        start(&workspace, cx, Some(Location::Cloud), false);
        let button = cx.debug_bounds("start-options").unwrap().center();
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button, MouseButton::Left, Modifiers::none());
        draw(cx);
        present(cx);
        assert!(
            cx.debug_bounds("start-always-cloud-off").is_some(),
            "the cloud row stays, greyed"
        );
        assert!(cx.debug_bounds("start-always-cloud").is_none());
        click(cx, "start-always-cloud-off");
        click(cx, "start-always-agent");
    });
    assert_eq!(
        answers,
        vec![json!({
            "threadId":"lead","requestId":"c_1","choice":"new","remember":true,"location":"local","place":"agent"
        })]
    );
}

#[gpui_kit::test]
fn a_card_with_no_place_keeps_the_place_line_and_saves_only_whether(cx: &mut TestAppContext) {
    let answers = with_card(cx, |workspace, cx| {
        start(&workspace, cx, None, true);
        assert!(cx.debug_bounds("start-runs-on").is_none(), "no chip");
        let button = cx.debug_bounds("start-options").unwrap().center();
        cx.simulate_mouse_down(button, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(button, MouseButton::Left, Modifiers::none());
        draw(cx);
        present(cx);
        assert!(cx.debug_bounds("start-always-agent").is_none());
        click(cx, "start-always-new");
    });
    assert_eq!(
        answers,
        vec![json!({"threadId":"lead","requestId":"c_1","choice":"new","remember":true})]
    );
}
