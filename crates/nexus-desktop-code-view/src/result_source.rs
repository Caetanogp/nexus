//! Size the literal source rows before rendering a long result.

use std::sync::Arc;

use gpui_kit::base::ScrollbarHandle;
use gpui_kit::{Bounds, ListAlignment, ListOffset, ListState, Pixels, Point, SharedString, Size, point, px, size};
use nexus_desktop_ui::source_selection::SourceSelection;

const MARKDOWN_BYTES: usize = 32 * 1024;
const MARKDOWN_LINES: usize = 96;
const ROW_BYTES: usize = 1024;
const ROW_LINES: usize = 48;
pub const LINE_HEIGHT: f32 = 22.;

pub(crate) struct SourceRows {
    offsets: Vec<usize>,
    estimated_lines: f32,
}

impl SourceRows {
    pub(crate) fn if_dense(text: &str) -> Option<Self> {
        let lines = text.lines().count();
        if text.len() <= MARKDOWN_BYTES && lines <= MARKDOWN_LINES {
            return None;
        }
        let mut offsets = vec![0];
        let mut start = 0;
        while start < text.len() {
            let limit = text.floor_char_boundary((start + ROW_BYTES).min(text.len()));
            let end = text[start..limit]
                .match_indices('\n')
                .nth(ROW_LINES - 1)
                .map_or(limit, |(at, _)| start + at + 1);
            offsets.push(end);
            start = end;
        }
        let estimated_lines = (lines as f32 / (offsets.len() - 1) as f32).max(1.);
        Some(Self {
            offsets,
            estimated_lines,
        })
    }
}

#[derive(Clone)]
pub struct ResultSource {
    offsets: Arc<[usize]>,
    row_height: Pixels,
    pub list: ListState,
    pub selection: SourceSelection,
}

impl ResultSource {
    pub(crate) fn new(rows: SourceRows, text: SharedString) -> Self {
        let list = ListState::new(rows.offsets.len() - 1, ListAlignment::Top, px(100.));
        Self {
            offsets: rows.offsets.into(),
            row_height: px(rows.estimated_lines * LINE_HEIGHT),
            list,
            selection: SourceSelection::new(text),
        }
    }

    pub fn row(&self, text: &str, index: usize) -> (usize, SharedString) {
        let range = self.offsets[index]..self.offsets[index + 1];
        (range.start, text[range].to_owned().into())
    }
}

// The list only knows measured heights. Map the thumb to source rows so it can reach unmeasured text.
impl ScrollbarHandle for ResultSource {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.list.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        let count = self.list.item_count();
        let bottom = self.viewport_bounds().bottom();
        if self
            .list
            .bounds_for_item(count - 1)
            .is_some_and(|row| row.bottom() <= bottom)
        {
            return point(px(0.), -(self.row_height * count));
        }
        let top = self.list.logical_scroll_top();
        let height = self
            .list
            .bounds_for_item(top.item_ix)
            .map_or(self.row_height, |row| row.size.height);
        let fraction = (top.offset_in_item / height.max(px(1.))).clamp(0., 1.);
        point(px(0.), -(self.row_height * (top.item_ix as f32 + fraction)))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let target = (-offset.y / self.row_height).max(0.);
        if target >= self.list.item_count() as f32 {
            self.list.scroll_to_end();
        } else {
            let item_ix = target as usize;
            let height = self.list.bounds_for_item(item_ix).map_or(px(0.), |row| row.size.height);
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: height * target.fract(),
            });
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let viewport = self.viewport_bounds().size;
        size(
            viewport.width,
            viewport.height + self.row_height * self.list.item_count(),
        )
    }
}
