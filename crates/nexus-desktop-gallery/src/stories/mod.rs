//! Every story, in the order the gallery lists them. To add one: write a function `fn name(s: &mut Sheet, window,
//! cx)` in the file of its kind, and add it to [`STORIES`]. The README says more.

mod cards;
mod controls;
mod menus;
mod motion;
mod text;

use gpui_kit::{Context, Window};

use crate::sheet::Sheet;
use crate::stage::Stage;

/// A story: a piece of the UI in each of its states.
pub struct Story {
    /// Lower case, words joined by `-`: the gallery's list, `--story` and the shot's file name.
    pub name: &'static str,
    pub show: fn(&mut Sheet, &mut Window, &mut Context<Stage>),
}

const fn story(name: &'static str, show: fn(&mut Sheet, &mut Window, &mut Context<Stage>)) -> Story {
    Story { name, show }
}

pub static STORIES: &[Story] = &[
    story("buttons", controls::buttons),
    story("small-buttons", controls::small_buttons),
    story("badge-and-glyphs", controls::badge_and_glyphs),
    story("menu", menus::menu),
    story("tooltip", menus::tooltip),
    story("permission-card", cards::permission_card),
    story("dock-card", cards::dock_card),
    story("fold-rows", cards::fold_rows),
    story("settings-fields", cards::settings_fields),
    story("prose", text::prose),
    story("motion-arrive", motion::arrive),
    story("motion-presence", motion::presence),
    story("motion-reveal", motion::reveal),
    story("motion-tween", motion::tween),
    story("motion-loops", motion::loops),
];

/// The index of the story named `name`.
pub fn find(name: &str) -> Option<usize> {
    STORIES.iter().position(|story| story.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI's prelude has a `test` attribute of its own; `#[gpui_kit::test]` expands to the standard one.
    use core::prelude::v1::test;

    /// A story's name is its shot's file name and its `--story` argument: two with one name would overwrite each
    /// other.
    #[test]
    fn story_names_are_unique_file_names() {
        let mut seen = std::collections::HashSet::new();
        for story in STORIES {
            assert!(seen.insert(story.name), "{} twice", story.name);
            assert!(
                story
                    .name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{}",
                story.name
            );
        }
    }
}
