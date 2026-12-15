//! The page's frame: head, tabs and counts, empty states, the ✕, and sampling that stops with the page.

use std::rc::Rc;

use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use nexus_desktop_ui::palette::{Palette, Theme, ThemeChoice};

use crate::disk_scan::DiskScan;
use crate::page::{ResourcesPage, Tab};
use crate::sampling::Sampling;
use crate::test_host::{FakeHost, session};

pub fn open(host: Rc<FakeHost>, tab: Tab, cx: &mut TestAppContext) -> (Entity<ResourcesPage>, VisualTestContext) {
    cx.update(|cx| {
        // The find field is the kit's input, which reads the kit's theme.
        gpui_kit::init(cx);
        cx.set_global(Theme(Palette::for_choice(
            ThemeChoice::Dark,
            gpui_kit::WindowAppearance::Dark,
        )))
    });
    let window = cx.add_window(|_, cx| {
        let sampling = cx.new(|_| Sampling::idle());
        let disk = cx.new(|_| DiskScan::new());
        ResourcesPage::with(host, tab, sampling, disk, cx)
    });
    let page = window.root(cx).expect("the page");
    let visual = VisualTestContext::from_window(*window, cx);
    visual.run_until_parked();
    (page, visual)
}

#[gpui_kit::test]
fn the_head_counts_sessions_that_hold_something(cx: &mut TestAppContext) {
    let host = FakeHost::with(vec![
        session("a", true, true, true),
        session("b", false, false, true),
        // Nothing runs and no worktree: not listed.
        session("c", false, false, false),
    ]);
    let (page, mut cx) = open(host, Tab::Sessions, cx);
    page.read_with(&cx, |page, _| assert_eq!(page.session_count(), 2));
    assert!(cx.debug_bounds("resources-tab-sessions").is_some());
    assert!(cx.debug_bounds("resources-tab-disk").is_some());
    assert!(cx.debug_bounds("resources-sessions-footer").is_some());
}

#[gpui_kit::test]
fn an_empty_computer_says_so_on_each_tab(cx: &mut TestAppContext) {
    let host = FakeHost::with(Vec::new());
    let (page, mut cx) = open(host, Tab::Sessions, cx);
    assert!(
        cx.debug_bounds("resources-empty-No sessions hold anything here")
            .is_some()
    );
    page.update(&mut cx, |page, cx| page.open_tab(Tab::Disk, cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("resources-empty-No worktrees on this computer")
            .is_some()
    );
}

#[gpui_kit::test]
fn the_close_button_leaves_through_the_host(cx: &mut TestAppContext) {
    let host = FakeHost::with(Vec::new());
    let (_page, mut cx) = open(host.clone(), Tab::Sessions, cx);
    let close = cx.debug_bounds("resources-close").expect("the ✕");
    cx.simulate_click(close.center(), gpui_kit::Modifiers::none());
    assert_eq!(host.asked(), vec!["close".to_string()]);
}

#[gpui_kit::test]
fn subsessions_tell_the_sampler_their_parent(cx: &mut TestAppContext) {
    let mut child = session("a1", true, true, false);
    child.parent = Some("a".into());
    let host = FakeHost::with(vec![session("a", true, true, true), child]);
    let (page, cx) = open(host, Tab::Sessions, cx);
    page.read_with(&cx, |page, cx| {
        let parents = page.sampling.read(cx).parents().clone();
        assert_eq!(parents.get("a1").map(String::as_str), Some("a"));
    });
}

/// The window's host reads its `Workspace`, and the `Workspace` builds the page in its own update: the page's first
/// reads must wait, or the app panics ("cannot read Workspace while it is already being updated") on opening it.
#[gpui_kit::test]
fn a_host_mid_update_is_read_only_once_it_is_done(cx: &mut TestAppContext) {
    use std::collections::HashMap;

    use gpui_kit::{App, Window};
    use nexus_workbench::cleanup::Listed;
    use nexus_workbench::idle_hold::Hold;

    use crate::disk_scan::Roots;
    use crate::host::{Reply, ResourcesHost, SessionRow};

    struct Owner(Rc<FakeHost>);

    /// A host that, like the window's, reads the entity that opens the page.
    struct Behind(Entity<Owner>);

    impl ResourcesHost for Behind {
        fn sessions(&self, cx: &App) -> Vec<SessionRow> {
            self.0.read(cx).0.sessions(cx)
        }
        fn sessions_loaded(&self, cx: &App) -> bool {
            self.0.read(cx).0.sessions_loaded(cx)
        }
        fn observe_sessions(&self, _: &mut gpui_kit::Context<ResourcesPage>) -> gpui_kit::Subscription {
            gpui_kit::Subscription::new(|| {})
        }
        fn roots(&self, cx: &App) -> Roots {
            self.0.read(cx).0.roots(cx)
        }
        fn worktrees(&self, cx: &App) -> Reply<Vec<Listed>> {
            self.0.read(cx).0.worktrees(cx)
        }
        fn idle_holds(&self, cx: &App) -> Reply<HashMap<String, Hold>> {
            self.0.read(cx).0.idle_holds(cx)
        }
        fn stop(&self, _: &str, _: &mut App) {}
        fn archive(&self, _: &str, _: &mut Window, _: &mut App) {}
        fn remove_worktree(&self, listed: Listed, cx: &mut App) -> Reply<()> {
            self.0.read(cx).0.clone().remove_worktree(listed, cx)
        }
        fn clear_output(&self, path: String, cx: &mut App) -> Reply<u64> {
            self.0.read(cx).0.clone().clear_output(path, cx)
        }
        fn stop_process(&self, id: String, pid: u32, cx: &mut App) -> Reply<()> {
            self.0.read(cx).0.clone().stop_process(id, pid, cx)
        }
        fn open_session(&self, _: &str, _: &mut Window, _: &mut App) {}
        fn show_in_files(&self, _: &str, _: &mut App) {}
        fn open_worktree_settings(&self, _: &mut Window, _: &mut App) {}
        fn close(&self, _: &mut Window, _: &mut App) {}
    }

    let fake = FakeHost::with(vec![session("a", true, true, true)]);
    let owner = cx.new(|_| Owner(fake));
    let page = owner.update(cx, |_, cx| {
        let host = Rc::new(Behind(cx.entity()));
        let sampling = cx.new(|_| Sampling::idle());
        let disk = cx.new(|_| DiskScan::new());
        cx.new(|cx| ResourcesPage::with(host, Tab::Sessions, sampling, disk, cx))
    });
    cx.run_until_parked();
    page.read_with(cx, |page, _| assert_eq!(page.session_count(), 1));
}
