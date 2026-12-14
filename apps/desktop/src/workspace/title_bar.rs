//! The session's title in the window head: the open Code session's top bar, the chat's title and Share, the
//! Assistant's title, or "Team sessions". It is a view of its own, drawn cached (`Workspace::render_title_bar`), so a
//! frame where only the composer changed (a typed key, a caret blink) keeps its layout and paint.
//!
//! A cached view draws again only when it is told to. What it shows reaches it in one of these ways:
//! - The Workspace's own state (the view, the sessions and projects, the chat's title, the rename form, the menus and
//!   panels, the theme and the system's light or dark): this view observes the Workspace.
//! - A Code session's transcript read (the turn's cost, the cache clock, the project commands): the read notifies only
//!   the transcript, so it also calls `Workspace::notify_title`.
//! - The Assistant's thread page (its title, whether it can switch or start over): the Workspace's observer of that
//!   page calls `notify_title`.
//! - Views drawn inside it (the rename field, the git panel's and the pull request form's fields) and its own
//!   animations draw it again through GPUI, as their parent.
//! - A window refresh (focus, size, Transparency) draws every view again.
//!
//! The controls inside it stay the Workspace's: each belongs to its own feature (the chat menu, the session menu, the
//! meter, the git panel), and the window answers them as before.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use crate::palette::Palette;

pub(super) struct TitleBar {
    workspace: WeakEntity<Workspace>,
    /// Any change to the Workspace may change the title.
    _workspace_changed: Subscription,
    /// Whether the last frame drew in the dark palette, for the tests.
    #[cfg(test)]
    pub(super) drawn_dark: Option<bool>,
}

impl TitleBar {
    pub(super) fn new(workspace: &Entity<Workspace>, cx: &mut Context<Self>) -> TitleBar {
        TitleBar {
            workspace: workspace.downgrade(),
            _workspace_changed: cx.observe(workspace, |_, _, cx| cx.notify()),
            #[cfg(test)]
            drawn_dark: None,
        }
    }

    /// Where the title sat in the bar: the room the head and the Workbench leave it (`flex_1`, and no less than
    /// nothing). The view's size never follows its content, so it can be cached.
    pub(super) fn style() -> StyleRefinement {
        let mut style = StyleRefinement {
            flex_grow: Some(1.),
            flex_shrink: Some(1.),
            flex_basis: Some(relative(0.).into()),
            ..Default::default()
        };
        style.min_size.width = Some(px(0.).into());
        style.size.height = Some(relative(1.).into());
        style
    }
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        super::pane::drawn::record(super::pane::Region::TitleBar);
        let Some(workspace) = self.workspace.upgrade() else {
            return div().into_any_element();
        };
        let palette = workspace.update(cx, |workspace, _| {
            Palette::for_choice(workspace.theme, window.appearance())
        });
        #[cfg(test)]
        {
            self.drawn_dark = Some(palette.dark);
        }
        workspace.update(cx, |workspace, cx| {
            h_flex()
                .size_full()
                .overflow_hidden()
                .child(workspace.render_session_title(palette, cx))
                .into_any_element()
        })
    }
}

#[cfg(test)]
#[path = "title_bar_tests.rs"]
mod tests;
