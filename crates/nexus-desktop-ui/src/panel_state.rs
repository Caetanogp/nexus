//! The model panel's state machine, shared by every view that picks a model: New session, an open session's chip
//! (on this computer or in the cloud), the chat, the side chat's model menu, and the bots. Design: page
//! `pag_Lk8SwuNMoxGn`.
//!
//! The panel keeps three things apart:
//! - **In use**: the model that runs, or that the new session or bot will run. The host owns it; the list checks it.
//! - **Shown**: the row the right pane shows, the panel's cursor. Only a click, the arrow keys and the search move it.
//! - **Hover**: a lighter fill under the pointer, and nothing else. Hovering never moves Shown, so the pointer can
//!   cross other rows on its way to the pane.
//!
//! [`step`] is the whole machine: it takes the cursor, an event and what the list holds, and gives the new cursor and
//! what the host has to do. It draws nothing and owns no row, so each host only says what using a row means for it.

/// What a place in the panel's list is, as far as the machine cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A model that can be used here.
    Model,
    /// An agent that can't run here (`missing_agents.rs`): the pane says why, and Enter runs its fix.
    CantRun,
    /// The calm panel's "More models".
    More,
}

/// What the list holds now: each cursor place's kind, and the place of the row in use, when it is listed.
#[derive(Clone, Copy, Debug)]
pub struct PanelView<'a> {
    pub places: &'a [Place],
    pub in_use: Option<usize>,
}

impl PanelView<'_> {
    fn place(&self, ix: usize) -> Option<Place> {
        self.places.get(ix).copied()
    }
}

/// What happened in the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelEvent {
    /// The panel opened.
    Opened,
    /// A click on the place at `ix`.
    Click(usize),
    /// A double click on the place at `ix`.
    DoubleClick(usize),
    /// Up or Down.
    Step {
        down: bool,
    },
    Enter,
    Escape,
    /// The search changed and the list holds its matches now.
    Searched,
    /// The "Use" button in the pane of the shown row.
    UseShown,
}

/// What the host does after a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelEffect {
    /// Use the model at this place, and keep the panel open on it.
    Use(usize),
    /// Use the model at this place, then close the panel.
    UseAndClose(usize),
    /// Run the fix of the agent that can't run here, at this place.
    Fix(usize),
    /// List every model ("More models").
    Browse,
    /// Close the panel, keeping what is in use.
    Close,
}

/// Where the panel is, read from its cursor and its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelMode {
    /// The pane shows the row in use, and its controls change it.
    InUse,
    /// The pane shows another model, with a "Use" button. A control on it uses it first.
    Preview,
    /// The pane shows an agent that can't run here.
    CantRun,
    /// The cursor is on "More models", or the list is empty.
    Other,
}

/// The panel's mode for `cursor`.
pub fn mode(cursor: usize, view: PanelView<'_>) -> PanelMode {
    match view.place(cursor) {
        Some(Place::Model) if view.in_use == Some(cursor) => PanelMode::InUse,
        Some(Place::Model) => PanelMode::Preview,
        Some(Place::CantRun) => PanelMode::CantRun,
        Some(Place::More) | None => PanelMode::Other,
    }
}

/// One step of the machine: the cursor after `event`, and what the host does.
pub fn step(cursor: usize, event: PanelEvent, view: PanelView<'_>) -> (usize, Option<PanelEffect>) {
    let home = view.in_use.unwrap_or(0);
    match event {
        // The pane opens on the model in use, ready to change it.
        PanelEvent::Opened | PanelEvent::Searched => (home, None),
        PanelEvent::Click(ix) => match view.place(ix) {
            // A click uses the model and keeps the panel open on its settings.
            Some(Place::Model) => (ix, (view.in_use != Some(ix)).then_some(PanelEffect::Use(ix))),
            Some(Place::CantRun) => (ix, None),
            Some(Place::More) => (cursor, Some(PanelEffect::Browse)),
            None => (cursor, None),
        },
        PanelEvent::DoubleClick(ix) => match view.place(ix) {
            Some(Place::Model) => (ix, Some(use_and_close(ix, view))),
            _ => step(cursor, PanelEvent::Click(ix), view),
        },
        PanelEvent::Step { down } => {
            let count = view.places.len();
            let next = match count {
                0 => 0,
                _ if down => (cursor + 1) % count,
                _ => (cursor + count - 1) % count,
            };
            (next, None)
        }
        PanelEvent::Enter => match view.place(cursor) {
            Some(Place::Model) => (cursor, Some(use_and_close(cursor, view))),
            Some(Place::CantRun) => (cursor, Some(PanelEffect::Fix(cursor))),
            Some(Place::More) => (cursor, Some(PanelEffect::Browse)),
            // A search that matches nothing: Enter waits for the next letter.
            None => (cursor, None),
        },
        // The first Esc goes back to the model in use; Esc on it closes.
        PanelEvent::Escape => match view.in_use {
            Some(in_use) if in_use != cursor => (in_use, None),
            _ => (cursor, Some(PanelEffect::Close)),
        },
        PanelEvent::UseShown => match view.place(cursor) {
            Some(Place::Model) if view.in_use != Some(cursor) => (cursor, Some(PanelEffect::Use(cursor))),
            _ => (cursor, None),
        },
    }
}

/// Enter or a double click on a model: use it and close, or only close when it is the one in use.
fn use_and_close(ix: usize, view: PanelView<'_>) -> PanelEffect {
    if view.in_use == Some(ix) {
        PanelEffect::Close
    } else {
        PanelEffect::UseAndClose(ix)
    }
}

/// A click on the place at `ix`: a second click in a row is a double click.
pub fn row_click(ix: usize, event: &gpui_kit::ClickEvent) -> PanelEvent {
    if event.click_count() >= 2 {
        PanelEvent::DoubleClick(ix)
    } else {
        PanelEvent::Click(ix)
    }
}

#[cfg(test)]
#[path = "panel_state_tests.rs"]
mod tests;
