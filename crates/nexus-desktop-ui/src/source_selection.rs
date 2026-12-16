//! Copy the original bytes selected across virtual source rows.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    ops::Range,
    rc::{Rc, Weak},
};

use gpui_kit::{
    App, SharedString,
    base::{TextSelectionHandle, TextSelectionRun},
};

#[derive(Clone)]
pub struct SourceSelection(Rc<Source>);

struct Source {
    text: SharedString,
    mounted: RefCell<BTreeMap<usize, Weak<MountedRow>>>,
}

impl SourceSelection {
    pub fn new(text: SharedString) -> Self {
        Self(Rc::new(Source {
            text,
            mounted: RefCell::default(),
        }))
    }

    pub(crate) fn mount(&self, start: usize, handle: &TextSelectionHandle, cx: &mut App) -> Rc<MountedRow> {
        let row = Rc::new(MountedRow {
            source: self.clone(),
            start,
            handle: handle.clone(),
            run: RefCell::default(),
        });
        let weak = Rc::downgrade(&row);
        let mut mounted = self.0.mounted.borrow_mut();
        mounted.retain(|_, row| row.strong_count() > 0);
        mounted.insert(start, weak.clone());
        handle.copy_with(
            move |cx| weak.upgrade().map_or_else(String::new, |row| row.copy(cx)),
            cx,
        );
        row
    }
}

pub(crate) struct MountedRow {
    source: SourceSelection,
    start: usize,
    handle: TextSelectionHandle,
    run: RefCell<Option<TextSelectionRun>>,
}

impl MountedRow {
    pub(crate) fn is(&self, source: &SourceSelection, start: usize) -> bool {
        self.start == start && Rc::ptr_eq(&self.source.0, &source.0)
    }

    pub(crate) fn layout(&self, run: TextSelectionRun) {
        self.run.replace(Some(run));
    }

    fn selected(&self, cx: &mut App) -> Option<Range<usize>> {
        let run = self.run.borrow();
        let projection = self.handle.update_runs(std::slice::from_ref(run.as_ref()?), cx);
        let range = projection
            .ranges()
            .first()?
            .as_ref()
            .filter(|range| !range.is_empty())?;
        Some(self.start + range.start..self.start + range.end)
    }

    fn copy(&self, cx: &mut App) -> String {
        let source = &self.source.0;
        let mut segment: Option<Range<usize>> = None;
        let mut first = None;
        for row in source.mounted.borrow().values().filter_map(Weak::upgrade) {
            let Some(range) = row.selected(cx) else { continue };
            if let Some(segment) = &mut segment {
                if segment.end == range.start {
                    segment.end = range.end;
                    continue;
                }
                if first == Some(self.start) {
                    return source.text[segment.clone()].to_owned();
                }
            }
            first = Some(row.start);
            segment = Some(range);
        }
        if let (Some(first), Some(range)) = (first, segment)
            && first == self.start
        {
            return source.text[range].to_owned();
        }
        String::new()
    }
}
