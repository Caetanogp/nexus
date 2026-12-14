//! What a selected passage of a finished answer keeps while its toolbar (Ask on the side, Reply, reply by voice)
//! shows. The selection rules are the Nexus app's (`cite-selection.tsx`); the app's `cite_selection.rs` follows the
//! window's selection into it and draws the toolbar.

use gpui_kit::*;
use nexus_desktop_ui::bounds::BoundsCell;

/// The toolbar sits over the line the selection ended on: its bottom this far above the anchor, which is 6px under
/// the release.
pub const TOOLBAR_LIFT: f32 = 24.;
/// About the toolbar's width, so it stays inside the transcript.
pub const TOOLBAR_WIDTH: f32 = 248.;

/// A selection inside one answer's text view.
#[derive(Clone, PartialEq)]
pub struct Selection {
    pub source: EntityId,
    pub text: String,
}

pub struct CiteState {
    pub selected: Option<Selection>,
    pub dismissed: Option<Selection>,
    pub observers: std::collections::HashMap<EntityId, Subscription>,
    pub button: BoundsCell,
    pub focus: FocusHandle,
    pub pointer: Point<Pixels>,
    pub anchor_source: Option<EntityId>,
    pub anchor_offset: Option<Pixels>,
    pub anchor_pending: bool,
    pub pressed: bool,
    /// Keep the captured quote while the window selection clears on a toolbar press.
    pub button_pressed: bool,
    pub scroll_generation: u64,
    pub scrolling: bool,
    /// The window's size as this view last saw it: a resize closes the toolbar (the app's `cite_window_changed`).
    pub window_size: Size<Pixels>,
}

impl CiteState {
    pub fn new(focus: FocusHandle, window_size: Size<Pixels>) -> Self {
        Self {
            selected: None,
            dismissed: None,
            observers: std::collections::HashMap::new(),
            button: Default::default(),
            focus,
            pointer: point(px(0.), px(0.)),
            anchor_source: None,
            anchor_offset: None,
            anchor_pending: false,
            pressed: false,
            button_pressed: false,
            scroll_generation: 0,
            scrolling: false,
            window_size,
        }
    }
}
