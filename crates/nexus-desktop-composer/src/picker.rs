//! The model panel's own state: its search, the row under the cursor and the list's places. The window fills and
//! reads it (`apps/desktop/src/workspace/model_menu.rs`).

use gpui_kit::*;

/// How far past the screen the model list lays its rows out, so a fast scroll shows no gap.
const OVERDRAW: f32 = 400.;
/// The height a row is taken to have until the list measures it: a row and the 1px under it. Without it an unmeasured
/// row counts as 0px, and the list cannot scroll the cursor's row into view.
const ROW_HINT: f32 = 29.;

/// The model panel's search, whether it browses every model (More models), the row under the cursor and the list's
/// places. The composer holds it (`ComposerState::picker`).
pub struct ModelPicker {
    pub search: Entity<gpui_kit::component::input::InputState>,
    pub query: String,
    pub browse: bool,
    pub cursor: usize,
    pub cursor_on_open: bool,
    /// The row whose Who pays select is open; `None` when it is closed.
    pub who_pays_open: Option<crate::LaunchRow>,
    pub visible_rows: Vec<String>,
    /// The list lays out and builds only the rows near the screen.
    pub list: ListState,
    /// The width the list last gave its unmeasured rows the hint's height for.
    hinted: std::cell::Cell<Option<Pixels>>,
}

impl ModelPicker {
    pub fn new(search: Entity<gpui_kit::component::input::InputState>) -> Self {
        ModelPicker {
            search,
            query: String::new(),
            browse: false,
            cursor: 0,
            cursor_on_open: false,
            who_pays_open: None,
            visible_rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            hinted: std::cell::Cell::new(None),
        }
    }

    /// Show the list from its first row, as a new search does.
    pub fn to_top(&self) {
        self.list.scroll_to(ListOffset::default());
    }

    /// Keep the list's places in step with the items it draws: its count, and the height its unmeasured rows are taken
    /// to have. The list drops every height hint on its first layout and whenever its width changes, so the hint is
    /// given again then. Without it an unmeasured row counts as 0px, and a row far below the screen cannot be
    /// scrolled into view.
    pub fn sync(&self, items: usize) {
        if self.list.item_count() != items {
            self.list.reset(items);
            self.hinted.set(None);
        }
        let width = self.list.viewport_bounds().size.width;
        if width > px(0.) && self.hinted.get() != Some(width) {
            self.list.clone().with_uniform_item_height(px(ROW_HINT));
            self.hinted.set(Some(width));
        }
    }
}
