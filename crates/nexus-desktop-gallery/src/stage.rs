//! The stage: draws one story's sheet in the light or dark theme. The window and the shots runner both show stories
//! through it.

use std::rc::Rc;

use gpui_kit::*;
use nexus_desktop_ui::palette::Palette;

use crate::sheet::{Kept, SharedLayout, Sheet};
use crate::stories::{STORIES, Story};

pub struct Stage {
    story: usize,
    dark: bool,
    replay: u64,
    kept: Kept,
    pub(crate) layout: SharedLayout,
}

impl Stage {
    pub fn new(story: usize, dark: bool) -> Self {
        Stage {
            story,
            dark,
            replay: 0,
            kept: Kept::default(),
            layout: Rc::default(),
        }
    }

    pub fn story(&self) -> &'static Story {
        &STORIES[self.story]
    }

    pub fn index(&self) -> usize {
        self.story
    }

    pub fn dark(&self) -> bool {
        self.dark
    }

    pub fn show(&mut self, story: usize, cx: &mut Context<Self>) {
        self.story = story.min(STORIES.len() - 1);
        cx.notify();
    }

    /// Switch the theme: the stage's palette, and the app-wide themes the widgets read (`theme.rs`).
    pub fn set_dark(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = dark;
        crate::theme::apply(dark, Some(window), cx);
        cx.notify();
    }

    /// Start the story's animations again.
    pub fn replay(&mut self, cx: &mut Context<Self>) {
        self.replay += 1;
        cx.notify();
    }
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        *self.layout.borrow_mut() = Default::default();
        let story = self.story();
        let palette = Palette::nexus(self.dark);
        let mut sheet = Sheet::new(story.name, palette, self.replay, &mut self.kept, self.layout.clone());
        (story.show)(&mut sheet, window, cx);
        sheet.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI's prelude has a `test` attribute of its own; `#[gpui_kit::test]` expands to the standard one.
    use core::prelude::v1::test;
    use gpui_kit::TestAppContext;

    /// A story that panics or draws nothing (a widget's signature changed under it) fails here, before anyone opens
    /// the gallery.
    #[gpui_kit::test]
    fn every_story_draws_in_both_themes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(false, cx);
        });
        let (stage, cx) = cx.add_window_view(|_, _| Stage::new(0, false));
        for (ix, story) in STORIES.iter().enumerate() {
            for dark in [false, true] {
                cx.update(|window, cx| {
                    stage.update(cx, |stage, cx| {
                        stage.show(ix, cx);
                        stage.set_dark(dark, window, cx);
                    })
                });
                cx.run_until_parked();
                let drew = stage.read_with(cx, |stage, _| stage.layout.borrow().sheet.is_some());
                assert!(drew, "{} drew no sheet (dark: {dark})", story.name);
            }
        }
    }
}
