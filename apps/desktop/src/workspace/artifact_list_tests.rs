//! The Artifacts tab shows the Library page while no artifact is open, with This session on in a session that made
//! artifacts (`artifact_list.rs`).

// Not `super::*`: GPUI Kit's glob brings its own `test` attribute.
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use super::{Line, TypeChip, chips_shown, session_count, session_lines};
use crate::code::Block;
use crate::gateway::ChatText;
use crate::library::{Kind, Lists, Open, Row, Tab};
use crate::workspace::artifact_switcher::SessionArtifact;
use crate::workspace::code_view::CodeView;
use crate::workspace::machine_source::MachineSource;
use crate::workspace::side_pane::Tool;
use crate::workspace::{View, Workspace};

fn page_block(id: &str, title: &str, seq: i64) -> Block {
    Block::Page {
        page_id: id.into(),
        title: Some(title.into()),
        turn: 1,
        seq,
        written: true,
    }
}

fn page(id: &str, title: &str, format: Option<&str>) -> SessionArtifact {
    SessionArtifact::Page {
        id: id.into(),
        title: title.into(),
        format: format.map(str::to_string),
        version: None,
    }
}

fn media(path: &str) -> SessionArtifact {
    SessionArtifact::Media { path: path.into() }
}

/// A draft of page `id`, as My drafts and All list it.
fn draft(id: &str, title: &str, format: &str) -> Row {
    Row {
        key: format!("page:{id}"),
        page: true,
        mine: true,
        owned_page: Some(id.into()),
        source_page: Some(id.into()),
        link: None,
        title: title.into(),
        sub: "Doc".into(),
        format: Some(format.into()),
        shared_by: "You".into(),
        author_email: String::new(),
        shares: Vec::new(),
        audience: "Only you".into(),
        kind: "Page",
        version: "v1".into(),
        updated_at: String::new(),
        outside: false,
        revoked: false,
        path: format!("/pages/{id}"),
        open: Open::Page(id.into()),
    }
}

fn lists() -> Lists {
    let rows = vec![
        draft("pag_a", "Launch plan", "md"),
        draft("pag_other", "Another session's plan", "md"),
    ];
    Lists {
        all: rows.clone(),
        pages: rows,
        ..Lists::default()
    }
}

fn keys(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| match line {
            Line::Row(row) => row.key.clone(),
            Line::Made(artifact) => artifact.key().to_string(),
        })
        .collect()
}

#[test]
fn this_session_keeps_the_library_rows_of_its_pages_then_what_the_lists_lack_then_its_media() {
    let lists = lists();
    let made = vec![
        page("pag_a", "Launch plan", Some("md")),
        page("pag_new", "Pricing table", None),
        media(".nexus/artifacts/login.png"),
    ];
    assert_eq!(
        keys(&session_lines(
            Some(&lists),
            &made,
            Tab::All,
            Kind::All,
            TypeChip::All,
            ""
        )),
        ["page:pag_a", "pag_new", ".nexus/artifacts/login.png"],
        "the Library's row for pag_a, not another session's; pag_new before the lists hold it; then the image"
    );
    assert_eq!(
        keys(&session_lines(None, &made, Tab::All, Kind::All, TypeChip::All, "")),
        ["pag_a", "pag_new", ".nexus/artifacts/login.png"],
        "while the lists are read, the session's own lines"
    );
    assert!(
        session_lines(Some(&lists), &made, Tab::With, Kind::All, TypeChip::All, "").is_empty(),
        "Shared with me holds none of the session's drafts, and no media"
    );
    assert_eq!(
        keys(&session_lines(
            Some(&lists),
            &made,
            Tab::All,
            Kind::Doc,
            TypeChip::All,
            ""
        )),
        ["page:pag_a"],
        "a kind leaves out the media"
    );
    assert_eq!(
        keys(&session_lines(
            Some(&lists),
            &made,
            Tab::All,
            Kind::All,
            TypeChip::All,
            "LOGIN"
        )),
        [".nexus/artifacts/login.png"],
        "the search finds a file by its name"
    );
    assert_eq!(
        session_count(Some(&lists), &made, Tab::Pages, Kind::All, TypeChip::All),
        "3"
    );
    assert_eq!(
        session_count(Some(&lists), &made, Tab::By, Kind::All, TypeChip::All),
        "0"
    );
}

#[test]
fn type_chips_show_only_when_the_session_made_pages_and_media() {
    assert!(!chips_shown(&[]), "an empty session");
    assert!(!chips_shown(&[page("pag_a", "Plan", None)]), "pages only");
    assert!(!chips_shown(&[media("a.png"), media("b.webm")]), "media only");
    assert!(
        chips_shown(&[page("pag_a", "Plan", None), media("a.png")]),
        "both types"
    );
}

#[test]
fn a_type_chip_narrows_this_session_to_its_type() {
    let lists = lists();
    let made = vec![
        page("pag_a", "Launch plan", Some("md")),
        page("pag_new", "Pricing table", None),
        media(".nexus/artifacts/login.png"),
    ];
    let shown = |chip| keys(&session_lines(Some(&lists), &made, Tab::All, Kind::All, chip, ""));
    assert_eq!(
        shown(TypeChip::All),
        ["page:pag_a", "pag_new", ".nexus/artifacts/login.png"]
    );
    assert_eq!(
        shown(TypeChip::Pages),
        ["page:pag_a", "pag_new"],
        "the Library's row and the page it lacks"
    );
    assert_eq!(shown(TypeChip::Media), [".nexus/artifacts/login.png"]);
    assert_eq!(
        session_count(Some(&lists), &made, Tab::All, Kind::All, TypeChip::Media),
        "1"
    );
}

#[test]
fn a_chip_whose_type_is_gone_falls_back_to_all() {
    let pages = vec![page("pag_a", "Plan", None)];
    assert_eq!(TypeChip::Media.in_force(&pages), TypeChip::All);
    assert_eq!(TypeChip::Pages.in_force(&pages), TypeChip::All);
    assert_eq!(
        keys(&session_lines(None, &pages, Tab::All, Kind::All, TypeChip::Media, "")),
        ["pag_a"],
        "not an empty list"
    );
    assert_eq!(TypeChip::Media.in_force(&[]), TypeChip::All, "nor in an empty session");
}

/// Two-type session `id`: a page, then an answer that saved an image.
fn two_types(workspace: &Entity<Workspace>, id: &str, cx: &mut VisualTestContext) {
    show_session(
        workspace,
        id,
        vec![
            page_block("pag_a", "Plan", 1),
            Block::Text("Saved ![shot](.nexus/artifacts/shot.png).".into()),
        ],
        cx,
    );
}

fn chip(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> TypeChip {
    workspace.read_with(cx, |workspace, cx| workspace.type_chip(cx))
}

fn pick(workspace: &Entity<Workspace>, chip: TypeChip, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| workspace.set_type_chip(chip, cx));
}

#[gpui_kit::test]
fn all_to_pages(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    two_types(&workspace, "a", cx);
    assert_eq!(chip(&workspace, cx), TypeChip::All, "a session starts on All");
    pick(&workspace, TypeChip::Pages, cx);
    assert_eq!(chip(&workspace, cx), TypeChip::Pages);
}

#[gpui_kit::test]
fn all_to_media(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    two_types(&workspace, "a", cx);
    pick(&workspace, TypeChip::Media, cx);
    assert_eq!(chip(&workspace, cx), TypeChip::Media);
}

#[gpui_kit::test]
fn pages_to_media(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    two_types(&workspace, "a", cx);
    pick(&workspace, TypeChip::Pages, cx);
    pick(&workspace, TypeChip::Media, cx);
    assert_eq!(chip(&workspace, cx), TypeChip::Media);
}

#[gpui_kit::test]
fn pages_to_all(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    two_types(&workspace, "a", cx);
    pick(&workspace, TypeChip::Pages, cx);
    pick(&workspace, TypeChip::All, cx);
    assert_eq!(chip(&workspace, cx), TypeChip::All);
}

#[gpui_kit::test]
fn media_to_all(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    two_types(&workspace, "a", cx);
    pick(&workspace, TypeChip::Media, cx);
    pick(&workspace, TypeChip::All, cx);
    assert_eq!(chip(&workspace, cx), TypeChip::All);
}

#[gpui_kit::test]
fn a_chip_goes_back_to_all_when_its_type_vanishes(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    two_types(&workspace, "a", cx);
    pick(&workspace, TypeChip::Media, cx);
    show_session(&workspace, "a", vec![page_block("pag_a", "Plan", 1)], cx);
    assert_eq!(
        chip(&workspace, cx),
        TypeChip::All,
        "media gone: All, not an empty Media"
    );
}

#[gpui_kit::test]
fn the_pick_belongs_to_its_session(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    two_types(&workspace, "a", cx);
    pick(&workspace, TypeChip::Media, cx);
    two_types(&workspace, "b", cx);
    assert_eq!(chip(&workspace, cx), TypeChip::All, "another session starts on All");
    two_types(&workspace, "a", cx);
    assert_eq!(chip(&workspace, cx), TypeChip::Media, "A keeps its pick");
}

#[gpui_kit::test]
fn the_chips_draw_only_for_a_two_type_session(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    show_session(&workspace, "a", vec![page_block("pag_a", "Plan", 1)], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.pick_tool(Tool::Artifacts, window, cx)
    });
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1920.), gpui_kit::px(1080.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("library-session").is_some());
    assert!(cx.debug_bounds("library-type-chips").is_none(), "one type: no chips");

    workspace.update_in(cx, |workspace, window, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.blocks
                .push(Block::Text("Saved ![shot](.nexus/artifacts/shot.png).".into()));
        }
        workspace.sync_side(window, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("library-type-chips").is_some(), "two types: chips");
    assert!(cx.debug_bounds("library-type-Media").is_some());

    workspace.update(cx, |workspace, cx| workspace.set_session_filter(false, cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("library-type-chips").is_none(),
        "Show all: the whole Library, no chips"
    );
}

fn workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let gateway: std::sync::Arc<dyn crate::backend::Backend> = std::sync::Arc::new(gateway);
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::with_machine_source(gateway, events, arrivals, false, MachineSource::isolated(), window, cx)
    });
    workspace.update(cx, |workspace, _| workspace.auth = crate::workspace::Auth::SignedIn);
    (workspace, cx)
}

/// Show session `id` with `blocks`, and let the Workbench follow it.
fn show_session(workspace: &Entity<Workspace>, id: &str, blocks: Vec<Block>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        let mut view = CodeView::new(id.into(), window, cx);
        view.blocks = blocks;
        workspace.view = View::Code(view);
        workspace.sync_side(window, cx);
    });
}

/// The session's artifacts, as the tab read them.
fn made(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, _| {
        workspace
            .side
            .made()
            .iter()
            .map(|artifact| artifact.key().to_string())
            .collect()
    })
}

fn filter_on(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    workspace.read_with(cx, |workspace, cx| workspace.session_filter_on(cx))
}

#[gpui_kit::test]
fn a_session_that_made_artifacts_opens_its_tab_on_them_and_x_shows_everything(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    show_session(
        &workspace,
        "a",
        vec![page_block("pag_a", "Plan", 1), page_block("pag_b", "Pricing", 2)],
        cx,
    );
    assert_eq!(made(&workspace, cx), ["pag_b", "pag_a"], "newest first");
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.side.lists_artifacts()),
        "the Artifacts tab shows with no artifact open"
    );
    assert!(filter_on(&workspace, cx), "This session is on");

    workspace.update(cx, |workspace, cx| workspace.set_session_filter(false, cx));
    assert!(!filter_on(&workspace, cx), "× shows everything");

    show_session(&workspace, "b", vec![page_block("pag_c", "Roadmap", 1)], cx);
    assert!(filter_on(&workspace, cx), "another session starts on its own artifacts");
    show_session(&workspace, "a", vec![page_block("pag_a", "Plan", 1)], cx);
    assert!(!filter_on(&workspace, cx), "A stays cleared");

    show_session(&workspace, "c", vec![Block::Text("Hello".into())], cx);
    assert!(made(&workspace, cx).is_empty(), "C made nothing: not A's");
    assert!(!filter_on(&workspace, cx), "and has no This session");
}

#[gpui_kit::test]
fn the_session_read_grows_as_it_writes(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    show_session(&workspace, "a", vec![page_block("pag_a", "Plan", 1)], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.blocks.push(page_block("pag_c", "Roadmap", 3));
        }
        workspace.sync_side(window, cx);
    });
    assert_eq!(made(&workspace, cx), ["pag_c", "pag_a"]);
}

/// The Artifacts tab on show, and whether it is on the Library page though the session made nothing.
fn artifacts_tab(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (bool, bool) {
    workspace.read_with(cx, |workspace, cx| {
        (
            workspace.side.showing(Tool::Artifacts),
            workspace.shows_artifacts_page(cx),
        )
    })
}

#[gpui_kit::test]
fn a_session_that_made_nothing_still_offers_its_artifacts_on_the_library_page(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    show_session(&workspace, "b", vec![Block::Text("Hello".into())], cx);
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.offers_artifacts_page()),
        "the overview, + and the tab's key offer Artifacts"
    );
    assert_eq!(
        artifacts_tab(&workspace, cx),
        (false, false),
        "it does not open on its own"
    );

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.pick_tool(Tool::Artifacts, window, cx)
    });
    assert_eq!(
        artifacts_tab(&workspace, cx),
        (true, true),
        "picked: the Library page, not another tool"
    );

    // Drawn as the design's L8: the Library page, with no This session.
    cx.simulate_resize(gpui_kit::size(gpui_kit::px(1920.), gpui_kit::px(1080.)));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("library-workbench").is_some(),
        "the Library page draws in the tab"
    );
    assert!(
        cx.debug_bounds("library-session").is_none(),
        "with no This session: the session made nothing"
    );

    // The first artifact the session makes brings This session, on.
    workspace.update_in(cx, |workspace, window, cx| {
        if let View::Code(view) = &mut workspace.view {
            view.blocks.push(page_block("pag_a", "Plan", 2));
        }
        workspace.sync_side(window, cx);
        cx.notify();
    });
    assert_eq!(artifacts_tab(&workspace, cx), (true, false));
    assert!(filter_on(&workspace, cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("library-session").is_some(),
        "This session's line shows under the toolbar"
    );

    // Another session that made nothing: the tab was not opened there, so it gives way.
    show_session(&workspace, "c", vec![Block::Text("Hi".into())], cx);
    assert_eq!(artifacts_tab(&workspace, cx), (false, false));
}

#[gpui_kit::test]
fn back_from_an_artifact_shows_the_library_page(cx: &mut TestAppContext) {
    let (workspace, cx) = workspace(cx);
    show_session(
        &workspace,
        "a",
        vec![page_block("pag_a", "Plan", 1), page_block("pag_b", "Pricing", 2)],
        cx,
    );
    workspace.update(cx, |workspace, cx| {
        workspace.open_chat_text(
            ChatText {
                title: "Plan".into(),
                markdown: "# Plan".into(),
                path: "/artifacts/plan".into(),
            },
            cx,
        )
    });
    assert!(workspace.read_with(cx, |workspace, _| workspace.has_artifact_list_back()));

    workspace.update_in(cx, |workspace, window, cx| workspace.show_artifact_list(window, cx));
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.shown_artifact_title().map(str::to_string)),
        None,
        "the artifact closed"
    );
    assert!(
        workspace.read_with(cx, |workspace, _| workspace.side.lists_artifacts()),
        "and the tab stays, on the Library page"
    );
}
