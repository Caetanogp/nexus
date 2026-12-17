use core::prelude::v1::test;
use std::fs;

use file_watch::event::{AccessKind, EventKind, ModifyKind, RenameMode};
use gpui_kit::component::input::{Position, Undo};

use super::*;

const PATH: &str = "file.rs";
const ORIGINAL: &str = "// sample 🌱\r\nfn main() {}\r\n";

fn open<'a>(root: &Path, cx: &'a mut TestAppContext) -> (Entity<FileView>, &'a mut VisualTestContext) {
    fs::write(root.join(PATH), ORIGINAL).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
            crate::palette::ThemeChoice::Light,
            WindowAppearance::Light,
        )));
    });
    cx.add_window_view(|window, cx| {
        let place = Place::Here(Ok(crate::code::SessionFolder {
            path: root.to_path_buf(),
            base: None,
        }));
        FileView::new(place, PATH.into(), window, cx)
    })
}

fn editor(view: &Entity<FileView>, cx: &mut VisualTestContext) -> Entity<EditorState> {
    view.read_with(cx, |view, _| {
        let State::Ready {
            body: Body::Code { editor, .. },
            ..
        } = &view.state
        else {
            panic!("expected a loaded editor");
        };
        editor.clone()
    })
}

fn dirty(view: &Entity<FileView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| view.local_document().unwrap().dirty())
}

fn refresh(view: &Entity<FileView>, cx: &mut VisualTestContext) {
    view.read_with(cx, |view, _| {
        view.local_document()
            .unwrap()
            .requests
            .clone()
            .try_send(Request::Read)
            .unwrap();
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn undo_clears_dirty_and_a_save_only_cleans_the_bytes_it_wrote(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PATH);
    let (view, cx) = open(dir.path(), cx);
    let editor = editor(&view, cx);
    assert!(!dirty(&view, cx));
    editor.update_in(cx, |editor, window, cx| {
        editor.focus(window, cx);
        editor.insert("// local\r\n", window, cx);
    });
    assert!(dirty(&view, cx));
    cx.dispatch_action(Undo);
    assert!(!dirty(&view, cx));

    let saved = "// save started\n";
    editor.update_in(cx, |editor, window, cx| editor.replace_all(saved, window, cx));
    view.update_in(cx, |view, window, cx| {
        view.save(&SaveFile, window, cx);
        assert!(view.local_document().unwrap().saving());
        editor.update(cx, |editor, cx| {
            editor.replace_all("// typed during save\n", window, cx)
        });
        view.save(&SaveFile, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(path).unwrap(), saved);
    assert!(dirty(&view, cx));
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.value()).as_ref(),
        "// typed during save\n"
    );
}

#[gpui_kit::test]
fn disk_changes_reload_a_clean_editor_and_keep_a_dirty_draft(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PATH);
    let (view, cx) = open(dir.path(), cx);
    let editor = editor(&view, cx);
    let cursor = Position::new(1, 3);
    editor.update_in(cx, |editor, window, cx| editor.set_cursor_position(cursor, window, cx));

    let disk = "// changed externally\r\nfn other() {}\r\n";
    fs::write(&path, disk).unwrap();
    refresh(&view, cx);
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.value().as_ref(), disk);
        assert_eq!(editor.cursor_position(), cursor);
    });
    assert!(!dirty(&view, cx));

    let draft = "// unsaved draft\n";
    editor.update_in(cx, |editor, window, cx| editor.replace_all(draft, window, cx));
    fs::write(&path, "// another writer\n").unwrap();
    refresh(&view, cx);
    view.update_in(cx, |view, window, cx| {
        let document = view.local_document().unwrap();
        assert!(document.dirty());
        assert!(document.disk == DiskState::Changed);
        view.save(&SaveFile, window, cx);
        view.read_again(window, cx);
        assert!(view.discard == Some(super::super::Discard::ReadAgain));
    });
    assert_eq!(editor.read_with(cx, |editor, _| editor.value()).as_ref(), draft);
    assert_eq!(fs::read_to_string(&path).unwrap(), "// another writer\n");

    view.update_in(cx, FileView::read_again);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(!view.local_document().unwrap().dirty());
        assert_eq!(view.fixture_preview_text(), Some("// another writer\n"));
    });
}

const LINES: &str = "one\ntwo\nthree\nfour\n";
/// The person's unsaved line 2, and the agent's write to the same line.
const MINE: &str = "one\nTWO (mine)\nthree\nfour\n";
const AGENTS: &str = "one\ntwo (agent)\nthree\nfour\n";

fn held(view: &Entity<FileView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| view.local_document().unwrap().holds_change())
}

fn buffer(editor: &Entity<EditorState>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.value().to_string())
}

/// A buffer with `yours` unsaved, then `theirs` written to disk by another writer (the agent).
fn agent_writes<'a>(
    root: &Path,
    yours: &str,
    theirs: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<FileView>, &'a mut VisualTestContext) {
    let (view, cx) = open(root, cx);
    fs::write(root.join(PATH), LINES).unwrap();
    refresh(&view, cx);
    let editor = editor(&view, cx);
    assert_eq!(buffer(&editor, cx), LINES);
    editor.update_in(cx, |editor, window, cx| editor.replace_all(yours, window, cx));
    cx.run_until_parked();
    fs::write(root.join(PATH), theirs).unwrap();
    refresh(&view, cx);
    (view, cx)
}

/// Current → Current, merged: "the agent's edits on untouched lines land live" in a buffer with unsaved edits.
#[gpui_kit::test]
fn the_agents_edit_on_untouched_lines_lands_in_a_dirty_buffer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = agent_writes(dir.path(), "ONE\ntwo\nthree\nfour\n", "one\ntwo\nthree\nFOUR\n", cx);
    let editor = editor(&view, cx);
    assert_eq!(buffer(&editor, cx), "ONE\ntwo\nthree\nFOUR\n");
    assert!(!held(&view, cx));
    assert!(dirty(&view, cx), "the person's line is still unsaved");
    view.update_in(cx, |view, window, cx| {
        assert!(view.local_document().unwrap().can_save_now());
        assert_eq!(view.fixture_preview_text(), Some("one\ntwo\nthree\nFOUR\n"));
        view.save(&SaveFile, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(dir.path().join(PATH)).unwrap(),
        "ONE\ntwo\nthree\nFOUR\n"
    );
}

/// Current → Changed: "When the agent wants lines you are editing, it holds its change and asks".
#[gpui_kit::test]
fn an_overlapping_write_is_held_and_never_overwrites_yours(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = agent_writes(dir.path(), MINE, AGENTS, cx);
    let editor = editor(&view, cx);
    assert!(held(&view, cx));
    assert_eq!(buffer(&editor, cx), "one\nTWO (mine)\nthree\nfour\n");
    view.update_in(cx, |view, window, cx| {
        assert!(
            !view.local_document().unwrap().can_save_now(),
            "no save over a held change"
        );
        view.save(&SaveFile, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(dir.path().join(PATH)).unwrap(),
        "one\ntwo (agent)\nthree\nfour\n"
    );
}

/// Changed → Current by Keep yours: the buffer stays, and a save writes it.
#[gpui_kit::test]
fn keep_yours_keeps_the_buffer_and_lets_it_save(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = agent_writes(dir.path(), MINE, AGENTS, cx);
    view.update_in(cx, |view, window, cx| {
        view.resolve_held(Resolve::KeepYours, window, cx);
        assert!(view.local_document().unwrap().can_save_now());
        view.save(&SaveFile, window, cx);
    });
    cx.run_until_parked();
    assert!(!held(&view, cx));
    assert_eq!(
        fs::read_to_string(dir.path().join(PATH)).unwrap(),
        "one\nTWO (mine)\nthree\nfour\n"
    );
}

/// Changed → Current by Take the agent's: the buffer is the disk's, and clean.
#[gpui_kit::test]
fn take_the_agents_loads_the_disk_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = agent_writes(dir.path(), MINE, AGENTS, cx);
    view.update_in(cx, |view, window, cx| {
        view.resolve_held(Resolve::TakeTheirs, window, cx)
    });
    cx.run_until_parked();
    let editor = editor(&view, cx);
    assert_eq!(buffer(&editor, cx), "one\ntwo (agent)\nthree\nfour\n");
    assert!(!dirty(&view, cx) && !held(&view, cx));
}

/// Changed → Current by Keep both: both versions of the place, marked, and unsaved.
#[gpui_kit::test]
fn keep_both_puts_both_versions_in_the_buffer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = agent_writes(dir.path(), MINE, "one\ntwo (agent)\nthree\nFOUR\n", cx);
    view.update_in(cx, |view, window, cx| view.resolve_held(Resolve::KeepBoth, window, cx));
    cx.run_until_parked();
    let editor = editor(&view, cx);
    assert_eq!(
        buffer(&editor, cx),
        "one\n<<<<<<< Yours\nTWO (mine)\n=======\ntwo (agent)\n>>>>>>> The agent's\nthree\nFOUR\n"
    );
    assert!(dirty(&view, cx) && !held(&view, cx));
}

/// Changed → Current when the other writer puts the base back: nothing is held any more.
#[gpui_kit::test]
fn a_held_change_clears_when_the_disk_returns_to_the_base(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = agent_writes(dir.path(), MINE, AGENTS, cx);
    fs::write(dir.path().join(PATH), LINES).unwrap();
    refresh(&view, cx);
    assert!(!held(&view, cx));
    view.read_with(cx, |view, _| assert!(view.local_document().unwrap().can_save_now()));
}

#[test]
fn directory_watch_filters_reads_and_keeps_atomic_replacements() {
    let dir = Path::new("project");
    let target = dir.join(PATH);
    let temporary = dir.join("temp.rs");
    let rename = file_watch::Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
        .add_path(temporary.clone())
        .add_path(target.clone());
    assert!(affects_file(&rename, &target, dir, None));

    let read = file_watch::Event::new(EventKind::Access(AccessKind::Any)).add_path(target.clone());
    assert!(!affects_file(&read, &target, dir, None));

    let unrelated = file_watch::Event::new(EventKind::Modify(ModifyKind::Any)).add_path(temporary);
    assert!(!affects_file(&unrelated, &target, dir, None));
}

#[test]
fn file_extensions_resolve_to_tree_sitter_queries() {
    use gpui_kit::component::highlighter::{LanguageRegistry, SyntaxHighlighter};

    super::super::init_highlighting();
    for path in [
        "main.rs",
        "view.tsx",
        "tool.py",
        "config.json",
        "App.swift",
        "Program.cs",
    ] {
        let language = super::super::super::files::language_of(path);
        let grammar = LanguageRegistry::singleton().language(language).unwrap();
        assert!(grammar.has_grammar() && !grammar.highlights.is_empty(), "{path}");
        assert_eq!(SyntaxHighlighter::new(language).language().as_ref(), language);
    }
}

#[gpui_kit::test]
fn a_save_completed_during_transfer_becomes_the_restored_drafts_disk_baseline(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PATH);
    let (view, cx) = open(dir.path(), cx);
    let editor = editor(&view, cx);
    let saving = "// saved by the old window\n";
    let newer = "// typed after save started\n";
    editor.update_in(cx, |editor, window, cx| editor.replace_all(newer, window, cx));
    let saved = view.update(cx, |view, cx| {
        let State::Ready {
            body: Body::Code { local: Some(local), .. },
            ..
        } = &mut view.state
        else {
            panic!("expected a local document");
        };
        local.write = Some(PendingWrite::Saving(saving.into()));
        let saved = view.saved_file(cx);
        view.retire(cx);
        saved
    });
    fs::write(&path, saving).unwrap();

    let (restored, cx) = cx.add_window_view(|window, cx| {
        let place = Place::Here(Ok(crate::code::SessionFolder {
            path: dir.path().into(),
            base: None,
        }));
        FileView::resume(place, saved, std::sync::Arc::new(|| true), window, cx)
    });
    cx.run_until_parked();
    restored.update_in(cx, |view, window, cx| {
        assert!(view.local_document().unwrap().can_save_now());
        assert_eq!(view.fixture_preview_text(), Some(saving));
        assert_eq!(view.fixture_buffer(cx).unwrap().as_ref(), newer);
        view.save(&SaveFile, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    assert!(!dirty(&restored, cx));
}

#[gpui_kit::test]
fn git_blame_follows_the_caret_and_the_unsaved_buffer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(root)
            .args([
                "-c",
                "core.autocrlf=false",
                "-c",
                "user.email=editor@example.com",
                "-c",
                "core.hooksPath=.git/no-hooks",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init"]);
    fs::write(root.join(PATH), "// original\r\nfn main() {}\r\n").unwrap();
    git(&["add", PATH]);
    git(&[
        "-c",
        "user.name=First Author",
        "commit",
        "--no-gpg-sign",
        "-m",
        "First commit",
    ]);
    fs::write(root.join(PATH), ORIGINAL).unwrap();
    git(&["add", PATH]);
    git(&[
        "-c",
        "user.name=Second Author",
        "commit",
        "--no-gpg-sign",
        "-m",
        "Change first line",
    ]);

    let (view, cx) = open(root, cx);
    let editor = editor(&view, cx);
    let footer = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| {
            view.local_document().unwrap().git.as_ref().unwrap().footer().unwrap().0
        })
    };
    cx.run_until_parked();
    assert!(footer(cx).starts_with("Second Author"));
    editor.update_in(cx, |editor, window, cx| {
        editor.focus(window, cx);
        editor.set_cursor_position(Position::new(1, 0), window, cx);
    });
    cx.run_until_parked();
    assert!(footer(cx).starts_with("First Author"));

    editor.update_in(cx, |editor, window, cx| editor.insert("// unsaved 🌱\r\n", window, cx));
    editor.update_in(cx, |editor, window, cx| {
        editor.set_cursor_position(Position::new(1, 0), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(footer(cx), "Uncommitted changes");
    assert!(dirty(&view, cx));
    assert_eq!(fs::read_to_string(root.join(PATH)).unwrap(), ORIGINAL);

    editor.update_in(cx, |editor, window, cx| {
        editor.set_cursor_position(Position::new(2, 0), window, cx)
    });
    cx.run_until_parked();
    assert!(footer(cx).starts_with("First Author"));
    cx.dispatch_action(Undo);
    cx.run_until_parked();
    assert!(!dirty(&view, cx));
    editor.update_in(cx, |editor, window, cx| {
        editor.set_cursor_position(Position::new(1, 0), window, cx)
    });
    cx.run_until_parked();
    assert!(footer(cx).starts_with("First Author"));
}

#[gpui_kit::test]
fn accepting_ghost_text_with_tab_marks_the_file_dirty_and_undo_restores_it(cx: &mut TestAppContext) {
    use gpui_kit::component::input::{CompletionProvider, Rope};
    use lsp_types::{
        CompletionContext, CompletionResponse, InlineCompletionContext, InlineCompletionItem, InlineCompletionResponse,
    };
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    struct Suggestion(Rc<Cell<usize>>);
    impl CompletionProvider for Suggestion {
        fn completions(
            &self,
            _: &Rope,
            _: usize,
            _: CompletionContext,
            _: &mut Window,
            _: &mut App,
        ) -> Task<anyhow::Result<CompletionResponse>> {
            Task::ready(Ok(CompletionResponse::Array(Vec::new())))
        }

        fn is_completion_trigger(&self, _: usize, _: &str, _: &mut App) -> bool {
            false
        }

        fn inline_completion_debounce(&self) -> Duration {
            Duration::from_millis(1)
        }

        fn inline_completion(
            &self,
            _: &Rope,
            _: usize,
            _: InlineCompletionContext,
            _: &mut Window,
            _: &mut App,
        ) -> Task<anyhow::Result<InlineCompletionResponse>> {
            self.0.set(self.0.get() + 1);
            Task::ready(Ok(InlineCompletionResponse::Array(vec![InlineCompletionItem {
                insert_text: "next\r\n".into(),
                insert_text_format: None,
                filter_text: None,
                range: None,
                command: None,
            }])))
        }
    }

    let root = tempfile::tempdir().unwrap();
    let (view, cx) = open(root.path(), cx);
    let editor = editor(&view, cx);
    let requests = Rc::new(Cell::new(0));
    editor.update_in(cx, |editor, window, cx| {
        editor.lsp_mut().completion_provider = Some(Rc::new(Suggestion(requests.clone())));
        editor.set_selected_range(0..1, cx);
        editor.focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_input("prefix ");
    cx.run_until_parked();
    view.update_in(cx, |view, window, cx| view.save(&SaveFile, window, cx));
    cx.run_until_parked();
    assert!(!dirty(&view, cx));

    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(requests.get(), 1);
    cx.simulate_keystrokes("tab");
    assert!(dirty(&view, cx));
    let accepted = editor.read_with(cx, |editor, _| editor.value());
    let saved = format!("prefix {}", &ORIGINAL[1..]);
    assert_eq!(accepted.as_ref(), format!("prefix next\r\n{}", &ORIGINAL[1..]));
    assert_eq!(fs::read_to_string(root.path().join(PATH)).unwrap(), saved);

    // GPUI treats a multiline suggestion as one edit in its native history.
    cx.dispatch_action(Undo);
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |editor, _| editor.value()).as_ref(), saved);
    assert!(!dirty(&view, cx));
}

#[gpui_kit::test]
fn document_formatting_preserves_selection_and_undoes_as_one_unsaved_change(cx: &mut TestAppContext) {
    use crate::language_server::formatting::Patch;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let (view, cx) = open(dir.path(), cx);
    let editor = editor(&view, cx);
    editor.update_in(cx, |editor, window, cx| {
        editor.focus(window, cx);
        let source = editor.text().clone();
        let selected = ORIGINAL.find("main").unwrap();
        editor.set_selected_range_with_direction(selected..selected + 4, true, cx);
        let patch = Patch::read(
            &source,
            json!([
                { "range": { "start": { "line": 1, "character": 11 }, "end": { "line": 1, "character": 12 } }, "newText": "\r\n}" },
                { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "\r\n" },
            ]),
        )
        .unwrap()
        .unwrap();
        super::super::format::apply(editor, &source, patch, window, cx);
    });

    assert!(dirty(&view, cx));
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.value().as_ref(), "\r\n// sample 🌱\r\nfn main() {\r\n}\r\n");
        assert_eq!(editor.selected_value().as_ref(), "main");
        assert!(editor.is_selection_reversed());
    });
    assert_eq!(fs::read_to_string(dir.path().join(PATH)).unwrap(), ORIGINAL);

    cx.dispatch_action(Undo);
    assert!(!dirty(&view, cx));
    assert_eq!(editor.read_with(cx, |editor, _| editor.value()).as_ref(), ORIGINAL);
}

#[gpui_kit::test]
fn leaving_a_tab_cancels_its_pending_reload(cx: &mut TestAppContext) {
    use crate::files::Files;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("first.rs"), "fn first() {}\n").unwrap();
    fs::write(dir.path().join("second.rs"), "fn second() {}\n").unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
            crate::palette::ThemeChoice::Light,
            WindowAppearance::Light,
        )));
    });
    let (files, cx) = cx.add_window_view(|window, cx| {
        let place = Place::Here(Ok(crate::code::SessionFolder {
            path: dir.path().to_path_buf(),
            base: None,
        }));
        Files::new(place, window, cx)
    });
    files.update_in(cx, |files, window, cx| {
        files.set_ide(true, cx);
        files.open_at("first.rs".into(), None, window, cx);
    });
    cx.run_until_parked();
    let first = files.read_with(cx, |files, _| files.fixture_preview().unwrap());
    let unsaved = "// keep this draft\nfn first() {}\n";
    first.update_in(cx, |file, window, cx| file.fixture_set_text(unsaved, window, cx));
    cx.run_until_parked();
    first.update_in(cx, |file, window, cx| file.read_again(window, cx));
    assert!(first.read_with(cx, |file, _| file.discard == Some(super::super::Discard::ReadAgain)));

    for path in ["second.rs", "first.rs"] {
        files.update_in(cx, |files, window, cx| files.open_at(path.into(), None, window, cx));
        cx.run_until_parked();
    }
    assert_eq!(
        files.read_with(cx, |files, _| files.fixture_preview()),
        Some(first.clone())
    );
    first.update_in(cx, |file, window, cx| file.read_again(window, cx));
    cx.run_until_parked();
    assert_eq!(
        first.read_with(cx, |file, cx| file.fixture_buffer(cx).unwrap().to_string()),
        unsaved
    );

    first.update_in(cx, |file, window, cx| file.read_again(window, cx));
    cx.run_until_parked();
    assert_eq!(
        first.read_with(cx, |file, cx| file.fixture_buffer(cx).unwrap().to_string()),
        "fn first() {}\n",
    );
}

#[gpui_kit::test]
fn missing_file_can_recover_the_draft_and_save_when_the_file_returns(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(PATH);
    let (view, cx) = open(dir.path(), cx);
    let unsaved = "// keep this draft\nfn main() {}\n";
    view.update_in(cx, |file, window, cx| file.fixture_set_text(unsaved, window, cx));
    fs::remove_file(&path).unwrap();
    refresh(&view, cx);
    assert!(!view.read_with(cx, |file, _| file.local_document().unwrap().can_save_now()));
    view.update_in(cx, |file, window, cx| file.save(&SaveFile, window, cx));
    cx.run_until_parked();
    assert!(!path.exists());

    view.update(cx, |file, cx| file.copy_draft(cx));
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
            Some(unsaved)
        )
    });

    fs::write(&path, ORIGINAL).unwrap();
    view.update(cx, |file, cx| file.check_disk(cx));
    cx.run_until_parked();
    assert!(view.read_with(cx, |file, _| file.local_document().unwrap().can_save_now()));
    assert_eq!(
        view.read_with(cx, |file, cx| file.fixture_buffer(cx).unwrap().to_string()),
        unsaved
    );
    view.update_in(cx, |file, window, cx| file.save(&SaveFile, window, cx));
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(path).unwrap(), unsaved);
}

fn themed(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
            crate::palette::ThemeChoice::Light,
            WindowAppearance::Light,
        )));
    });
}

/// A file on a machine that does not answer.
fn away() -> Place {
    Place::Server(crate::server::ServerPlace {
        machines: nexus_desktop_sessions::machine_source::MachineSource::isolated().machines,
        machine: "m1".into(),
        thread: Some("t1".into()),
        project: None,
    })
}

fn text_file(text: &str) -> Preview {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(PATH), text).unwrap();
    output_files::read(dir.path(), PATH).unwrap()
}

/// Files moves between windows while its machine sleeps: the unsaved edits move too, and still save.
#[gpui_kit::test]
fn unsaved_edits_move_while_their_machine_is_away(cx: &mut TestAppContext) {
    themed(cx);
    let saved = super::super::SavedFile {
        view: super::super::FileViewState {
            path: PATH.into(),
            ..Default::default()
        },
        draft: Some(Box::new(Draft {
            preview: text_file(ORIGINAL),
            text: "// mine\n".into(),
            selection: 0..0,
            reversed: false,
            scroll: Point::default(),
            pending_write: None,
        })),
    };
    let (view, cx) =
        cx.add_window_view(|window, cx| FileView::resume(away(), saved, std::sync::Arc::new(|| true), window, cx));
    cx.run_until_parked();
    let editor = editor(&view, cx);
    assert_eq!(buffer(&editor, cx), "// mine\n");
    view.read_with(cx, |view, _| {
        let document = view.local_document().expect("still open for editing");
        assert!(document.can_save_now(), "a save wakes the machine");
    });
    view.update_in(cx, |view, window, cx| view.recover(window, cx));
    cx.run_until_parked();
    assert_eq!(buffer(&editor, cx), "// mine\n");
}

/// A file that could not be read while its machine was away is read once the machine is back.
#[gpui_kit::test]
fn a_file_that_failed_is_read_when_its_machine_is_back(cx: &mut TestAppContext) {
    themed(cx);
    let (view, cx) = cx.add_window_view(|window, cx| FileView::new(away(), PATH.into(), window, cx));
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert!(matches!(view.state, State::Failed(_))));
    let (send, read) = futures::channel::oneshot::channel();
    assert!(send.send(Ok((text_file(LINES), true))).is_ok());
    view.update_in(cx, |view, window, cx| {
        view.pending_preview = Some(read);
        view.recover(window, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert_eq!(view.fixture_preview_text(), Some(LINES)));
}
