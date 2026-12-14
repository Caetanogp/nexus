//! Headless: a Library row opens in the main view in place of the list, under the Artifacts header with ‹ Artifacts
//! and no Full view, and the Workbench leaves it alone. Back is the list as it was. Open in session shows only for a
//! page a session opened, and a row that did not open says so in place of the page.
use super::super::machine_source::MachineSource;
use super::super::side_pane::Tool;
use super::super::{Auth, Place, View, Workspace};
use crate::gateway::ChatText;
use crate::library::{Kind, Lists, Tab};
use gpui_kit::{Entity, Modifiers, Task, TestAppContext, VisualTestContext, point, px};

fn library(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_, events) = futures::channel::mpsc::unbounded();
    let (_, arrivals) = futures::channel::mpsc::unbounded();
    // Enough rows that the list scrolls.
    let mut pages = vec![
        serde_json::json!({"id": "plan", "format": "md", "title": "Rollout plan"}),
        serde_json::json!({"id": "nav", "format": "html", "title": "Workbench and Artifacts nav"}),
    ];
    pages.extend(
        (0..60).map(|n| serde_json::json!({"id": format!("doc{n}"), "format": "md", "title": format!("Plan {n}")})),
    );
    let pages = serde_json::json!({ "pages": pages });
    let lists = Lists::from_responses(&serde_json::json!({}), &serde_json::json!({}), Some(&pages), None);
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::with_machine_source(
            std::sync::Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        );
        workspace._code_poll = Task::ready(());
        workspace.code = None;
        workspace.runner = None;
        workspace.auth = Auth::SignedIn;
        workspace.library.lists = Some(Ok(lists));
        workspace.set_view(View::Library, cx);
        workspace.visit(Place::Library, cx);
        workspace
    });
    workspace.update_in(cx, |_, window, _| window.activate_window());
    draw(cx);
    (workspace, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// Open the Library row for page `id`, as a click on it does, and let the page arrive.
fn read(workspace: &Entity<Workspace>, cx: &mut VisualTestContext, id: &str, title: &str) {
    workspace.update(cx, |workspace, cx| {
        let row = match &workspace.library.lists {
            Some(Ok(lists)) => lists
                .rows(Tab::All)
                .iter()
                .find(|row| row.path.ends_with(id))
                .cloned()
                .expect("the lists have the page"),
            _ => unreachable!(),
        };
        workspace.open_row(&row, cx);
        assert!(workspace.library_reading(), "the row opens in the main view");
        workspace.open_chat_text(
            ChatText {
                title: title.into(),
                markdown: format!("# {title}"),
                path: format!("/pages/{id}"),
            },
            cx,
        );
    });
    draw(cx);
    cx.executor().advance_clock(crate::motion::PANEL * 2);
    draw(cx);
}

#[gpui_kit::test]
fn a_row_fills_the_main_view_under_the_artifacts_header(cx: &mut TestAppContext) {
    let (workspace, cx) = library(cx);
    read(&workspace, cx, "nav", "Workbench and Artifacts nav");
    assert!(
        cx.debug_bounds("library-back").is_some(),
        "the header leads with ‹ Artifacts"
    );
    assert!(
        cx.debug_bounds("page-title").is_some(),
        "the header names the page, and its menu holds the page's actions"
    );
    assert!(cx.debug_bounds("page-actions").is_none(), "one row, as Claude's: no ⋯");
    assert!(
        cx.debug_bounds("page-full-view").is_none(),
        "the page already fills the main view: no Full view"
    );
    assert!(
        cx.debug_bounds("page-open-in-session").is_none(),
        "no session opened this page here: no Open in session, nothing disabled"
    );
    assert!(
        !workspace.read_with(cx, |workspace, _| workspace.side.showing(Tool::Artifacts)),
        "the Workbench does not show the page too"
    );
}

#[gpui_kit::test]
fn back_is_the_list_as_it_was(cx: &mut TestAppContext) {
    let (workspace, cx) = library(cx);
    workspace.update(cx, |workspace, _| {
        workspace.library.tab = Tab::Pages;
        workspace.library.kind = Kind::Doc;
        workspace.library.query = "plan".into();
        workspace.library.scroll.set_offset(point(px(0.), px(-120.)));
    });
    read(&workspace, cx, "plan", "Rollout plan");
    let back = cx.debug_bounds("library-back").expect("the header draws ‹ Artifacts");
    cx.simulate_click(back.center(), Modifiers::none());
    draw(cx);
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.library_reading(), "back on the list");
        assert!(
            workspace.page.is_none(),
            "the page left the main view, and the Workbench has nothing to show"
        );
        assert_eq!(workspace.library.tab, Tab::Pages);
        assert_eq!(workspace.library.kind, Kind::Doc);
        assert_eq!(workspace.library.query, "plan");
        assert_eq!(
            workspace.library.scroll.offset().y,
            px(-120.),
            "the list keeps its scroll"
        );
        assert_eq!(
            workspace.library.last_read.as_deref(),
            Some("page:plan"),
            "the row read is marked"
        );
    });
}

#[gpui_kit::test]
fn back_in_the_history_leaves_the_reader_first(cx: &mut TestAppContext) {
    let (workspace, cx) = library(cx);
    read(&workspace, cx, "plan", "Rollout plan");
    workspace.update_in(cx, |workspace, window, cx| workspace.go(-1, window, cx));
    draw(cx);
    workspace.read_with(cx, |workspace, _| {
        assert!(!workspace.library_reading(), "⌘[ ends the reader");
        assert!(matches!(workspace.view, View::Library), "and stays in the Library");
    });
}

#[gpui_kit::test]
fn open_in_session_shows_for_a_page_a_session_opened(cx: &mut TestAppContext) {
    let (workspace, cx) = library(cx);
    workspace.update(cx, |workspace, _| {
        workspace
            .library
            .origins
            .insert("nav".into(), Place::Code("t_1".into()));
    });
    read(&workspace, cx, "nav", "Workbench and Artifacts nav");
    assert!(
        cx.debug_bounds("page-open-in-session").is_some(),
        "the session that opened the page is known"
    );
}

#[gpui_kit::test]
fn a_row_that_did_not_open_says_so_in_place_of_the_page(cx: &mut TestAppContext) {
    let (workspace, cx) = library(cx);
    // The reader as a click leaves it while Gateway answers; the test's Gateway is not asked, so the answer is ours.
    workspace.update(cx, |workspace, cx| {
        let row = match &workspace.library.lists {
            Some(Ok(lists)) => lists.rows(Tab::All)[0].clone(),
            _ => unreachable!(),
        };
        workspace.library.reader = Some(super::Reader { row, failed: None });
        cx.notify();
    });
    draw(cx);
    assert!(
        cx.debug_bounds("library-reader-loading").is_some(),
        "Loading… until it answers"
    );
    assert!(cx.debug_bounds("library-back").is_some(), "back works at once");
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.library_open_failed("The artifact did not open: gone".into()));
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("library-reader-failed").is_some());
}
