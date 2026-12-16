//! What a minimap's in-view pill spans, as a continuous position: rows with a fraction for how far the screen's top
//! and bottom are into them. The pill then slides with the scroll, as a web page's scrollbar does, instead of
//! stepping a whole message at a time. `minimap.rs` places the rail and its ticks; this file maps the scroll onto them.

use gpui_kit::{ListState, Pixels};

use crate::minimap::{PITCH, Tick};

/// The pill's padding over the dot at the screen's top, and its least height.
pub const PILL_PAD: f32 = 6.;
pub const PILL_MIN: f32 = 12.;

/// Where the screen's top and bottom are among the rows, as fractional rows (`2.5` is halfway through row 2). None
/// while the list shows only what comes after the rows (the tail), as [`crate::minimap::shown`].
pub fn screen_span(list: &ListState, items: &[usize], end: usize) -> Option<(f32, f32)> {
    let viewport = list.viewport_bounds();
    let top = list.logical_scroll_top();
    if top.item_ix >= end {
        return None;
    }
    let through = |ix: usize, y: Pixels| {
        list.bounds_for_item(ix).map_or(0., |bounds| {
            let height = f32::from(bounds.size.height);
            if height > 0. {
                f32::from(y - bounds.top()) / height
            } else {
                0.
            }
        })
    };
    let mut last = top.item_ix;
    while last + 1 < list.item_count() && list.item_is_below_viewport(last + 1) == Some(false) {
        last += 1;
    }
    let first = top.item_ix;
    let top_through = list.bounds_for_item(first).map_or(0., |bounds| {
        let height = f32::from(bounds.size.height);
        if height > 0. {
            f32::from(top.offset_in_item) / height
        } else {
            0.
        }
    });
    Some((
        row_at(items, end, first, top_through),
        row_at(items, end, last, through(last, viewport.bottom())),
    ))
}

/// Item `item`, `through` of the way into it (0 to 1), as a fractional row. A row runs from its item to the next
/// row's, or to `end` for the last; what lies past `end` (the tail) counts as the last row's end.
pub fn row_at(items: &[usize], end: usize, item: usize, through: f32) -> f32 {
    let after = items.partition_point(|&start| start <= item);
    if after == 0 {
        return 0.;
    }
    let row = after - 1;
    let start = items[row];
    let stop = items.get(row + 1).copied().unwrap_or(end).max(start + 1);
    let into = ((item - start) as f32 + through.clamp(0., 1.)) / (stop - start) as f32;
    row as f32 + into.min(1.)
}

/// Where fractional `row` falls on the rail: between the ticks it lies between, in proportion. Past the last tick, the
/// rows run on at the ticks' own pitch; outside a window's ticks it holds at the nearest end.
pub fn span_y(ticks: &[Tick], row: f32) -> f32 {
    let Some(last) = ticks.last() else {
        return 0.;
    };
    let mut anchors: Vec<(f32, f32)> = ticks.iter().map(|tick| (tick.first as f32, tick.y)).collect();
    let per_row = match ticks.len() {
        1 => PITCH,
        n => {
            let prev = &ticks[n - 2];
            (last.y - prev.y) / (last.first - prev.first).max(1) as f32
        }
    };
    anchors.push((
        (last.last + 1) as f32,
        last.y + per_row * (last.last + 1 - last.first) as f32,
    ));
    if row <= anchors[0].0 {
        return anchors[0].1;
    }
    for pair in anchors.windows(2) {
        let ((from, y0), (to, y1)) = (pair[0], pair[1]);
        if row <= to {
            return y0 + (y1 - y0) * (row - from) / (to - from).max(f32::EPSILON);
        }
    }
    anchors[anchors.len() - 1].1
}

/// The in-view pill's top and height on a rail `height` px tall, for the screen's `span` of rows. It covers the dot of
/// the row at the screen's top and runs to where the screen's bottom falls, at least [`PILL_MIN`] tall.
pub fn pill(ticks: &[Tick], span: (f32, f32), height: f32) -> (f32, f32) {
    let top = (span_y(ticks, span.0) - PILL_PAD).clamp(-PILL_PAD, height + PILL_PAD - PILL_MIN);
    let bottom = (span_y(ticks, span.1) + PILL_PAD / 2.).min(height + PILL_PAD);
    let bottom = bottom.max(top + PILL_MIN);
    (top, bottom - top)
}

#[cfg(test)]
#[path = "minimap_span_tests.rs"]
mod tests;
