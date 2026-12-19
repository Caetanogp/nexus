//! The workspace chip's menu: where the session works. The project's own checkout, a new worktree (the menu then lists
//! the branches to start from), or someone's pull request in the reviews folder (the menu then lists the requests).
//! A click asks the window to [`NewSessionHost::pick_workspace`].

use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::menu::menu_row;
use nexus_desktop_ui::palette::Palette;

use crate::form::CodeForm;
use crate::host::NewSessionHost;

/// What a row of the workspace menu picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspacePick {
    /// The project's own checkout.
    ProjectFolder,
    /// A branch and folder of its own.
    Worktree,
    /// A pull request, checked out in the reviews folder.
    Review,
}

impl WorkspacePick {
    /// The rows, in order.
    pub const ALL: [WorkspacePick; 3] = [Self::ProjectFolder, Self::Worktree, Self::Review];

    /// The pick the form has now: a review wins over a worktree.
    pub fn of(form: &CodeForm) -> Self {
        if form.review.on {
            Self::Review
        } else if form.worktree {
            Self::Worktree
        } else {
            Self::ProjectFolder
        }
    }

    /// The row's debug and element id.
    pub fn id(self) -> &'static str {
        match self {
            Self::ProjectFolder => "launch-workspace-false",
            Self::Worktree => "launch-workspace-true",
            Self::Review => "launch-workspace-review",
        }
    }

    /// The row's label; `request` is what the review host calls a pull request.
    pub fn label(self, request: &str) -> SharedString {
        match self {
            Self::ProjectFolder => "Project folder".into(),
            Self::Worktree => "New worktree".into(),
            Self::Review => format!("Review a {request}").into(),
        }
    }

    /// The row's hint.
    pub fn hint(self) -> &'static str {
        match self {
            Self::ProjectFolder => "Works in the project's own checkout",
            Self::Worktree => "A separate working copy: your folder's files stay as they are",
            Self::Review => "Checked out in your reviews folder",
        }
    }
}

/// The menu, in the host's launch box. `list` is the open pick's list: the branches for a worktree, the requests for
/// a review (`base_pick.rs`, `review_pick.rs` in the app). `offered` are its rows and `picked` the checked one: on
/// another session's machine the project's own checkout is not offered.
pub fn render_workspace_menu<H: NewSessionHost>(
    host: &H,
    (picked, offered): (WorkspacePick, Vec<WorkspacePick>),
    request: &str,
    list: Option<AnyElement>,
    palette: Palette,
    cx: &mut Context<H>,
) -> AnyElement {
    let frame = host.launch_box("launch-workspace-menu", 340., palette, cx);
    let rows: Vec<_> = offered
        .into_iter()
        .map(|pick| {
            menu_row(
                pick.id(),
                pick.label(request),
                Some(pick.hint().into()),
                pick == picked,
                palette,
            )
            .debug_selector(move || pick.id().into())
            .on_click(
                cx.listener(move |this: &mut H, _: &ClickEvent, window, cx| this.pick_workspace(pick, window, cx)),
            )
        })
        .collect();
    frame.children(rows).children(list).into_any_element()
}

#[cfg(test)]
#[path = "workspace_menu_tests.rs"]
mod tests;
