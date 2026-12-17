//! A region of the workspace drawn as its own view, so GPUI can keep its last layout and paint (`cached`) while
//! something else in the window changes. A page's frames arrive up to 60 times a second; without this, each one
//! would lay out and paint the sidebar and the chat again. A pane draws again when the workspace changes
//! (`cx.notify` on it), or when something inside the pane does (an input, an animation, a hover).
//!
//! GPUI draws again every view on the path from a changed view up to the window, so the composer's caret blink
//! (its text box is a view) draws the main area again. And a cached view that draws again draws every cached view
//! inside it again too. So on the chat and a Code session, the main area is not cached, and their transcripts are views
//! of their own inside it, beside the composer rather than around it: a blink keeps the transcript's layout and paint,
//! and draws again only the composer and the thin column around it.

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use crate::palette::Palette;

#[derive(Clone, Copy)]
pub(super) enum Region {
    /// Only counts the sidebar's draws in tests: it is a view of its own (`sidebar.rs`).
    #[cfg_attr(not(test), allow(dead_code))]
    Sidebar,
    /// Only counts the composer's draws in tests: it is a view of its own (`composer.rs`).
    #[cfg_attr(not(test), allow(dead_code))]
    Composer,
    Center,
    /// The chat's transcript, under its composer: a view of its own (`transcript/view.rs`).
    ChatTranscript,
    /// A Code session's transcript, above its composer (`code_view.rs`).
    CodeTranscript,
    /// Only counts the session title's draws in tests: it is a view of its own (`title_bar.rs`).
    #[cfg_attr(not(test), allow(dead_code))]
    TitleBar,
    /// Only counts a settled chat message's draws in tests: it is a view of its own (`transcript/settled_row.rs`).
    #[cfg_attr(not(test), allow(dead_code))]
    SettledRow,
}

/// The chat's transcript, inside the main area: a view of its own (`transcript/view.rs`), as a Code session's is
/// (`code_view/transcript_view.rs`).
pub(super) struct Transcripts {
    chat: Entity<super::transcript::ChatTranscript>,
}

impl Transcripts {
    /// The transcripts draw again when the workspace changes, and when the main area is told to draw again on its own
    /// (`cx.notify` on `center`), as for a streamed answer.
    pub(super) fn new(
        workspace: &Entity<Workspace>,
        center: &Entity<Pane>,
        entries: &Entity<super::open_chat::ChatEntries>,
        cx: &mut App,
    ) -> Transcripts {
        Transcripts {
            chat: cx.new(|cx| super::transcript::ChatTranscript::new(workspace, center, entries, cx)),
        }
    }
}

#[cfg(test)]
impl Transcripts {
    /// The chat's transcript follows a streaming answer's text view.
    pub(super) fn chat_follows_answer(&self, cx: &App) -> bool {
        self.chat.read(cx).follows_answer()
    }

    /// How many settled messages the chat's transcript draws through a cached view (`transcript/settled_row.rs`).
    pub(super) fn chat_settled_rows(&self, cx: &App) -> usize {
        self.chat.read(cx).settled_rows()
    }
}

impl Workspace {
    /// A transcript's pane, cached, where the transcript's area was: the room the column leaves it (`flex_1`, and no
    /// less than nothing).
    pub(super) fn render_transcript_pane(&self, region: Region) -> AnyElement {
        let pane = match region {
            Region::ChatTranscript => &self.transcripts.chat,
            Region::CodeTranscript => return self.render_code_transcript(),
            Region::Sidebar | Region::Composer | Region::Center | Region::TitleBar | Region::SettledRow => {
                unreachable!("not a transcript")
            }
        };
        pane.clone().cached(transcript_style()).into_any_element()
    }
}

/// A transcript's cached view takes the room the column leaves it (`flex_1`, and no less than nothing).
pub(super) fn transcript_style() -> StyleRefinement {
    let mut style = StyleRefinement::default();
    style.flex_grow = Some(1.);
    style.flex_shrink = Some(1.);
    style.flex_basis = Some(relative(0.).into());
    style.size.width = Some(relative(1.).into());
    style.min_size.height = Some(px(0.).into());
    style
}

/// How many times each pane drew on this thread, for tests that guard what a change draws again.
#[cfg(test)]
pub(super) mod drawn {
    use std::cell::RefCell;

    thread_local! {
        static DRAWN: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }

    pub(in crate::workspace) fn record(region: super::Region) {
        DRAWN.with(|drawn| {
            let mut drawn = drawn.borrow_mut();
            let ix = region as usize;
            if drawn.len() <= ix {
                drawn.resize(ix + 1, 0);
            }
            drawn[ix] += 1;
        });
    }

    /// How many times the pane of `region` drew so far.
    pub(in crate::workspace) fn count(region: super::Region) -> usize {
        DRAWN.with(|drawn| drawn.borrow().get(region as usize).copied().unwrap_or(0))
    }
}

impl Workspace {
    /// Draw the main area again, and not the sidebar: for a delta the open chat's entries did not take. A
    /// `cx.notify` on the Workspace draws both panes again (each pane observes it), up to 20 times a second while an
    /// answer streams. The Workspace itself still draws, since GPUI draws every view above a changed one. A window
    /// with no panes (the panel) draws as before.
    pub(super) fn notify_main(&self, cx: &mut Context<Self>) {
        match &self.panes {
            Some(center) => center.update(cx, |_, cx| cx.notify()),
            None => cx.notify(),
        }
    }
}

pub(super) struct Pane {
    workspace: WeakEntity<Workspace>,
    region: Region,
    _workspace_changed: Subscription,
}

impl Pane {
    pub(super) fn new(workspace: &Entity<Workspace>, region: Region, cx: &mut Context<Self>) -> Pane {
        Pane {
            workspace: workspace.downgrade(),
            region,
            _workspace_changed: cx.observe(workspace, |_, _, cx| cx.notify()),
        }
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(workspace) = self.workspace.upgrade() else {
            return div().into_any_element();
        };
        let region = self.region;
        #[cfg(test)]
        drawn::record(region);
        workspace.update(cx, |workspace, cx| {
            let palette = Palette::for_choice(workspace.theme, window.appearance());
            match region {
                // The sidebar is a view of its own (`sidebar.rs`).
                Region::Sidebar | Region::Composer | Region::TitleBar | Region::SettledRow => div().into_any_element(),
                // A row the size of the pane, so a view that grows with `flex_1` fills it.
                Region::Center => {
                    let _timed = crate::measure::renders::main();
                    workspace.prepare_cards();
                    let center = workspace.render_center(palette, window, cx);
                    workspace.finish_cards(window, cx);
                    div().flex().size_full().child(center).into_any_element()
                }
                // Views of their own (`transcript/view.rs`, `code_view/transcript_view.rs`): no pane draws them.
                Region::ChatTranscript | Region::CodeTranscript => unreachable!("a transcript is not a pane"),
            }
        })
    }
}

/// After the list: the list may start following its end again as it lays out, after the transcript chose whether
/// to show its jump to the latest. Before it was a pane, the next caret blink drew it again; now it asks for the
/// next frame itself when that changed.
pub(super) fn redraw_when_followed(list: &ListState) -> impl IntoElement {
    let drawn = list.is_following_tail();
    let list = list.clone();
    canvas(
        move |_, window, _| {
            if list.is_following_tail() != drawn {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}
