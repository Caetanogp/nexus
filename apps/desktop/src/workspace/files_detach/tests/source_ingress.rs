//! Real source/native Return chips and source-qualified picker routing.
use super::lifecycle::{isolate_navigation, selection};
use super::*;
use gpui_kit::{KeyBinding, Modifiers, MouseButton, Pixels, Point, point, px, size};
pub(super) fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(crate::motion::PANEL);
    cx.run_until_parked();
    for _ in 0..3 {
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }
}
pub(super) fn click(selector: &'static str, cx: &mut VisualTestContext) {
    draw(cx);
    let bounds = cx.debug_bounds(selector).expect("actual visible native control");
    let viewport = cx.update(|window, _| window.viewport_size());
    let center = bounds.center();
    assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
    assert!(
        center.x >= px(0.) && center.y >= px(0.) && center.x < viewport.width && center.y < viewport.height,
        "control must be inside the native viewport after PANEL completes"
    );
    cx.simulate_click(center, Modifiers::none());
    cx.run_until_parked();
}
fn returned(
    workspace: &Entity<Workspace>,
    owner: u64,
    old: &Entity<Files>,
    cx: &mut VisualTestContext,
) -> Entity<Files> {
    old.read_with(cx, |files, _| {
        assert!(files.is_retired(), "click immediately admitted Return")
    });
    cx.cx.update(|cx| {
        assert!(
            !matches!(
                &cx.global::<Registry>().id(owner).expect("same owner").presentation,
                Presentation::Detached { .. }
            ),
            "click cannot be a no-op"
        )
    });
    draw(cx);
    let fresh = attached(workspace, cx).expect("real render adopted exact returning Files");
    assert_ne!(fresh.entity_id(), old.entity_id());
    fresh
}
fn seed_ide_sessions(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        let code = workspace.code.as_ref().expect("local fixture store");
        let (projects, archived) = code.reader().overview();
        workspace.projects = projects.expect("fixture projects with their stored sessions");
        workspace.code_list.archived = archived.expect("fixture archive");
        workspace.code_list.loaded = true;
        assert!(workspace.session_by_id(THREAD).is_some());
        cx.notify();
    });
}

#[gpui_kit::test]
fn ide_entry_requires_the_beta_flag_for_the_same_local_project(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, _, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    seed_ide_sessions(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_new_code_in(source.project.clone(), window, cx);
    });
    draw(cx);
    assert!(cx.debug_bounds("toggle-code-ide").is_some());
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.side.ide_beta = false;
        workspace.toggle_ide(window, cx);
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("toggle-code-ide").is_none());
    assert!(cx.debug_bounds("code-ide").is_none());
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.side.ide_beta = true;
        cx.notify();
    });
    click("toggle-code-ide", cx);
    draw(cx);
    assert!(cx.debug_bounds("code-ide").is_some());
}

#[gpui_kit::test]
fn ide_selected_code_appends_to_the_existing_draft_and_reopens_chat(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, files, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_in_files("hello.rs".into(), None, window, cx);
    });
    click("toggle-code-ide", cx);
    seed_composer(&workspace, "Existing draft", cx);
    click("toggle-ide-chat", cx);
    draw(cx);
    assert!(cx.debug_bounds("ide-chat").is_none());

    let editor = files.read_with(cx, |files, _| files.fixture_preview().expect("open code"));
    let first = "fn original() {}\n";
    let selected = "    let name = \"Néxus 🎉\";\n";
    editor.update_in(cx, |editor, window, cx| {
        editor.fixture_set_text(&format!("{first}{selected}// following line\n"), window, cx);
        editor.fixture_select_source(first.len()..first.len() + selected.len(), window, cx);
    });
    draw(cx);
    cx.simulate_keystrokes(crate::shortcut_label::ADD_IDE_SELECTION);
    draw(cx);
    assert!(cx.debug_bounds("ide-chat").is_some());

    let expected = format!("Existing draft\n\nhello.rs:2\n```rust\n{selected}```\n\n");
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), expected);
    });

    editor.update_in(cx, |editor, window, cx| {
        editor.fixture_select_source(0..first.len(), window, cx)
    });
    click("add-code-to-chat", cx);
    workspace.read_with(cx, |workspace, cx| {
        let draft = workspace.composer.text.read(cx).value();
        assert_eq!(draft.as_ref(), format!("{expected}hello.rs:1\n```rust\n{first}```\n\n"));
    });
}

/// The IDE's terminal: its own panel, or the bottom panel when that is on.
fn ide_shell(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<crate::side::terminals::TerminalSet>> {
    workspace.read_with(cx, |workspace, _| {
        workspace.bottom_terminal().or(workspace.ide_terminal()).cloned()
    })
}

fn set_bottom_panel(workspace: &Entity<Workspace>, on: bool, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.side.bottom_beta = on;
        cx.notify();
    });
}

#[gpui_kit::test]
fn ide_terminal_selection_menu_appends_only_the_highlighted_output(cx: &mut TestAppContext) {
    ide_terminal_selection_menu(cx, false);
}

#[gpui_kit::test]
fn bottom_panel_selection_menu_appends_only_the_highlighted_output(cx: &mut TestAppContext) {
    ide_terminal_selection_menu(cx, true);
}

fn ide_terminal_selection_menu(cx: &mut TestAppContext, bottom_panel: bool) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, _, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    set_bottom_panel(&workspace, bottom_panel, cx);
    click("toggle-code-ide", cx);
    click(
        if bottom_panel {
            "toggle-bottom-panel"
        } else {
            "toggle-ide-terminal"
        },
        cx,
    );
    seed_composer(&workspace, "Why did this fail?", cx);

    let shell = workspace.read_with(cx, |workspace, cx| {
        workspace
            .bottom_terminal()
            .or(workspace.ide_terminal())
            .expect("integrated terminal")
            .read(cx)
            .fixture_active_shell()
    });
    let selected = "error: missing symbol";
    shell.update(cx, |terminal, cx| {
        terminal.fixture_output(format!("\x1b[31m{selected}\x1b[0m\r\nUnselected output").as_bytes(), cx);
    });
    draw(cx);
    let (start, end) = shell.read_with(cx, |shell, _| {
        (
            shell.fixture_grid_cell(0.25, 0.5),
            shell.fixture_grid_cell(selected.len() as f32 - 0.25, 0.5),
        )
    });
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_down(end, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Right, Modifiers::none());
    click("terminal-add-to-chat", cx);
    workspace.read_with(cx, |workspace, cx| {
        let draft = workspace.composer.text.read(cx).value();
        assert!(draft.starts_with("Why did this fail?\n\nTerminal output · "), "{draft}");
        assert!(draft.ends_with(&format!("\n```text\n{selected}\n```\n\n")), "{draft}");
        assert!(!draft.contains("Unselected output"));
    });
}

fn seed_composer(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.sync_draft(window, cx);
        workspace
            .composer
            .text
            .update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        workspace.sync_draft(window, cx);
    });
    draw(cx);
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.composer.text.read(cx).value().as_ref(), text);
    });
}

#[gpui_kit::test]
fn ide_project_opens_files_before_a_prompt_and_carries_them_into_its_session(cx: &mut TestAppContext) {
    project_ide_handoff(cx, false, false);
}

#[gpui_kit::test]
fn ide_project_keeps_its_drafts_and_shell_when_the_session_uses_a_different_worktree(cx: &mut TestAppContext) {
    project_ide_handoff(cx, true, false);
}

#[gpui_kit::test]
fn ide_project_carries_its_bottom_panel_into_its_session(cx: &mut TestAppContext) {
    project_ide_handoff(cx, false, true);
}

#[gpui_kit::test]
fn ide_project_keeps_its_bottom_panel_when_the_session_uses_a_different_worktree(cx: &mut TestAppContext) {
    project_ide_handoff(cx, true, true);
}

fn project_ide_handoff(cx: &mut TestAppContext, different_worktree: bool, bottom_panel: bool) {
    use crate::workspace::View;

    const SESSION: &str = "first-ide-session";
    const DRAFT: &str = "fn unsaved_change() {}\n";
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    source.insert(SESSION);
    if different_worktree {
        let store = Store::open(&source.data.join("workbench.sqlite3")).expect("worktree metadata writer");
        let mut thread = store.thread(SESSION).unwrap().unwrap();
        let checkout = source.data.join("different checkout");
        std::fs::create_dir(&checkout).unwrap();
        std::fs::write(checkout.join("hello.rs"), "fn other_checkout() {}\n").unwrap();
        thread.summary.worktree =
            Some(serde_json::from_value(json!({"path": checkout, "branch": "fixture", "base": "main"})).unwrap());
        store.save_thread(&thread).unwrap();
    }
    let rpc = Rpc::default();
    let (workspace, _, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    set_bottom_panel(&workspace, bottom_panel, cx);
    cx.simulate_resize(size(px(1240.), px(820.)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.projects = workspace.code.as_ref().unwrap().projects().unwrap();
        workspace.open_new_code_in(source.project.clone(), window, cx);
        workspace.fixture_files_navigation(SESSION);
    });
    click("toggle-code-ide", cx);
    draw(cx);
    workspace.read_with(cx, |workspace, _| assert!(matches!(workspace.view, View::NewCode)));
    let chat = cx.debug_bounds("ide-chat").expect("project Chat");
    let composer = cx
        .debug_bounds("ide-project-chat")
        .expect("new-session composer in Chat");
    assert!(composer.left() >= chat.left() && composer.right() <= chat.right());
    assert!(composer.bottom() <= chat.bottom());

    let command = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    cx.simulate_keystrokes(&format!("{command}-shift-f"));
    assert!(workspace.read_with(cx, |workspace, _| workspace.file_picker_open()));
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(&format!("{command}-p"));
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |workspace, _| workspace.file_picker_open()));
    cx.simulate_keystrokes("enter");
    draw(cx);

    let files = attached(&workspace, cx).expect("project Files");
    let editor = files.read_with(cx, |files, _| files.fixture_preview().expect("file chosen in project"));
    editor.update_in(cx, |editor, window, cx| editor.fixture_set_text(DRAFT, window, cx));
    let (toggle, panel) = if bottom_panel {
        ("toggle-bottom-panel", "bottom-panel")
    } else {
        ("toggle-ide-terminal", "ide-terminal-panel")
    };
    click(toggle, cx);
    let terminal = ide_shell(&workspace, cx).unwrap();
    terminal.read_with(cx, |terminal, _| assert_eq!(terminal.dir(), &source.folder));
    assert!(cx.debug_bounds(panel).is_some());

    // Exercise the same pending and Created transitions without running a paid agent.
    let draft = workspace.update_in(cx, |workspace, window, cx| {
        workspace.code_form.worktree = different_worktree;
        let new = workspace.new_session(source.project.clone(), "First turn".into(), Default::default());
        let pending = crate::workspace::code_view::pending_code_view(new, window, cx);
        let draft = pending.id.clone();
        workspace.view = View::Code(pending);
        cx.notify();
        draft
    });
    draw(cx);
    assert_eq!(attached(&workspace, cx), Some(files));
    assert_eq!(ide_shell(&workspace, cx), Some(terminal.clone()));
    workspace.update_in(cx, |workspace, _, cx| {
        assert!(workspace.pending_created(&draft, SESSION, cx));
        cx.notify();
    });
    draw(cx);

    let session_files = attached(&workspace, cx).expect("stored session Files");
    if different_worktree {
        assert!(session_files.read_with(cx, |files, _| files.fixture_preview().is_none()));
        if bottom_panel {
            // The project's layout keeps the panel; it shows the session worktree's own shell.
            assert_ne!(ide_shell(&workspace, cx), Some(terminal.clone()));
        } else {
            assert!(ide_shell(&workspace, cx).is_none());
        }
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_new_code_in(source.project.clone(), window, cx)
        });
        draw(cx);
    }
    let files = attached(&workspace, cx).expect("checkout Files");
    let editor = files.read_with(cx, |files, _| files.fixture_preview().expect("restored editor tab"));
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.fixture_buffer(cx).as_deref(), Some(DRAFT))
    });
    assert_eq!(ide_shell(&workspace, cx), Some(terminal));
}

#[gpui_kit::test]
fn ide_toggle_reuses_files_and_puts_the_session_chat_beside_the_editor(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, files, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    seed_ide_sessions(&workspace, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.sidebar.open = true;
        workspace.open_in_files("hello.rs".into(), None, window, cx);
        workspace.toggle_maximize_side(window, cx);
    });
    cx.run_until_parked();
    let original = files.read_with(cx, |files, _| files.fixture_preview().expect("open file"));
    click("toggle-code-ide", cx);
    draw(cx);

    assert!(cx.debug_bounds("session-sidebar").is_none());
    let explorer = cx.debug_bounds("ide-explorer").expect("file tree on the left");
    assert_eq!(explorer.left(), px(0.));
    let editor = cx.debug_bounds("ide-editor").expect("central editor");
    let tabs = cx.debug_bounds("file-tabs").expect("editor tab strip");
    let chat = cx.debug_bounds("ide-chat").expect("session chat on the right");
    let dock = cx
        .debug_bounds("code-primary-dock")
        .expect("the session's Code dock inside chat");
    assert!(explorer.size.width > px(0.) && explorer.right() <= editor.left());
    assert!(editor.size.width > px(0.) && editor.right() <= chat.left());
    assert!(tabs.left() >= editor.left() && tabs.right() <= editor.right());
    let explorer_card = cx.debug_bounds("ide-explorer-card").expect("inset Files card");
    let inset = px(crate::frost::INSET);
    assert_eq!(explorer_card.left(), explorer.left() + inset);
    assert_eq!(explorer_card.right(), explorer.right() - inset);
    assert_eq!(explorer_card.bottom(), explorer.bottom() - inset);

    let ide = cx.debug_bounds("code-ide").expect("IDE body");
    let code = cx.debug_bounds("file-code").expect("code canvas");
    cx.update(|window, cx| {
        let scale = window.scale_factor();
        let palette = cx.global::<crate::pages::Theme>().0;
        let look = crate::frost::Look::now(&palette);
        let quads = window.painted_quads();
        let solid = gpui_kit::Background::from(palette.solid().background);
        assert!(
            !quads
                .iter()
                .any(|quad| quad.bounds == ide.scale(scale) && quad.background == solid),
            "the IDE must leave the window's veil visible"
        );
        assert!(quads.iter().any(|quad| {
            quad.bounds == explorer_card.scale(scale) && quad.background == gpui_kit::Background::from(look.panel)
        }));
        if palette.frosted {
            let gutter = point(code.left() + px(4.), code.center().y).scale(scale);
            assert!(
                !quads
                    .iter()
                    .any(|quad| quad.bounds.contains(&gutter) && quad.background == solid),
                "the code canvas and its gutter share the tinted surface"
            );
        }
        let style = &gpui_kit::component::Theme::global(cx).highlight_theme.style;
        assert_eq!(style.editor_gutter_background, Some(gpui_kit::transparent_black()));
        assert_eq!(style.editor_active_line, Some(palette.hover));
    });
    assert!(
        dock.left() >= chat.left() && dock.right() <= chat.right(),
        "{dock:?} inside {chat:?}"
    );
    assert!(dock.bottom() <= chat.bottom());
    assert_eq!(attached(&workspace, cx), Some(files.clone()));
    files.read_with(cx, |files, _| {
        assert!(files.is_ide());
        assert_eq!(files.fixture_preview(), Some(original.clone()));
    });

    click("toggle-code-ide", cx);
    draw(cx);
    assert!(
        cx.debug_bounds("side-maximize").is_some(),
        "the maximized Files layout returns"
    );
    let sidebar = cx.debug_bounds("session-sidebar").expect("session navigation returns");
    assert!(sidebar.size.width > px(0.));
    assert_eq!(attached(&workspace, cx), Some(files.clone()));
    files.read_with(cx, |files, _| {
        assert!(!files.is_ide());
        assert_eq!(files.fixture_preview(), Some(original));
    });
}

fn drag_divider(cx: &mut VisualTestContext, selector: &'static str, distance: Point<Pixels>) {
    let from = cx.debug_bounds(selector).expect("visible resize divider").center();
    let to = from + distance;
    let start = if distance.x == px(0.) {
        point(px(12.), px(0.))
    } else {
        point(px(0.), px(12.))
    };
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(from + start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
}

#[gpui_kit::test]
fn ide_chat_resizes_with_the_workbench_open_and_stays_visible_when_it_expands(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, _, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    seed_ide_sessions(&workspace, cx);
    cx.simulate_resize(size(px(1320.), px(840.)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_in_files("hello.rs".into(), None, window, cx);
    });
    click("toggle-code-ide", cx);
    draw(cx);

    let chat = |cx: &mut VisualTestContext| cx.debug_bounds("ide-chat").expect("chat stays visible");
    let workbench = |cx: &mut VisualTestContext| cx.debug_bounds("side-pane").expect("Workbench stays visible");
    let original = chat(cx);
    drag_divider(cx, "ide-chat-resize", point(px(-96.), px(12.)));
    let widened = chat(cx);
    assert!(widened.size.width >= original.size.width + px(92.));
    assert_eq!(widened.right(), original.right());

    click("toggle-side-pane", cx);
    draw(cx);
    assert_eq!(chat(cx), widened);
    assert!(workbench(cx).right() <= chat(cx).left() + px(1.));

    let chat_header = point(widened.left() + px(20.), widened.top() + px(15.));
    cx.simulate_click(chat_header, Modifiers::none());
    draw(cx);
    assert!(workbench(cx).right() <= chat(cx).left() + px(1.));
    drag_divider(cx, "ide-chat-resize", point(px(48.), px(12.)));
    let resized = chat(cx);
    assert!(resized.size.width <= widened.size.width - px(44.));
    let drawer = workbench(cx);
    assert!(drawer.right() <= resized.left() + px(1.));
    let dock = cx.debug_bounds("code-primary-dock").expect("chat dock remains visible");
    assert!(dock.left() >= resized.left() && dock.right() <= resized.right());

    click("toggle-ide-chat", cx);
    draw(cx);
    assert!(cx.debug_bounds("ide-chat").is_none());
    assert!(cx.debug_bounds("ide-chat-resize").is_none());
    workbench(cx);
    click("toggle-ide-chat", cx);
    draw(cx);
    assert_eq!(chat(cx), resized, "the adjusted chat width returns");

    click("side-maximize", cx);
    draw(cx);
    assert_eq!(chat(cx), resized);
    let expanded = workbench(cx);
    assert!(expanded.right() <= resized.left() + px(1.));
    assert!(expanded.size.width > drawer.size.width);

    cx.simulate_resize(size(px(660.), px(700.)));
    draw(cx);
    let narrow = chat(cx);
    assert!(narrow.size.width < resized.size.width);
    assert!(narrow.size.width > px(0.) && narrow.left() > px(0.));
    cx.simulate_resize(size(px(1320.), px(840.)));
    draw(cx);
    assert_eq!(chat(cx).size.width, resized.size.width);
}

#[gpui_kit::test]
fn ide_dividers_leave_room_to_edit_when_both_side_panes_are_wide(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, _, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    cx.simulate_resize(size(px(1024.), px(700.)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_in_files("hello.rs".into(), None, window, cx);
    });
    click("toggle-code-ide", cx);
    draw(cx);
    let chat = cx.debug_bounds("ide-chat").expect("IDE chat is visible after opening");
    drag_divider(cx, "ide-chat-resize", point(px(-400.), px(12.)));
    let explorer = cx.debug_bounds("ide-explorer").unwrap();
    drag_divider(cx, "ide-explorer-resize", point(px(140.), px(12.)));
    let wider_chat = cx.debug_bounds("ide-chat").unwrap();
    let wider_explorer = cx.debug_bounds("ide-explorer").unwrap();
    let editor = cx.debug_bounds("ide-editor").unwrap();

    assert!(wider_chat.size.width > chat.size.width);
    assert!(wider_explorer.size.width > explorer.size.width);
    assert!(editor.size.width >= px(250.), "{editor:?}");
    assert!(wider_explorer.right() <= editor.left());
    assert!(editor.right() <= wider_chat.left());
}

#[gpui_kit::test]
fn ide_terminal_opens_a_project_shell_and_resizes_with_the_files_tree(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, _, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    set_bottom_panel(&workspace, false, cx);
    let shortcut = "ctrl-`";
    cx.update(|_, cx| {
        cx.bind_keys([KeyBinding::new(
            shortcut,
            crate::workspace::ToggleTerminal,
            Some("Workspace"),
        )]);
    });
    cx.simulate_resize(size(px(1320.), px(840.)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_in_files("hello.rs".into(), None, window, cx);
    });
    click("toggle-code-ide", cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.pick_tool(crate::workspace::side_pane::Tool::Terminal, window, cx);
        workspace.toggle_maximize_side(window, cx);
    });
    draw(cx);
    assert!(cx.debug_bounds("side-pane").is_some());
    let chat = cx.debug_bounds("ide-chat").unwrap();

    click("toggle-ide-terminal", cx);
    draw(cx);
    assert!(cx.debug_bounds("side-pane").is_none());
    assert!(cx.debug_bounds("bottom-panel").is_none(), "the bottom panel is off");
    let terminal = cx.debug_bounds("ide-terminal-panel").expect("integrated terminal");
    let surface = cx.debug_bounds("terminal-surface").expect("the shell itself");
    let editor = cx.debug_bounds("ide-editor").expect("files stay in view");
    let explorer = cx.debug_bounds("ide-explorer").expect("file tree beside editor");
    assert!(editor.bottom() <= terminal.top() && terminal.right() <= chat.left());
    assert!(surface.size.height > px(150.) && surface.bottom() <= terminal.bottom());
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));
    let set = workspace.read_with(cx, |workspace, _| workspace.ide_terminal().unwrap().clone());
    cx.update(|window, cx| {
        assert_eq!(set.read(cx).dir(), &source.folder);
        assert!(set.read(cx).contains_focus(window, cx));
    });

    drag_divider(cx, "ide-explorer-resize", point(px(100.), px(12.)));
    let wider = cx.debug_bounds("ide-explorer").unwrap();
    let editor = cx.debug_bounds("ide-editor").unwrap();
    assert!(
        wider.size.width >= explorer.size.width + px(94.),
        "{explorer:?} -> {wider:?}"
    );
    assert!(wider.right() <= editor.left() && editor.size.width > px(0.));
    assert_eq!(cx.debug_bounds("ide-terminal-panel"), Some(terminal));
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));

    drag_divider(cx, "ide-terminal-resize", point(px(12.), px(-56.)));
    let taller = cx.debug_bounds("ide-terminal-panel").unwrap();
    assert!(
        taller.size.height >= terminal.size.height + px(50.),
        "{terminal:?} -> {taller:?}"
    );
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));

    cx.simulate_keystrokes(shortcut);
    draw(cx);
    assert!(cx.debug_bounds("ide-terminal-panel").is_none());
    cx.simulate_keystrokes(shortcut);
    draw(cx);
    assert_eq!(cx.debug_bounds("ide-terminal-panel"), Some(taller));
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.ide_terminal().cloned()),
        Some(set.clone())
    );
    click("new-ide-terminal", cx);
    draw(cx);
    assert_eq!(set.read_with(cx, |set, cx| set.listed(cx).len()), 2);

    click("toggle-ide-files", cx);
    draw(cx);
    assert!(cx.debug_bounds("ide-explorer").is_none());
    assert!(cx.debug_bounds("ide-explorer-resize").is_none());
    assert_eq!(cx.debug_bounds("ide-editor").unwrap().left(), px(0.));
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));
    click("toggle-ide-chat", cx);
    draw(cx);
    assert!(cx.debug_bounds("ide-chat").is_none());
    assert!(cx.debug_bounds("ide-explorer").is_none());
    assert!(cx.debug_bounds("ide-terminal-panel").unwrap().size.width > taller.size.width);

    click("toggle-ide-chat", cx);
    click("toggle-ide-files", cx);
    draw(cx);
    assert_eq!(cx.debug_bounds("ide-explorer").unwrap().size.width, wider.size.width);
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));
    assert_eq!(cx.debug_bounds("ide-terminal-panel"), Some(taller));
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.ide_terminal().cloned()),
        Some(set)
    );

    click("toggle-code-ide", cx);
    draw(cx);
    assert!(cx.debug_bounds("ide-terminal-panel").is_none());
    click("toggle-code-ide", cx);
    draw(cx);
    assert_eq!(cx.debug_bounds("ide-terminal-panel"), Some(taller));
}

#[gpui_kit::test]
fn bottom_panel_opens_a_project_shell_in_the_ide_and_resizes_with_the_files_tree(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, _, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    set_bottom_panel(&workspace, true, cx);
    let shortcut = "ctrl-`";
    cx.update(|_, cx| {
        cx.bind_keys([KeyBinding::new(
            shortcut,
            crate::workspace::ToggleTerminal,
            Some("Workspace"),
        )]);
    });
    cx.simulate_resize(size(px(1320.), px(840.)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_in_files("hello.rs".into(), None, window, cx);
    });
    click("toggle-code-ide", cx);
    // The Workbench's Terminal opens the bottom panel; the Workbench stays closed.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.pick_tool(crate::workspace::side_pane::Tool::Terminal, window, cx);
    });
    draw(cx);
    assert!(cx.debug_bounds("side-pane").is_none());
    let chat = cx.debug_bounds("ide-chat").unwrap();
    let terminal = cx.debug_bounds("bottom-panel").expect("integrated terminal");
    let surface = cx.debug_bounds("terminal-surface").expect("the shell itself");
    let editor = cx.debug_bounds("ide-editor").expect("files stay in view");
    let explorer = cx.debug_bounds("ide-explorer").expect("file tree beside editor");
    assert!(editor.bottom() <= terminal.top() && terminal.right() <= chat.left());
    assert!(surface.size.height > px(150.) && surface.bottom() <= terminal.bottom());
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));
    let set = workspace.read_with(cx, |workspace, _| workspace.bottom_terminal().unwrap().clone());
    cx.update(|window, cx| {
        assert_eq!(set.read(cx).dir(), &source.folder);
        assert!(set.read(cx).contains_focus(window, cx));
    });

    drag_divider(cx, "ide-explorer-resize", point(px(100.), px(12.)));
    let wider = cx.debug_bounds("ide-explorer").unwrap();
    let editor = cx.debug_bounds("ide-editor").unwrap();
    assert!(
        wider.size.width >= explorer.size.width + px(94.),
        "{explorer:?} -> {wider:?}"
    );
    assert!(wider.right() <= editor.left() && editor.size.width > px(0.));
    assert_eq!(cx.debug_bounds("bottom-panel"), Some(terminal));
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));

    drag_divider(cx, "bottom-panel-resize", point(px(12.), px(-56.)));
    let taller = cx.debug_bounds("bottom-panel").unwrap();
    assert!(
        taller.size.height >= terminal.size.height + px(50.),
        "{terminal:?} -> {taller:?}"
    );
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));

    cx.simulate_keystrokes(shortcut);
    draw(cx);
    assert!(cx.debug_bounds("bottom-panel").is_none());
    cx.simulate_keystrokes(shortcut);
    draw(cx);
    assert_eq!(cx.debug_bounds("bottom-panel"), Some(taller));
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.bottom_terminal().cloned()),
        Some(set.clone())
    );
    click("new-bottom-terminal", cx);
    draw(cx);
    assert_eq!(set.read_with(cx, |set, cx| set.listed(cx).len()), 2);

    click("toggle-ide-files", cx);
    draw(cx);
    assert!(cx.debug_bounds("ide-explorer").is_none());
    assert!(cx.debug_bounds("ide-explorer-resize").is_none());
    assert_eq!(cx.debug_bounds("ide-editor").unwrap().left(), px(0.));
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));
    click("toggle-ide-chat", cx);
    draw(cx);
    assert!(cx.debug_bounds("ide-chat").is_none());
    assert!(cx.debug_bounds("ide-explorer").is_none());
    assert!(cx.debug_bounds("bottom-panel").unwrap().size.width > taller.size.width);

    click("toggle-ide-chat", cx);
    click("toggle-ide-files", cx);
    draw(cx);
    assert_eq!(cx.debug_bounds("ide-explorer").unwrap().size.width, wider.size.width);
    assert_eq!(cx.debug_bounds("ide-chat"), Some(chat));
    assert_eq!(cx.debug_bounds("bottom-panel"), Some(taller));
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.bottom_terminal().cloned()),
        Some(set.clone())
    );

    // The bottom panel is every layout's: it stays under the session when the IDE closes, at the same height.
    click("toggle-code-ide", cx);
    draw(cx);
    let session = cx.debug_bounds("bottom-panel").expect("the panel stays");
    assert_eq!(session.size.height, taller.size.height);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.bottom_terminal().cloned()),
        Some(set)
    );
    click("toggle-code-ide", cx);
    draw(cx);
    assert_eq!(cx.debug_bounds("bottom-panel"), Some(taller));
}

#[gpui_kit::test]
fn actual_source_return_chip_consumes_the_exact_snapshot_once(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, original, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    let before = selection(&workspace, &original, &source, cx);
    // New sessions start closed; open this tool before testing its native controls.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.pick_tool(crate::workspace::side_pane::Tool::Files, window, cx);
    });
    let (owner, window, old) = detach(&workspace, cx);
    click("restore-session-files", cx);
    let fresh = returned(&workspace, owner, &old, cx);
    fresh.read_with(cx, |files, cx| assert_eq!(files.snapshot(cx), before));
    assert!(window.update(&mut cx.cx, |_, _, _| ()).is_err());
    cx.cx
        .update(|cx| super::super::returning::return_from(owner, window.window_id(), false, cx));
    draw(cx);
    assert_eq!(
        attached(&workspace, cx).expect("same fresh owner").entity_id(),
        fresh.entity_id()
    );
}
#[gpui_kit::test]
fn actual_detached_return_button_closes_the_old_native_presentation_once(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let source = SourceStore::new(&probe);
    let rpc = Rpc::default();
    let (workspace, original, cx) = setup(cx, &probe, &source, &rpc);
    isolate_navigation(&workspace, cx);
    let before = selection(&workspace, &original, &source, cx);
    let (owner, window, old) = detach(&workspace, cx);
    let mut detached_cx = VisualTestContext::from_window(window, &cx.cx);
    click("return-files-to-session", &mut detached_cx);
    let fresh = returned(&workspace, owner, &old, cx);
    fresh.read_with(cx, |files, cx| assert_eq!(files.snapshot(cx), before));
    assert!(window.update(&mut cx.cx, |_, _, _| ()).is_err());
}
#[gpui_kit::test]
fn picker_forwarding_with_identical_session_ids_keeps_original_store_and_other_view_unchanged(cx: &mut TestAppContext) {
    let _agents = crate::code_run::fixture_agents(vec![]);
    let probe = Probe::new();
    let a = SourceStore::new(&probe);
    let b = SourceStore::new(&probe);
    let rpc = Rpc::default();
    std::fs::write(a.folder.join("shared.rs"), "source A first\nsource A second\n").expect("actual source A file");
    std::fs::write(b.folder.join("shared.rs"), "source B only\n").expect("actual source B file");
    let (source, _, cx) = setup(cx, &probe, &a, &rpc);
    isolate_navigation(&source, cx);
    let source_window = source.update_in(cx, |_, window, _| window.window_handle());
    let (owner, detached_window, moved) = detach(&source, cx);
    let (other, other_files, cx) = setup(cx, &probe, &b, &rpc);
    isolate_navigation(&other, cx);
    other_files.update_in(cx, |files, window, cx| {
        files.open_at("shared.rs".into(), Some(1), window, cx)
    });
    cx.run_until_parked();
    let before = other_files.read_with(cx, |files, cx| files.snapshot(cx));
    source_window
        .update(&mut cx.cx, |_, window, cx| {
            source.update(cx, |source, cx| {
                source.open_in_files("shared.rs".into(), Some(2), window, cx)
            })
        })
        .expect("actual picker route from original source");
    cx.run_until_parked();
    moved.read_with(cx, |files, cx| {
        let file = files.fixture_preview().expect("forwarded actual file");
        assert_eq!(file.read(cx).snapshot().line, Some(2));
        assert_eq!(
            files.fixture_preview_text(cx).as_deref(),
            Some("source A first\nsource A second\n")
        );
    });
    other_files.read_with(cx, |files, cx| {
        assert_eq!(files.snapshot(cx), before);
        assert_eq!(files.fixture_preview_text(cx).as_deref(), Some("source B only\n"));
    });
    assert_eq!(detached(owner, cx).0.window_id(), detached_window.window_id());
    assert!(
        attached(&source, cx).is_none(),
        "forwarding cannot create a duplicate attached view"
    );
}
