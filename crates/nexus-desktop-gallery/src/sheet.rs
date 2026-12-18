//! A story's page: rows of labelled cells, one cell per state. A story fills a [`Sheet`]; the stage draws it.
//!
//! Some states come from the pointer or the keyboard: hover, pressed and focused. A story marks those cells with
//! [`Sheet::states`] or [`Cell::probe`]. In the window, point at them. `--shots` points, presses and focuses each one in
//! turn, and pastes what it draws into one picture (`shots.rs`).

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_ui::palette::Palette;

/// A state that needs input to show: the shots runner makes it happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    Hover,
    Press,
    Focus,
}

/// Where a probed cell's element was drawn, in window pixels.
#[derive(Debug, Clone, Copy)]
pub struct Probed {
    pub probe: Probe,
    pub bounds: Bounds<Pixels>,
}

/// What the stage learns from a frame: each probed cell, and the sheet's own bounds.
#[derive(Default)]
pub struct Layout {
    pub probes: Vec<Probed>,
    pub sheet: Option<Bounds<Pixels>>,
}

pub type SharedLayout = Rc<RefCell<Layout>>;

/// Values a story keeps across frames, such as an input's state: `Sheet::keep`.
pub type Kept = HashMap<String, Box<dyn Any>>;

/// One state of a piece, with its caption.
pub struct Cell {
    caption: SharedString,
    probe: Option<Probe>,
    element: AnyElement,
}

/// A cell that shows `element` as it is drawn.
pub fn cell(caption: impl Into<SharedString>, element: impl IntoElement) -> Cell {
    Cell {
        caption: caption.into(),
        probe: None,
        element: element.into_any_element(),
    }
}

impl Cell {
    /// The cell's state comes from input: the shots runner hovers, presses or focuses its element.
    pub fn probe(mut self, probe: Probe) -> Cell {
        self.probe = Some(probe);
        self
    }
}

/// A story's page while it is built.
pub struct Sheet<'a> {
    story: &'static str,
    palette: Palette,
    replay: u64,
    kept: &'a mut Kept,
    layout: SharedLayout,
    rows: Vec<AnyElement>,
}

impl<'a> Sheet<'a> {
    pub(crate) fn new(
        story: &'static str,
        palette: Palette,
        replay: u64,
        kept: &'a mut Kept,
        layout: SharedLayout,
    ) -> Self {
        Sheet {
            story,
            palette,
            replay,
            kept,
            layout,
            rows: Vec::new(),
        }
    }

    /// The colors of the theme the gallery shows now.
    pub fn palette(&self) -> Palette {
        self.palette
    }

    /// An id that changes on each press of Replay: an animation keyed by it starts again.
    pub fn id(&self, name: &str) -> ElementId {
        ElementId::NamedInteger(format!("{}-{name}", self.story).into(), self.replay)
    }

    /// How many times Replay was pressed: a story that toggles something (a presence, a tween) flips on it.
    pub fn replay(&self) -> u64 {
        self.replay
    }

    /// A value kept across frames under `key`, made once by `make`: an entity, a scroll handle.
    pub fn keep<T: Clone + 'static>(&mut self, key: &str, make: impl FnOnce() -> T) -> T {
        let key = format!("{}/{key}", self.story);
        if let Some(value) = self.kept.get(&key).and_then(|value| value.downcast_ref::<T>()) {
            return value.clone();
        }
        let value = make();
        self.kept.insert(key, Box::new(value.clone()));
        value
    }

    /// A row of cells under `label`.
    pub fn row(&mut self, label: impl Into<SharedString>, cells: impl IntoIterator<Item = Cell>) {
        let palette = self.palette;
        let cells: Vec<AnyElement> = cells.into_iter().map(|cell| self.cell_element(cell, palette)).collect();
        let row = v_flex()
            .gap(px(8.))
            .child(caption(label.into(), palette, true))
            .child(h_flex().flex_wrap().items_start().gap(px(24.)).children(cells));
        self.rows.push(row.into_any_element());
    }

    /// A row with one cell for each input state: rest, hover, pressed and focused. `make` builds the piece with the
    /// id it gets, so each cell has its own.
    pub fn states(&mut self, label: impl Into<SharedString>, make: impl Fn(ElementId) -> AnyElement) {
        let label: SharedString = label.into();
        let id = |state: &str| ElementId::Name(format!("{}-{label}-{state}", self.story).into());
        let cells = [
            cell("rest", make(id("rest"))),
            cell("hover", make(id("hover"))).probe(Probe::Hover),
            cell("pressed", make(id("pressed"))).probe(Probe::Press),
            cell("focused", make(id("focused"))).probe(Probe::Focus),
        ];
        self.row(label, cells);
    }

    /// A piece that takes the sheet's width, such as a card or Markdown, under `label`.
    pub fn block(&mut self, label: impl Into<SharedString>, element: impl IntoElement) {
        let row = v_flex()
            .w_full()
            .gap(px(8.))
            .child(caption(label.into(), self.palette, true))
            .child(element);
        self.rows.push(row.into_any_element());
    }

    fn cell_element(&self, cell: Cell, palette: Palette) -> AnyElement {
        let element = match cell.probe {
            None => cell.element,
            Some(probe) => {
                let layout = self.layout.clone();
                // A box around the piece only, so the runner points at the piece's middle. The canvas records where
                // it was drawn; it draws nothing and takes no input.
                div()
                    .relative()
                    .flex_none()
                    .child(cell.element)
                    .child(
                        canvas(
                            move |bounds, _, _| layout.borrow_mut().probes.push(Probed { probe, bounds }),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .into_any_element()
            }
        };
        v_flex()
            .gap(px(6.))
            .child(caption(cell.caption, palette, false))
            .child(element)
            .into_any_element()
    }

    /// The sheet as one element: the story's name, then its rows.
    pub(crate) fn finish(self) -> AnyElement {
        let palette = self.palette;
        let layout = self.layout.clone();
        // The page fills the window; the sheet inside it is as tall as its rows, so shots cut to it.
        let sheet = v_flex()
            .relative()
            .w_full()
            .p(px(24.))
            .gap(px(28.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.story),
            )
            .children(self.rows)
            .child(
                canvas(
                    move |bounds, _, _| layout.borrow_mut().sheet = Some(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        div()
            .w_full()
            .min_h_full()
            .bg(palette.background)
            .text_color(palette.foreground)
            .font_family(nexus_desktop_ui::tokens::UI_FONT)
            .text_size(px(14.))
            .child(sheet)
            .into_any_element()
    }
}

fn caption(text: SharedString, palette: Palette, strong: bool) -> Div {
    div()
        .text_size(px(if strong { 12. } else { 11. }))
        .font_weight(if strong { FontWeight::MEDIUM } else { FontWeight::NORMAL })
        .text_color(if strong { palette.muted } else { palette.faint })
        .child(text)
}
