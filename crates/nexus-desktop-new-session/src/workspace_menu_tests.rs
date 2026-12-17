// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{WorkspacePick, render_workspace_menu};
use crate::form::CodeForm;
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;

#[test]
fn a_review_wins_over_a_worktree() {
    let mut form = CodeForm {
        worktree: false,
        ..CodeForm::default()
    };
    assert_eq!(WorkspacePick::of(&form), WorkspacePick::ProjectFolder);
    form.worktree = true;
    assert_eq!(WorkspacePick::of(&form), WorkspacePick::Worktree);
    form.review.on = true;
    assert_eq!(WorkspacePick::of(&form), WorkspacePick::Review);
}

#[test]
fn the_review_row_names_the_hosts_request() {
    assert_eq!(
        WorkspacePick::Review.label("merge request").as_ref(),
        "Review a merge request"
    );
}

fn menu(host: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    let list = host
        .form
        .worktree
        .then(|| div().debug_selector(|| "branches".into()).h(px(10.)).into_any_element());
    let picks = (WorkspacePick::of(&host.form), WorkspacePick::ALL.to_vec());
    render_workspace_menu(host, picks, "pull request", list, FakeHost::palette(), cx)
}

#[gpui_kit::test]
fn each_row_asks_the_host_and_the_open_pick_shows_its_list(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| {
        let mut host = FakeHost::showing(menu);
        host.form.worktree = false;
        host
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("branches").is_none(), "no list for the project folder");
    for pick in WorkspacePick::ALL {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let row = cx.debug_bounds(pick.id()).expect("the row is drawn").center();
        cx.simulate_click(row, Modifiers::none());
        view.read_with(cx, |host, _| assert_eq!(host.workspace_picks.last(), Some(&pick)));
    }

    view.update(cx, |host, _| host.form.worktree = true);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("branches").is_some(), "a worktree lists its branches");
}
