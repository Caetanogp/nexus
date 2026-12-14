//! Real Files entities retain only plain state and reject delayed read publication.
use super::{Files, FilesState};
use crate::{Place, file_lifetime::Guard, file_view::FileViewEvent, palette::Palette};
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, IntoElement, Render, TestAppContext, Window, WindowAppearance, div};
use nexus_workbench::files;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
/// Own only this fixture's UUID directory; never touch application stores or settings.
struct TempDir(std::path::PathBuf);
impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("nexus files fixture {}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).expect("create isolated fixture directory");
        Self(path)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Host;
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
fn init(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        cx.set_global(crate::pages::Theme(Palette::for_choice(
            crate::palette::ThemeChoice::Light,
            WindowAppearance::Light,
        )))
    });
}
fn place(root: &Path) -> Place {
    Place::Here(Ok(crate::code::SessionFolder {
        path: root.into(),
        base: None,
    }))
}
#[gpui_kit::test]
fn a_held_list_cannot_publish_after_source_authority_changes(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    std::fs::write(dir.path().join("original.rs"), "text").unwrap();
    let epoch = Arc::new(AtomicU64::new(1));
    let captured = epoch.clone();
    let guard: Guard = Arc::new(move || captured.load(Ordering::SeqCst) == 1);
    let (send, pending) = oneshot::channel();
    let (host, cx) = cx.add_window_view(|_, _| Host);
    let view = host.update_in(cx, |_, window, cx| {
        cx.new(|cx| Files::fixture_list(place(dir.path()), FilesState::default(), guard, pending, window, cx))
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert!(view.loading && view.files.is_empty()));
    epoch.store(3, Ordering::SeqCst);
    let list = files::list(dir.path()).map(|list| (list.files, list.truncated));
    assert!(send.send((list, HashMap::new())).is_ok());
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(!view.is_current());
        assert!(view.files.is_empty());
        assert!(view.rows.is_empty());
    });
}
#[gpui_kit::test]
fn plain_snapshot_recreates_filter_and_open_file_and_retires_strong_old_entities(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    std::fs::write(dir.path().join("file.rs"), "one\ntwo").unwrap();
    let (host, cx) = cx.add_window_view(|_, _| Host);
    let state = FilesState {
        query: "file".into(),
        all: true,
        expanded: HashSet::from(["src".into()]),
        ..Default::default()
    };
    let view = host.update_in(cx, |_, window, cx| {
        cx.new(|cx| Files::restore(place(dir.path()), state, Arc::new(|| true), window, cx))
    });
    view.update_in(cx, |view, window, cx| {
        view.open_at("file.rs".into(), Some(2), window, cx)
    });
    cx.run_until_parked();
    let (old_filter, old_child, expected) = view.read_with(cx, |view, cx| {
        (
            view.filter.clone().expect("filter"),
            view.fixture_preview().expect("tab"),
            view.snapshot(cx),
        )
    });
    let saved = view.update(cx, |view, cx| view.retain(cx));
    assert_eq!(saved, expected);
    view.update_in(cx, |view, window, cx| {
        view.open_at("new.rs".into(), None, window, cx);
        view.refresh(cx);
        assert!(view.is_retired());
        assert!(view.fixture_preview().is_none());
        assert!(!view.tabs.has_documents());
        assert!(view.filter.is_none());
    });
    old_child.read_with(cx, |view, _| assert!(view.is_retired()));
    let fresh = host.update_in(cx, |_, window, cx| {
        cx.new(|cx| Files::restore(place(dir.path()), saved, Arc::new(|| true), window, cx))
    });
    cx.run_until_parked();
    fresh.read_with(cx, |view, cx| {
        assert!(view.is_current());
        assert_eq!(view.snapshot(cx), expected);
        assert_ne!(view.filter.as_ref().unwrap().entity_id(), old_filter.entity_id());
        assert_eq!(view.filter.as_ref().unwrap().read(cx).value().as_ref(), "file");
        assert_ne!(view.fixture_preview().unwrap().entity_id(), old_child.entity_id());
    });
}

#[gpui_kit::test]
fn file_tabs_keep_drafts_across_browsing_and_confirm_before_closing(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    std::fs::write(dir.path().join("first.rs"), "fn first() {}\n").unwrap();
    std::fs::write(dir.path().join("second.rs"), "fn second() {}\n").unwrap();
    let (files, cx) = cx.add_window_view(|window, cx| Files::new(place(dir.path()), window, cx));
    files.update_in(cx, |files, window, cx| {
        files.open_at("first.rs".into(), None, window, cx)
    });
    cx.run_until_parked();
    let first = files.read_with(cx, |files, _| files.fixture_preview().expect("first tab"));
    first.update_in(cx, |file, window, cx| {
        file.fixture_set_text("// unsaved\nfn first() {}\n", window, cx)
    });
    for ide in [true, false] {
        files.update(cx, |files, cx| files.set_ide(ide, cx));
        files.read_with(cx, |files, _| assert_eq!(files.fixture_preview(), Some(first.clone())));
        first.read_with(cx, |file, cx| {
            assert!(file.dirty());
            assert_eq!(file.fixture_buffer(cx).unwrap().as_ref(), "// unsaved\nfn first() {}\n");
        });
    }
    first.update(cx, |_, cx| cx.emit(FileViewEvent::Browse));
    files.read_with(cx, |files, _| {
        assert!(files.fixture_preview().is_none());
        assert!(files.tabs.has_documents());
    });

    files.update_in(cx, |files, window, cx| {
        files.open_at("second.rs".into(), None, window, cx)
    });
    cx.run_until_parked();
    let second = files.read_with(cx, |files, _| files.fixture_preview().expect("second tab"));
    files.update_in(cx, |files, window, cx| {
        files.open_at("./first.rs".into(), Some(2), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(
        files.read_with(cx, |files, _| files.fixture_preview()),
        Some(first.clone())
    );
    first.read_with(cx, |file, cx| {
        assert!(file.dirty());
        assert_eq!(file.snapshot().line, Some(2));
        assert_eq!(file.fixture_buffer(cx).unwrap().as_ref(), "// unsaved\nfn first() {}\n");
    });

    files.update_in(cx, |files, window, cx| {
        files.select_tab(second.entity_id(), cx);
        files.close_tab(first.entity_id(), window, cx);
        assert_eq!(files.fixture_preview(), Some(first.clone()));
        assert!(!first.read(cx).is_retired());
        files.close_tab(first.entity_id(), window, cx);
        assert_eq!(files.fixture_preview(), Some(second));
        assert!(first.read(cx).is_retired());
    });
    assert_eq!(
        std::fs::read_to_string(dir.path().join("first.rs")).unwrap(),
        "fn first() {}\n"
    );
}

#[gpui_kit::test]
fn following_files_uses_a_preview_until_the_person_edits(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    std::fs::write(dir.path().join("first.rs"), "fn first() {}\n").unwrap();
    std::fs::write(dir.path().join("second.rs"), "fn second() {}\n").unwrap();
    let (files, cx) = cx.add_window_view(|window, cx| Files::new(place(dir.path()), window, cx));
    files.update_in(cx, |files, window, cx| {
        files.follow_at("first.rs".into(), Some(1), window, cx)
    });
    cx.run_until_parked();
    let first = files.read_with(cx, |files, _| {
        assert!(!files.tabs.has_documents());
        files.fixture_preview().expect("followed file")
    });
    first.update_in(cx, |file, window, cx| {
        file.fixture_set_text("// first draft\n", window, cx)
    });
    files.update_in(cx, |files, window, cx| {
        assert!(files.tabs.has_documents());
        files.follow_at("second.rs".into(), Some(1), window, cx);
        assert_eq!(files.fixture_preview(), Some(first.clone()));
        files.open_at("second.rs".into(), None, window, cx);
    });
    cx.run_until_parked();
    let second = files.read_with(cx, |files, _| files.fixture_preview().expect("second tab"));
    second.update_in(cx, |file, window, cx| {
        file.fixture_set_text("// second draft\n", window, cx)
    });

    let saved = files.update(cx, |files, cx| files.retain(cx));
    first.read_with(cx, |file, _| assert!(file.is_retired()));
    second.read_with(cx, |file, _| assert!(file.is_retired()));
    std::fs::write(dir.path().join("first.rs"), "// external edit\n").unwrap();
    std::fs::remove_file(dir.path().join("second.rs")).unwrap();

    let (restored, cx) =
        cx.add_window_view(|window, cx| Files::restore(place(dir.path()), saved, Arc::new(|| true), window, cx));
    cx.run_until_parked();
    restored.update_in(cx, |files, window, cx| {
        let active = files.fixture_preview().expect("restored selection");
        assert_eq!(active.read(cx).path(), "second.rs");
        assert!(active.read(cx).dirty());
        assert_eq!(
            active.read(cx).fixture_buffer(cx).unwrap().as_ref(),
            "// second draft\n"
        );
        files.open_at("first.rs".into(), None, window, cx);
        let other = files.fixture_preview().expect("restored background tab");
        assert_ne!(other, first);
        assert!(other.read(cx).dirty());
        assert_eq!(other.read(cx).fixture_buffer(cx).unwrap().as_ref(), "// first draft\n");
    });
}

/// The preview tab ("a preview tab italic until edited"): one click in the tree previews, a second file replaces the
/// preview and retires it, a double click pins, and closing it goes back to the tree.
#[gpui_kit::test]
fn a_clicked_file_previews_until_a_double_click_pins_it(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    std::fs::write(dir.path().join("first.rs"), "fn first() {}\n").unwrap();
    std::fs::write(dir.path().join("second.rs"), "fn second() {}\n").unwrap();
    let (files, cx) = cx.add_window_view(|window, cx| Files::new(place(dir.path()), window, cx));
    cx.run_until_parked();
    let row = |files: &Files, path: &str| files.rows.iter().position(|row| row.path == path).expect(path);

    // Tree → preview: one click.
    files.update_in(cx, |files, window, cx| {
        let ix = row(files, "first.rs");
        files.click(ix, false, window, cx);
    });
    cx.run_until_parked();
    let first = files.read_with(cx, |files, _| {
        assert!(files.tabs.has_preview() && !files.tabs.has_documents());
        files.fixture_preview().expect("first previews")
    });

    // Preview → retired: another click replaces it.
    files.update_in(cx, |files, window, cx| {
        let ix = row(files, "second.rs");
        files.click(ix, false, window, cx);
    });
    cx.run_until_parked();
    let second = files.read_with(cx, |files, cx| {
        assert!(first.read(cx).is_retired(), "the replaced preview retires");
        assert!(files.tabs.has_preview() && !files.tabs.has_documents());
        files.fixture_preview().expect("second previews")
    });

    // Preview → pinned: a double click on its tab.
    files.update(cx, |files, cx| files.pin_preview_tab(cx));
    files.read_with(cx, |files, cx| {
        assert!(!files.tabs.has_preview() && files.tabs.has_documents());
        assert_eq!(files.fixture_preview(), Some(second.clone()));
        assert!(!second.read(cx).is_retired());
    });

    // Tree → preview → tree: its close button.
    files.update_in(cx, |files, window, cx| {
        files.preview_file("first.rs".into(), window, cx)
    });
    cx.run_until_parked();
    let again = files.read_with(cx, |files, _| files.fixture_preview().expect("first previews again"));
    files.update_in(cx, |files, window, cx| files.browse(window, cx));
    files.read_with(cx, |files, cx| {
        assert!(!files.tabs.has_preview());
        assert!(again.read(cx).is_retired());
    });

    // A double click in the tree pins at once.
    files.update_in(cx, |files, window, cx| {
        let ix = row(files, "first.rs");
        files.click(ix, true, window, cx);
    });
    cx.run_until_parked();
    files.read_with(cx, |files, cx| {
        assert!(!files.tabs.has_preview() && files.tabs.has_documents());
        assert_eq!(files.fixture_open_path(cx).as_deref(), Some("first.rs"));
    });
}

/// Preview → pinned on edit, from a click (the agent's follow already had this).
#[gpui_kit::test]
fn an_edit_pins_the_preview_tab(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    std::fs::write(dir.path().join("first.rs"), "fn first() {}\n").unwrap();
    let (files, cx) = cx.add_window_view(|window, cx| Files::new(place(dir.path()), window, cx));
    files.update_in(cx, |files, window, cx| {
        files.preview_file("first.rs".into(), window, cx)
    });
    cx.run_until_parked();
    let first = files.read_with(cx, |files, _| {
        assert!(files.tabs.has_preview());
        files.fixture_preview().expect("previewed")
    });
    first.update_in(cx, |file, window, cx| file.fixture_set_text("// edited\n", window, cx));
    files.read_with(cx, |files, _| {
        assert!(!files.tabs.has_preview(), "the edit pinned it");
        assert_eq!(files.fixture_preview(), Some(first.clone()));
        assert!(files.tabs.has_documents());
    });
}

/// A file without a buffer (an image) stays in the shared preview: a double click does not pin it.
#[gpui_kit::test]
fn a_preview_without_a_buffer_is_not_pinned(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    std::fs::write(dir.path().join("blob.bin"), [0u8, 159, 146, 150, 0, 1, 2]).unwrap();
    let (files, cx) = cx.add_window_view(|window, cx| Files::new(place(dir.path()), window, cx));
    files.update_in(cx, |files, window, cx| {
        files.preview_file("blob.bin".into(), window, cx)
    });
    cx.run_until_parked();
    files.update(cx, |files, cx| files.pin_preview_tab(cx));
    files.read_with(cx, |files, _| {
        assert!(files.tabs.has_preview());
        assert!(!files.tabs.has_documents());
    });
}

#[gpui_kit::test]
fn definitions_open_in_files_tabs_at_the_utf16_position(cx: &mut TestAppContext) {
    init(cx);
    let dir = TempDir::new();
    let header = "/* 🦀 */ int value = 7;\n";
    std::fs::write(dir.path().join("main.c"), "#include \"helper.h\"\n").unwrap();
    std::fs::write(dir.path().join("helper.h"), header).unwrap();
    let (files, cx) = cx.add_window_view(|window, cx| Files::new(place(dir.path()), window, cx));
    files.update_in(cx, |files, window, cx| files.open_at("main.c".into(), None, window, cx));
    cx.run_until_parked();
    let origin = files.read_with(cx, |files, _| files.fixture_preview().unwrap());
    let prefix = &header[..header.find("value").unwrap()];
    let server_position = lsp_types::Position::new(0, prefix.encode_utf16().count() as u32);
    let editor_position = lsp_types::Position::new(0, prefix.chars().count() as u32);
    origin.update(cx, |_, cx| {
        cx.emit(FileViewEvent::Definition("helper.h".into(), server_position))
    });
    cx.run_until_parked();

    let target = files.read_with(cx, |files, _| files.fixture_preview().unwrap());
    target.read_with(cx, |file, cx| {
        assert_eq!(file.path(), "helper.h");
        assert_eq!(file.fixture_caret(cx), Some(editor_position));
    });
    files.update(cx, |files, cx| files.select_tab(origin.entity_id(), cx));
    assert_eq!(files.read_with(cx, |files, _| files.fixture_preview()), Some(origin));
}
