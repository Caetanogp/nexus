//! The New session strip at the box widths the tiers step at: the where half and the who half never overlap, and the
//! who half stays inside the strip.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    Bounds, Context, Entity, IntoElement, ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext,
    Window, div, px,
};
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::{PlanUsage, read_claude};
use serde_json::json;

use crate::code_run::AgentAccess;
use crate::workspace::{View, Workspace, machine_source::MachineSource};

/// Draws the composer alone, `width` wide, as Home does.
struct Host {
    workspace: Entity<Workspace>,
    width: Pixels,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let composer = self.workspace.read(cx).composer.element();
        div().w(self.width).child(composer)
    }
}

fn login(account: Option<&str>, email: &str, session: f64) -> PlanUsage {
    read_claude(
        account.map(String::from),
        &json!({"account": {"email": email, "subscriptionType": "Claude Max"}}),
        Some(&json!({
            "rate_limits_available": true,
            "rate_limits": {"five_hour": {"utilization": session}, "seven_day": {"utilization": 10.}},
        })),
    )
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// Settings › Appearance › Minimal composer off: the classic box, its toolbar under the text, and no strip under it.
#[gpui_kit::test]
fn the_classic_composer_keeps_its_toolbar(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_minimal_composer_in_memory(false);
    let (_host, cx) = home(cx);
    for _ in 0..3 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
    assert!(cx.debug_bounds("composer-toolbar").is_some(), "the toolbar shows");
    assert!(cx.debug_bounds("composer-input").is_some(), "the text shows");
    assert!(cx.debug_bounds("composer-line").is_none(), "no one-line box");
    assert!(cx.debug_bounds("composer-strip").is_none(), "no strip under the box");
    assert!(cx.debug_bounds("gauge").is_some(), "the gauge is in the toolbar");
    crate::paths::set_minimal_composer_in_memory(true);
}

/// The line's buttons share one middle with attach and the text's last line.
#[gpui_kit::test]
fn the_lines_buttons_share_one_middle(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_minimal_composer_in_memory(true);
    let (host, cx) = home(cx);
    draw_at(&host, 760., cx);
    let middle = |bounds: Bounds<Pixels>| f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.;
    let attach = bounds(cx, "composer-attach-icon");
    let mic = bounds(cx, "mic-button");
    assert!(
        (middle(attach) - middle(mic)).abs() < 0.5,
        "attach and the mic share one middle: {attach:?} {mic:?}"
    );
}

/// A Home composer `760px` wide, with a long project and two plan accounts.
fn home(cx: &mut TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (host, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| {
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
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Host {
            workspace,
            width: px(760.),
        }
    });
    let workspace = host.read_with(cx, |host, _| host.workspace.clone());
    workspace.update_in(cx, |workspace, _, _| set_up_home(workspace));
    (host, cx)
}

fn set_up_home(workspace: &mut Workspace) {
    workspace.auth = crate::workspace::Auth::SignedIn;
    workspace.view = View::NewCode;
    workspace.cloud_ui.on = false;
    workspace.code_form.agent = SessionAgent::Claude;
    workspace.code_form.via = Some(Via::Subscription);
    workspace.code_form.access = Some(AgentAccess {
        subscriptions: true,
        answer: None,
    });
    // The worst case the report showed: a long project name, a long email, and two accounts.
    workspace.projects = vec![crate::code::CodeProject {
        id: "proj".into(),
        name: "example-integrations-app-and-friends".into(),
        branch: Some("main".into()),
        pinned: false,
        remotes: Vec::new(),
        sessions: Vec::new(),
        machine: None,
        added_at: 0,
        empty_workspace: false,
    }];
    workspace.code_form.project = Some("proj".into());
    let mut own = login(None, "someone.with.a.long.name@example.com", 36.);
    own.active = true;
    let other = login(Some("a_9"), "other@example.com", 10.);
    workspace.plan_probe.set_reading(Some(Ok(vec![own, other])));
}

/// Draw the Home composer `width` wide, enough frames to measure the box, set the tier and fit the where line.
fn draw_at(host: &Entity<Host>, width: f32, cx: &mut VisualTestContext) {
    host.update(cx, |host, cx| {
        host.width = px(width);
        cx.notify();
    });
    for _ in 0..4 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
}

/// A crowded strip drops the machine's name before the project truncates; a wide one keeps it, and neither flickers.
#[gpui_kit::test]
fn a_crowded_strip_drops_the_machine_name_first(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_minimal_composer_in_memory(true);
    let (host, cx) = home(cx);
    let machine = |cx: &mut VisualTestContext| bounds(cx, "launch-local-machine").size.width;
    // Above the 600px tier, which makes the machine an icon anyway, yet too narrow for the long project and email.
    draw_at(&host, 640., cx);
    assert!(machine(cx) <= px(28.5), "crowded: the machine is its icon alone");
    draw_at(&host, 640., cx);
    assert!(machine(cx) <= px(28.5), "it stays an icon from frame to frame");
    draw_at(&host, 1600., cx);
    assert!(machine(cx) > px(28.5), "wide: the machine is named again");
    draw_at(&host, 1600., cx);
    assert!(machine(cx) > px(28.5), "it stays named from frame to frame");
}

/// Under 600px with a short project the room decides, not the width: the section keeps its name while it fits.
#[gpui_kit::test]
fn a_strip_with_room_keeps_the_section_named(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_minimal_composer_in_memory(true);
    crate::paths::set_new_session_section_in_memory(true);
    let (host, cx) = home(cx);
    let workspace = host.read_with(cx, |host, _| host.workspace.clone());
    workspace.update(cx, |workspace, _| {
        // A folder with no git, as the report's: no workspace chip.
        workspace.projects[0].name = "Nexus".into();
        workspace.projects[0].branch = None;
        // One short account, as the report's strip had.
        let mut own = login(None, "me@example.com", 6.);
        own.active = true;
        workspace.plan_probe.set_reading(Some(Ok(vec![own])));
    });
    let widths = |cx: &mut VisualTestContext| {
        (
            bounds(cx, "launch-section").size.width,
            bounds(cx, "launch-local-machine").size.width,
        )
    };
    // Narrowing the box, the machine's name always goes before the section's, and some width keeps only the
    // section's name.
    let mut only_section = false;
    for width in (360..=600).rev().step_by(10) {
        draw_at(&host, width as f32, cx);
        let (section, machine) = widths(cx);
        assert!(
            section > px(28.5) || machine <= px(28.5),
            "at {width}px the section lost its name before the machine ({section:?}, {machine:?})"
        );
        only_section |= section > px(28.5) && machine <= px(28.5);
    }
    assert!(only_section, "some width names the section alone");
    // Room for both: both are named.
    draw_at(&host, 760., cx);
    let (section, machine) = widths(cx);
    assert!(
        section > px(28.5) && machine > px(28.5),
        "both named ({section:?}, {machine:?})"
    );
}

#[gpui_kit::test]
fn the_halves_never_overlap(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_minimal_composer_in_memory(true);
    let (host, cx) = home(cx);
    for width in [760., 560., 480., 340.] {
        host.update(cx, |host, cx| {
            host.width = px(width);
            cx.notify();
        });
        // The first frame measures the box and sets the tier; the second draws at it.
        for _ in 0..3 {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.run_until_parked();
        }
        let strip = bounds(cx, "composer-strip");
        let place = bounds(cx, "composer-strip-where");
        let who = bounds(cx, "composer-strip-who");
        assert!(
            place.right() <= who.left() || who.top() >= place.bottom(),
            "at {width}px the where half ({place:?}) runs under the who half ({who:?})"
        );
        assert!(
            who.right() <= strip.right() + px(0.5),
            "at {width}px the who half ({who:?}) leaves the strip ({strip:?})"
        );
        assert!(cx.debug_bounds("gauge").is_some(), "at {width}px the gauge shows");
    }
}

/// Sets the composer's text, then draws enough frames for the box to measure it.
fn type_text(host: &Entity<Host>, text: &'static str, cx: &mut VisualTestContext) {
    let workspace = host.read_with(cx, |host, _| host.workspace.clone());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .composer
            .text
            .update(cx, |state, cx| state.set_value(text, window, cx));
    });
    for _ in 0..4 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
}

/// The minimal composer keeps one line while its text does. Once the text wraps, the text takes the box's whole width
/// and the buttons a row under it, as long as there is text; empty, the box is one line again.
#[gpui_kit::test]
fn the_minimal_composer_stacks_once_its_text_wraps(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    crate::paths::set_minimal_composer_in_memory(true);
    let (host, cx) = home(cx);
    draw_at(&host, 760., cx);
    assert!(cx.debug_bounds("composer-line").is_some(), "one line at rest");
    assert!(cx.debug_bounds("composer-stacked").is_none());

    type_text(&host, "Fix the login", cx);
    assert!(
        cx.debug_bounds("composer-line").is_some(),
        "one line of text keeps the line"
    );

    type_text(&host, "First line\nsecond line\nthird line", cx);
    assert!(
        cx.debug_bounds("composer-line").is_none(),
        "wrapped text leaves the line"
    );
    let input = bounds(cx, "composer-input");
    let row = bounds(cx, "composer-stacked-row");
    let stack = bounds(cx, "composer-stacked");
    assert!(row.top() >= input.bottom(), "the buttons sit under the text");
    assert!(
        input.size.width >= stack.size.width - px(16.5),
        "the text takes the box's whole width: {input:?} in {stack:?}"
    );

    type_text(&host, "short again", cx);
    assert!(
        cx.debug_bounds("composer-stacked").is_some(),
        "it stays stacked while there is text, so it does not flip as the person types"
    );

    type_text(&host, "", cx);
    assert!(
        cx.debug_bounds("composer-line").is_some(),
        "empty, it is one line again"
    );
    assert!(cx.debug_bounds("composer-stacked").is_none());
}
