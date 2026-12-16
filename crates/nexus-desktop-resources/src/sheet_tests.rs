//! The session sheet over a fake host (boards R1–R4): a row opens it, ↑ ↓ move it, Esc and ✕ close it, a command
//! stops on its own, a subsession opens its own sheet, and Disk space clears build output.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use nexus_resources::disk::WorktreeSize;
use nexus_resources::{ProcSample, Role, SystemUsage};
use nexus_workbench::cleanup::Listed;

use crate::disk_rules::{Folders, WorktreeRow};
use crate::page::{ResourcesPage, Tab};
use crate::page_tests::open;
use crate::sampling::SamplingEvent;
use crate::sheet_rules::SheetMetric;
use crate::test_host::{FakeHost, session};

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn process(pid: u32, ppid: u32, role: Role, name: &str, session: &str, rss_mb: u32) -> ProcSample {
    ProcSample {
        pid,
        ppid,
        role,
        session: Some(session.to_string()),
        name: name.to_string(),
        args: Vec::new(),
        cpu: 0.,
        rss_mb,
        read_mb_s: 0.,
        write_mb_s: 0.,
        age_s: 60,
    }
}

/// Session a runs Claude with a cargo build; its subsession s runs Codex. Session b is loaded.
fn host() -> Rc<FakeHost> {
    let mut a = session("a", true, true, true);
    a.updated_at = 3;
    let mut b = session("b", false, true, true);
    b.updated_at = 2;
    let mut s = session("s", true, true, false);
    s.parent = Some("a".into());
    FakeHost::with(vec![a, b, s])
}

/// Lands a sample as the sampler does: it says so with `Sampled`.
fn sample(page: &Entity<ResourcesPage>, cx: &mut VisualTestContext) {
    page.update(cx, |page, cx| {
        let parents = HashMap::from([("s".to_string(), "a".to_string())]);
        page.sampling.update(cx, |sampling, cx| {
            cx.emit(SamplingEvent::Sampled);
            sampling.set_parents(parents);
            sampling.land(
                1,
                SystemUsage {
                    cpus: 8,
                    mem_total_mb: 16_384,
                    ..SystemUsage::default()
                },
                vec![
                    process(200, 1, Role::Harness, "claude", "a", 600),
                    // The agent runs commands in a shell; a harness's direct child that is not a shell is an MCP
                    // server.
                    process(299, 200, Role::Tool, "zsh", "a", 4),
                    process(300, 299, Role::Build, "cargo", "a", 1_200),
                    process(400, 1, Role::Harness, "codex", "s", 200),
                ],
                HashMap::new(),
            );
        });
        cx.notify();
    });
    cx.run_until_parked();
}

fn focus(page: &Entity<ResourcesPage>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let focus = page.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
}

#[gpui_kit::test]
fn a_row_opens_the_sheet_and_arrows_and_esc_move_and_close_it(cx: &mut TestAppContext) {
    let (page, mut cx) = open(host(), Tab::Sessions, cx);
    sample(&page, &mut cx);
    assert!(cx.debug_bounds("resources-sheet").is_none());
    click(&mut cx, "resources-session-a");
    page.read_with(&cx, |page, _| {
        assert_eq!(page.sheet.as_ref().map(|sheet| sheet.id.as_str()), Some("a"))
    });
    focus(&page, &mut cx);
    let first = page.read_with(&cx, |page, _| page.sessions_ui.shown.clone());
    cx.simulate_keystrokes("down");
    page.read_with(&cx, |page, _| {
        assert_eq!(page.sheet.as_ref().map(|sheet| sheet.id.clone()), first.get(1).cloned())
    });
    cx.simulate_keystrokes("escape");
    page.read_with(&cx, |page, _| assert!(page.sheet.is_none()));
    click(&mut cx, "resources-session-b");
    click(&mut cx, "resources-sheet-close");
    page.read_with(&cx, |page, _| assert!(page.sheet.is_none()));
}

/// Where the panel sits in its frame: 0 at rest, `SHEET_SLIDE` when it starts in or ends out.
fn panel_offset(cx: &mut VisualTestContext, frame: &'static str) -> Option<f32> {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let frame = cx.debug_bounds(frame)?;
    let panel = cx.debug_bounds("resources-sheet-panel")?;
    Some(f32::from(panel.left() - frame.left()))
}

/// The sheet comes and goes as the Workbench drawer does: it slides `SHEET_SLIDE` px in from the right as it fades in,
/// and back out as it fades, each over `PANEL`; then it is gone.
#[gpui_kit::test]
fn the_sheet_slides_in_and_out_as_the_drawer_does(cx: &mut TestAppContext) {
    use crate::sheet::{SHEET_MOTION, SHEET_SLIDE};
    let (page, mut cx) = open(host(), Tab::Sessions, cx);
    sample(&page, &mut cx);
    click(&mut cx, "resources-session-a");
    let start = panel_offset(&mut cx, "resources-sheet").expect("the sheet opens");
    assert!((start - SHEET_SLIDE).abs() < 0.5, "it starts out to the right: {start}");
    cx.executor().advance_clock(SHEET_MOTION / 2);
    let halfway = panel_offset(&mut cx, "resources-sheet").expect("the sheet opens");
    assert!(halfway > 0. && halfway < SHEET_SLIDE, "it moves in: {halfway}");
    cx.executor().advance_clock(SHEET_MOTION);
    assert_eq!(panel_offset(&mut cx, "resources-sheet"), Some(0.), "it rests in place");

    focus(&page, &mut cx);
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("resources-sheet").is_none());
    assert_eq!(
        panel_offset(&mut cx, "resources-sheet-leaving"),
        Some(0.),
        "it leaves from where it was"
    );
    cx.executor().advance_clock(SHEET_MOTION / 2);
    let leaving = panel_offset(&mut cx, "resources-sheet-leaving").expect("it is still leaving");
    assert!(leaving > 0. && leaving < SHEET_SLIDE, "it moves out: {leaving}");
    cx.executor().advance_clock(SHEET_MOTION);
    cx.run_until_parked();
    assert!(
        panel_offset(&mut cx, "resources-sheet-leaving").is_none(),
        "then it is gone"
    );
}

fn sheet_width(cx: &mut VisualTestContext) -> f32 {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    f32::from(
        cx.debug_bounds("resources-sheet")
            .expect("the sheet is open")
            .size
            .width,
    )
}

/// The sheet's left edge drags to a new width, held to the page's room; ← → step it, and a double click puts it back.
#[gpui_kit::test]
fn the_sheet_edge_drags_and_steps_its_width(cx: &mut TestAppContext) {
    use crate::sheet_rules::{SHEET_DEFAULT_W, sheet_max_width};
    use gpui_kit::{MouseButton, point, px};
    let (page, mut cx) = open(host(), Tab::Sessions, cx);
    sample(&page, &mut cx);
    click(&mut cx, "resources-session-a");
    assert_eq!(sheet_width(&mut cx), SHEET_DEFAULT_W);

    let edge = cx
        .debug_bounds("resources-sheet-resize")
        .expect("the edge is drawn")
        .center();
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point(edge.x - px(20.), edge.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point(edge.x - px(100.), edge.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(edge.x - px(100.), edge.y), MouseButton::Left, Modifiers::none());
    let dragged = sheet_width(&mut cx);
    assert!(
        (dragged - (SHEET_DEFAULT_W + 100.)).abs() <= 3.,
        "the edge follows the pointer: {dragged}"
    );

    // Dragged far past the list's room, it stops where the list keeps its names.
    let edge = cx
        .debug_bounds("resources-sheet-resize")
        .expect("the edge is drawn")
        .center();
    let page_width = f32::from(cx.debug_bounds("resources-page").expect("the page").size.width);
    cx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point(px(10.), edge.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point(px(0.), edge.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(px(0.), edge.y), MouseButton::Left, Modifiers::none());
    assert_eq!(sheet_width(&mut cx), sheet_max_width(page_width));

    // ← widens, → narrows, by 16, with the edge focused.
    page.update_in(&mut cx, |page, window, cx| {
        page.resize_sheet(SHEET_DEFAULT_W, cx);
        window.focus(&page.sheet_edge, cx);
    });
    cx.simulate_keystrokes("right right");
    assert_eq!(sheet_width(&mut cx), SHEET_DEFAULT_W - 32.);
    cx.simulate_keystrokes("left");
    assert_eq!(sheet_width(&mut cx), SHEET_DEFAULT_W - 16.);
    assert!(
        page.read_with(&cx, |page, _| page.sheet.is_some()),
        "the arrows leave the sheet open"
    );
}

#[gpui_kit::test]
fn a_build_stops_on_its_own_and_a_subsession_opens_its_own_sheet(cx: &mut TestAppContext) {
    let host = host();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    sample(&page, &mut cx);
    click(&mut cx, "resources-session-a");
    assert!(
        cx.debug_bounds("resources-item-299").is_some(),
        "the largest group opens"
    );
    click(&mut cx, "resources-item-stop-299");
    assert_eq!(host.asked(), vec!["stop a 299".to_string()]);
    // Subsessions is closed by default: open it, then the subsession's row. The group unfolds over `COLLAPSE` on the
    // real clock; less motion opens it at once, so the row is where the click lands.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    click(&mut cx, "resources-group-subsessions");
    let child = cx
        .debug_bounds("resources-item-400")
        .expect("the subsession's row is drawn");
    cx.simulate_click(child.center(), Modifiers::none());
    cx.run_until_parked();
    page.read_with(&cx, |page, _| {
        assert_eq!(page.sheet.as_ref().map(|sheet| sheet.id.as_str()), Some("s"))
    });
    click(&mut cx, "resources-sheet-parent");
    page.read_with(&cx, |page, _| {
        assert_eq!(page.sheet.as_ref().map(|sheet| sheet.id.as_str()), Some("a"))
    });
}

#[gpui_kit::test]
fn the_breakdown_is_built_once_per_sample_not_per_frame(cx: &mut TestAppContext) {
    let (page, mut cx) = open(host(), Tab::Sessions, cx);
    sample(&page, &mut cx);
    click(&mut cx, "resources-session-a");
    let builds = |page: &Entity<ResourcesPage>, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| page.sheet.as_ref().map(|sheet| sheet.builds))
    };
    assert_eq!(builds(&page, &mut cx), Some(1), "opening builds it");
    page.read_with(&cx, |page, _| {
        let data = &page.sheet.as_ref().expect("the sheet").data;
        // Claude, its shell and cargo, and the subsession's Codex.
        assert_eq!(data.total, 2_004.0);
        assert_eq!(data.cpus, 8);
        assert!(data.stoppable.contains(&299));
        assert!(!data.stoppable.contains(&200), "the harness is the session's Stop");
    });
    // Frames redraw the sheet (a working dot pulses, a total ticks); they read the numbers and build nothing.
    for _ in 0..5 {
        page.update(&mut cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
    assert!(cx.debug_bounds("resources-sheet").is_some());
    assert_eq!(builds(&page, &mut cx), Some(1));
    // A sample builds it once.
    sample(&page, &mut cx);
    assert_eq!(builds(&page, &mut cx), Some(2));
    // So does a new metric.
    click(&mut cx, "resources-metric-cpu");
    assert_eq!(builds(&page, &mut cx), Some(3));
}

#[gpui_kit::test]
fn disk_space_clears_build_output_of_a_stopped_session(cx: &mut TestAppContext) {
    let host = host();
    let (page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    page.update(&mut cx, |page, cx| {
        let listed = Listed {
            path: "/w/b".into(),
            branch: Some("b".into()),
            thread_id: Some("b".into()),
            title: Some("b".into()),
            archived: false,
            updated_at: None,
            live: false,
            missing: false,
        };
        let row = WorktreeRow {
            listed,
            size: Some(WorktreeSize {
                build: 3 << 30,
                dependencies: 1 << 30,
                source: 100 << 20,
                output: vec![("target".into(), 3 << 30), ("node_modules".into(), 1 << 30)],
            }),
            can_go: None,
            output_changed: None,
            review: false,
        };
        page.disk.update(cx, |disk, _| disk.set(vec![row], Folders::default()));
        cx.notify();
    });
    cx.run_until_parked();
    click(&mut cx, "resources-session-b");
    click(&mut cx, "resources-metric-diskspace");
    page.read_with(&cx, |page, _| {
        assert_eq!(
            page.sheet.as_ref().map(|sheet| sheet.metric),
            Some(SheetMetric::DiskSpace)
        )
    });
    click(&mut cx, "resources-sheet-clear");
    assert!(host.asked().contains(&"clear /w/b".to_string()));
}
