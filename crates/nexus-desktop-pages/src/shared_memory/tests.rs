#[path = "bulk_tests.rs"]
mod bulk;

use super::{Filter, Repository, SharedMemory, Source, Store, TestAppContext, build_view};
use crate::Theme;
use crate::palette::{Palette, ThemeChoice};
use gpui_kit::{Context, Entity, IntoElement, Modifiers, Render, Window, WindowAppearance, point, px};
use nexus_agent_memory::Scope;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn git_checkout(parent: &Path, name: &str) -> PathBuf {
    let checkout = parent.join(name);
    std::fs::create_dir(&checkout).expect("checkout directory");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&checkout)
            .status()
            .expect("start git")
            .success()
    );
    Repository::checkout(&checkout).expect("checkout root")
}

pub(super) fn git(checkout: &Path, args: &[&str]) {
    let result = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(checkout)
        .output()
        .expect("run fixture Git command");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
}

fn shown(page: &SharedMemory) -> Vec<String> {
    page.visible
        .iter()
        .map(|index| page.snapshot.entries[*index].entry.text.clone())
        .collect()
}

#[gpui_kit::test]
fn shared_memory_restores_the_chosen_folder_across_app_restarts(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("fixture directory");
    let checkout = git_checkout(temp.path(), "checkout");
    let repo = Repository::discover(&checkout).expect("fixture repository");
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).expect("enable shared memory");
    store
        .remember(Scope::Personal, Source::Person, "For all projects.")
        .expect("save personal note");

    let selection_file = temp.path().join("config/shared-memory-repository.json");
    let page = cx.update(|cx| build_view(Ok(store.clone()), Some(selection_file.clone()), cx));
    cx.run_until_parked();
    page.update(cx, |page, cx| page.select_repository(checkout.clone(), cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let page = page.read(cx);
        // Choosing a folder picks its repository, which has no notes yet.
        assert_eq!(page.filter, Filter::Repository(scope_key(&repo.scope())));
        assert!(shown(page).is_empty());
        assert_eq!(page.snapshot.repositories.len(), 1);
    });
    drop(page);

    let cx = TestAppContext::single();
    let reopened = cx.update(|cx| build_view(Ok(store), Some(selection_file), cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let page = reopened.read(cx);
        assert_eq!(
            page.snapshot.checkouts.exchange_checkout(&page.snapshot.selection),
            Some(checkout.as_path())
        );
        assert_eq!(page.filter, Filter::Repository(scope_key(&repo.scope())));
        assert!(shown(page).is_empty());
    });
}

pub(super) fn scope_key(scope: &Scope) -> String {
    match scope {
        Scope::Repository(key) => key.clone(),
        _ => unreachable!("a repository scope"),
    }
}

#[gpui_kit::test]
fn the_list_shows_every_scope_and_filters_by_pill(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("fixture directory");
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).expect("enable shared memory");
    let a = Scope::Repository("remote:github.com/o/a".into());
    let b = Scope::Repository("remote:example.com/o/b".into());
    store.remember(Scope::Personal, Source::Person, "Mine").expect("save");
    let in_a = store.remember(a.clone(), Source::Person, "In A").expect("save");
    store.remember(b.clone(), Source::Person, "In B").expect("save");

    let page = cx.update(|cx| build_view(Ok(store.clone()), None, cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let page = page.read(cx);
        assert_eq!(shown(page), ["In B", "In A", "Mine"]);
        let titles: Vec<_> = page
            .snapshot
            .repositories
            .iter()
            .map(|pill| pill.title.as_str())
            .collect();
        assert_eq!(titles, ["example.com/o/b", "o/a"]);
        assert!(page.snapshot.entries[1].detail.starts_with("o/a · You · "));
        assert_eq!(
            page.snapshot.counts.forget_question(),
            "Forget 2 notes in 2 repositories and 1 shared note?"
        );
    });
    page.update(cx, |page, cx| page.set_filter(Filter::AllProjects, cx));
    cx.read(|cx| assert_eq!(shown(page.read(cx)), ["Mine"]));
    page.update(cx, |page, cx| page.set_filter(Filter::Repository(scope_key(&a)), cx));
    cx.read(|cx| assert_eq!(shown(page.read(cx)), ["In A"]));

    // Forget works for a note in a repository no folder was chosen for.
    page.update(cx, |page, cx| page.forget(in_a.id, cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let page = page.read(cx);
        // The repository has no notes left, so the list falls back to All.
        assert_eq!(page.filter, Filter::All);
        assert_eq!(shown(page), ["In B", "Mine"]);
    });
    assert_eq!(store.all_entries().expect("read").entries.len(), 2);
}

#[gpui_kit::test]
fn a_deleted_chosen_folder_does_not_stop_the_page(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("fixture directory");
    let checkout = git_checkout(temp.path(), "checkout");
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).expect("enable shared memory");
    let note = store.remember(Scope::Personal, Source::Person, "Mine").expect("save");
    let page = cx.update(|cx| build_view(Ok(store.clone()), None, cx));
    cx.run_until_parked();
    page.update(cx, |page, cx| page.select_repository(checkout.clone(), cx));
    cx.run_until_parked();
    std::fs::remove_dir_all(&checkout).expect("delete the folder");

    page.update(cx, |page, cx| page.forget(note.id, cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let page = page.read(cx);
        assert_eq!(page.error, None);
        assert_eq!(page.notice.as_deref(), Some("Forgot the note."));
        assert!(
            page.snapshot
                .checkouts
                .exchange_checkout(&page.snapshot.selection)
                .is_none()
        );
    });
}

#[gpui_kit::test]
fn forget_all_asks_with_counts_read_when_it_opens(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("fixture directory");
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).expect("enable shared memory");
    store.remember(Scope::Personal, Source::Person, "Mine").expect("save");
    let page = cx.update(|cx| build_view(Ok(store.clone()), None, cx));
    cx.run_until_parked();
    // An agent saves a note after the page last read the list.
    store
        .remember(Scope::Repository("remote:github.com/o/r".into()), Source::Person, "New")
        .expect("save");
    page.update(cx, |page, cx| page.ask_forget_all(cx));
    cx.run_until_parked();
    cx.read(|cx| {
        let page = page.read(cx);
        assert!(page.confirming_forget == Some(super::ForgetConfirmation::All));
        assert_eq!(
            page.snapshot.counts.forget_question(),
            "Forget 1 note in 1 repository and 1 shared note?"
        );
    });
}

struct SettingsFixture(Entity<SharedMemory>);

impl Render for SettingsFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

#[gpui_kit::test]
fn clicking_off_in_settings_saves_once_and_updates_the_choice(cx: &mut TestAppContext) {
    use futures::channel::oneshot;
    use nexus_agent_memory::Sharing;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    let temp = tempfile::tempdir().expect("fixture directory");
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).expect("enable");
    let choice = Arc::new(Mutex::new(Sharing::Repository));
    let read_choice = choice.clone();
    let read: super::ReadProjects = Arc::new(move || {
        vec![super::ProjectSharing {
            id: "p1".into(),
            name: "api".into(),
            sharing: *read_choice.lock().unwrap(),
        }]
    });
    let requests = Rc::new(RefCell::new(Vec::new()));
    let saved = requests.clone();
    let write: super::SaveProjectSharing = Rc::new(move |id, mode, _| {
        let (tx, rx) = oneshot::channel();
        saved.borrow_mut().push((id, mode, tx));
        Some(rx)
    });
    let (fixture, cx) = cx.add_window_view(|_, cx| {
        gpui_kit::init(cx);
        cx.set_global(Theme(Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark)));
        SettingsFixture(super::build_view_with(Ok(store), None, read, Some(write), cx))
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let current = cx.debug_bounds("memory-project-0-repository").expect("current choice");
    cx.simulate_click(current.center(), Modifiers::default());
    assert!(requests.borrow().is_empty());
    let off = cx.debug_bounds("memory-project-0-off").expect("Off choice");
    cx.simulate_click(off.center(), Modifiers::default());
    cx.simulate_click(current.center(), Modifiers::default());
    cx.simulate_click(off.center(), Modifiers::default());
    assert_eq!(requests.borrow().len(), 1);
    let (id, mode, reply) = requests.borrow_mut().pop().expect("request");
    assert_eq!((id.as_str(), mode), ("p1", Sharing::Off));
    *choice.lock().unwrap() = Sharing::Off;
    reply.send(Ok(mode)).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let page = fixture.read(cx).0.read(cx);
        assert!(!page.busy);
        assert_eq!(page.snapshot.projects[0].sharing, Sharing::Off);
    });
}

#[gpui_kit::test]
fn change_lists_clones_and_closes_on_escape_outside_click_or_selection(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let first = git_checkout(temp.path(), "first");
    let second = git_checkout(temp.path(), "second");
    let third = git_checkout(temp.path(), "third");
    for checkout in [&first, &second, &third] {
        git(
            checkout,
            &["remote", "add", "origin", "https://github.com/o/repository.git"],
        );
    }
    git(&first, &["commit", "-q", "--allow-empty", "-m", "init"]);
    let worktree = temp.path().join("linked");
    git(&first, &["worktree", "add", "--detach", worktree.to_str().unwrap()]);
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).unwrap();
    let (fixture, cx) = cx.add_window_view(|_, cx| {
        gpui_kit::init(cx);
        cx.set_global(Theme(Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark)));
        SettingsFixture(build_view(Ok(store), None, cx))
    });
    cx.run_until_parked();
    let page = fixture.read_with(cx, |fixture, _| fixture.0.clone());
    page.update_in(cx, |page, _, cx| page.select_repository(worktree, cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let choose = cx.debug_bounds("memory-repository").expect("Choose folder");
    assert!(cx.debug_bounds("memory-change-checkout").is_none());

    cx.simulate_click(choose.center(), Modifiers::default());
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        Some(vec![second.clone()])
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let change = cx.debug_bounds("memory-change-checkout").expect("Change");
    cx.simulate_click(change.center(), Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("memory-checkout-0").is_some());
    assert!(cx.debug_bounds("memory-checkout-1").is_some());
    assert!(cx.debug_bounds("memory-checkout-2").is_none());
    assert!(cx.debug_bounds("memory-checkout-folder").is_some());
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("memory-checkout-menu").is_none());

    cx.simulate_click(change.center(), Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("memory-checkout-menu").is_some());
    let title = cx.debug_bounds("shared-memory-switch").expect("page switch");
    cx.simulate_click(point(title.left() - px(40.), title.center().y), Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("memory-checkout-menu").is_none());

    cx.simulate_click(change.center(), Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let option = cx.debug_bounds("memory-checkout-0").expect("first clone");
    cx.simulate_click(option.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("memory-checkout-menu").is_none());
    page.read_with(cx, |page, _| {
        assert_eq!(
            page.snapshot.checkouts.exchange_checkout(&page.snapshot.selection),
            Some(first.as_path())
        );
    });

    let change = cx.debug_bounds("memory-change-checkout").expect("Change");
    cx.simulate_click(change.center(), Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let folder = cx
        .debug_bounds("memory-checkout-folder")
        .expect("Choose folder in menu");
    cx.simulate_click(folder.center(), Modifiers::default());
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| Some(vec![third.clone()]));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("memory-checkout-menu").is_none());
    page.read_with(cx, |page, _| {
        assert_eq!(
            page.snapshot.checkouts.exchange_checkout(&page.snapshot.selection),
            Some(third.as_path())
        );
    });

    for id in ["memory-filter-personal", "memory-filter-all"] {
        let pill = cx.debug_bounds(id).expect("shared notes filter");
        cx.simulate_click(pill.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("memory-exchange-scope").is_some());
        assert!(cx.debug_bounds("memory-change-checkout").is_none());
    }

    let repository = cx.debug_bounds("memory-filter-0").expect("repository filter");
    cx.simulate_click(repository.center(), Modifiers::default());
    cx.run_until_parked();
    page.read_with(cx, |page, _| {
        assert_eq!(
            page.snapshot.checkouts.exchange_checkout(&page.snapshot.selection),
            Some(third.as_path())
        );
    });
}

#[gpui_kit::test]
fn entries_scroll_and_forget_all_requires_confirmation(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("fixture directory");
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).expect("enable shared memory");
    for i in 0..24 {
        store
            .remember(Scope::Personal, Source::Person, &format!("Note {i}"))
            .expect("save note");
    }
    let (fixture, cx) = cx.add_window_view(|_, cx| {
        gpui_kit::init(cx);
        cx.set_global(Theme(Palette::for_choice(ThemeChoice::Dark, WindowAppearance::Dark)));
        SettingsFixture(build_view(Ok(store.clone()), None, cx))
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let track = cx.debug_bounds("memory-entries-scrollbar").expect("visible scrollbar");
    cx.simulate_click(
        point(
            track.origin.x + track.size.width - px(3.),
            track.origin.y + track.size.height * 0.75,
        ),
        Modifiers::default(),
    );
    cx.update(|_, cx| {
        let page = fixture.read(cx).0.read(cx);
        assert!(page.entries_scroll.0.borrow().base_handle.offset().y < px(0.));
    });

    let button = cx.debug_bounds("memory-forget-all").expect("bulk forget button");
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(store.entries(None).expect("notes before confirmation").len(), 24);

    let confirm = cx
        .debug_bounds("memory-confirm-forget-all")
        .expect("confirmation button");
    cx.simulate_click(confirm.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(store.entries(None).expect("notes after confirmation").is_empty());

    cx.update(|window, cx| window.draw(cx).clear(cx));
    let switch = cx.debug_bounds("shared-memory-switch").expect("shared memory switch");
    cx.simulate_click(switch.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(!store.enabled().expect("read switch after a single click"));
    cx.update(|_, cx| assert!(!fixture.read(cx).0.read(cx).confirming_off));
}

#[gpui_kit::test]
fn stored_notes_in_another_repository_still_prompt_for_export(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().expect("fixture directory");
    let store = Store::new(temp.path().join("memory"));
    store.set_enabled(true).expect("enable shared memory");
    store
        .remember(
            Scope::Repository("another-repo".into()),
            Source::Person,
            "Note in another repository",
        )
        .expect("store note");

    let page = cx.update(|cx| build_view(Ok(store.clone()), None, cx));
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(page.read(cx).snapshot.entries.len(), 1));
    page.update(cx, |page, cx| page.toggle(cx));
    cx.run_until_parked();
    assert!(store.enabled().expect("read switch"));
    cx.read(|cx| assert!(page.read(cx).confirming_off));
}
