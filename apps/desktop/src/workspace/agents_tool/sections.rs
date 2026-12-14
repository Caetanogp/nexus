//! The Overview's sections, one per kind of thing a session holds: its agents, the commands they left running, its
//! pull requests and its side chats. Each folds under the facts dock's head (`fact_parts::fold_head`), and the person's
//! fold is kept for the session. Until the person folds one, it opens by what it holds: see [`starts_open`].
//!
//! What needs the person (an agent's request, a pull request to fix) is not a section: it sits pinned over them
//! (`render.rs`), so a folded section never hides it.
use super::super::Workspace;
use crate::palette::Palette;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

/// A section of the Overview, in the order it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::workspace) enum Section {
    Agents,
    Commands,
    PullRequests,
    SideChats,
}

impl Section {
    /// Its head's label. Pull requests says it in the singular for one.
    pub(in crate::workspace) fn label(self, count: usize) -> &'static str {
        match self {
            Section::Agents => "Agents",
            Section::Commands => "Commands",
            Section::PullRequests if count == 1 => "Pull request",
            Section::PullRequests => "Pull requests",
            Section::SideChats => "Side chats",
        }
    }

    /// The id its head and body are keyed by.
    pub(super) fn key(self) -> &'static str {
        match self {
            Section::Agents => "agents",
            Section::Commands => "commands",
            Section::PullRequests => "pull-requests",
            Section::SideChats => "side-chats",
        }
    }
}

/// What a section holds, enough to say whether it shows and how it starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Holds {
    /// Rows it lists: commands, pull requests or side chats. The agents count the lead.
    pub count: usize,
    /// A command serves a port, or a pull request needs a fix.
    pub notable: bool,
}

/// Whether a section shows at all. Agents always does: the lead's row keeps the tab from being empty. Side chats
/// always does: its head holds the "+" that starts one. Commands and pull requests show while they have any.
pub(super) fn shows(section: Section, holds: Holds) -> bool {
    match section {
        Section::Agents | Section::SideChats => true,
        Section::Commands | Section::PullRequests => holds.count > 0,
    }
}

/// How a section starts before the person folds it: Agents open; Commands open while one serves a port; a pull request
/// open when it needs a fix; Side chats open when there are any.
pub(super) fn starts_open(section: Section, holds: Holds) -> bool {
    match section {
        Section::Agents => true,
        Section::Commands | Section::PullRequests => holds.notable,
        Section::SideChats => holds.count > 0,
    }
}

/// Whether a section is open: as the person left it, else as it starts.
pub(super) fn is_open(section: Section, holds: Holds, kept: Option<bool>) -> bool {
    kept.unwrap_or_else(|| starts_open(section, holds))
}

/// The Agents head's summary while the list has the keys: what they do, in place of the count.
pub(super) fn key_hints(commands: bool) -> &'static str {
    if commands {
        "↑ ↓ choose · ← → fold · Enter open · Space peek · S stop"
    } else {
        "↑ ↓ choose · ← → fold · Enter open · Space peek"
    }
}

/// A section: its fold head, and its body under it, which unfolds and folds on the fold's curve (`motion::reveal`). A
/// click on the head keeps the person's choice for the session. `count` picks the label's number (`Section::label`).
#[allow(clippy::too_many_arguments)]
pub(super) fn section(
    section: Section,
    count: usize,
    open: bool,
    summary: Option<AnyElement>,
    action: Option<AnyElement>,
    body: AnyElement,
    p: Palette,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let key = section.key();
    let head = super::fact_parts::fold_head(
        SharedString::from(format!("section-{key}")),
        section.label(count).into(),
        open,
        summary,
        action,
        p,
    )
    .on_click(cx.listener(move |this, _, _, cx| {
        if let Some(state) = &mut this.side.agents {
            state.sections.insert(section, !open);
        }
        cx.notify();
    }));
    v_flex()
        .id(SharedString::from(format!("section-box-{key}")))
        .w_full()
        .min_w(px(0.))
        .child(head)
        .child(crate::motion::reveal(
            SharedString::from(format!("section-body-{key}")),
            open,
            Some(div().w_full().min_w(px(0.)).pt_1().child(body).into_any_element()),
        ))
        .into_any_element()
}

#[cfg(test)]
#[path = "sections_tests.rs"]
mod tests;
