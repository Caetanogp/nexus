//! This computer's Folder section before a Gateway project has a folder here (design `pag_Lylhs3qxxqnE`, boards F1
//! and F2): two ways in, as rows of one list. Clone it here says where the repositories go before the click; Use a
//! folder you already have links one that holds them. What needs a folder (where sessions run, trust) shows once it
//! is linked.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::glyph;
use super::super::project_settings_here::{Here, SettingUp};
use super::ProjectPage;
use super::general::{section, section_head};
use super::view::{list, note, primary_small, small_button};
use crate::palette::Palette;

/// How long after a folder arrives its sections may still start rising: a frame drawn late plays the whole motion.
const ARRIVAL_WINDOW: std::time::Duration = std::time::Duration::from_millis(600);

/// When this computer's folder arrived while the tab showed (board M1): the parts that need a folder rise into place
/// then. A folder that was there when the tab opened does not move.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct FolderArrival {
    had: Option<bool>,
    at: Option<std::time::Instant>,
    /// Counts arrivals, so each one plays its motion again.
    pub seq: u64,
}

impl FolderArrival {
    /// The tab drew with a folder (`has`) or without.
    pub(super) fn see(&mut self, has: bool, now: std::time::Instant) {
        if self.had == Some(false) && has {
            self.at = Some(now);
            self.seq += 1;
        }
        self.had = Some(has);
    }

    /// The tab stopped showing: what changes out of sight does not move.
    pub(super) fn forget(&mut self) {
        self.had = None;
    }

    /// The folder arrived just now: its sections rise.
    pub(super) fn rising(&self, now: std::time::Instant) -> bool {
        self.at
            .is_some_and(|at| now.saturating_duration_since(at) < ARRIVAL_WINDOW)
    }
}

/// The Clone it here row's line: how many repositories it clones, or why it can't.
pub(super) fn clone_line(repos: usize) -> &'static str {
    match repos {
        0 => "This project has no repositories yet. Add one in General.",
        1 => "Clones its repository into a new folder",
        _ => "Clones its repositories into a new folder",
    }
}

impl ProjectPage {
    /// The Folder section with no folder here: Set up (clone) or Choose… (an existing folder).
    pub(super) fn render_folder_choices(
        &self,
        here: &Here,
        id: String,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let repos = here.repos.len();
        let existing_id = id.clone();
        let set_up =
            primary_small("project-here-set-up", None, "Set up", repos > 0, palette).when(repos > 0, |button| {
                button.on_click(cx.listener(move |this, _, window, cx| {
                    let id = id.clone();
                    this.here_do(window, cx, move |workspace, row, _, window, cx| {
                        Here::clone_from_page(workspace, row, &id, window, cx)
                    });
                }))
            });
        let existing = small_button("project-here-existing", None, "Choose…", false, true, palette).on_click(
            cx.listener(move |this, _, window, cx| {
                let id = existing_id.clone();
                this.here_do(window, cx, move |_, _, _, _, cx| Here::change_folder(&id, cx));
            }),
        );
        let path = (repos > 0)
            .then(|| here.clone_to.as_deref().map(crate::paths::shown))
            .flatten();
        let clone = choice_row(
            "project-here-clone-row",
            Lucide::Download,
            "Clone it here",
            clone_line(repos),
            path,
            set_up.into_any_element(),
            palette,
        );
        let existing_line = if repos > 0 {
            "Pick the folder that holds these repositories. Nothing is copied."
        } else {
            "Any folder can be this project's copy here."
        };
        let choose = choice_row(
            "project-here-existing-row",
            Lucide::FolderOpen,
            "Use a folder you already have",
            existing_line,
            None,
            existing.into_any_element(),
            palette,
        );
        let choices = list(vec![clone.into_any_element(), choose.into_any_element()], palette);
        // A set-up cancelled from this tab: the choices fade back in (board M2).
        let now = std::time::Instant::now();
        let choices = if self.choices_back.rising(now) {
            let id = ElementId::NamedInteger("project-here-choices-back".into(), self.choices_back.seq);
            crate::motion::fade_in(choices, id).into_any_element()
        } else {
            choices.into_any_element()
        };
        section(
            section_head("Folder", Some("Not on this computer yet".into()), None, palette),
            None,
            v_flex()
                .id("project-here-none")
                .debug_selector(|| "project-here-none".into())
                .child(choices)
                .child(div().mt(px(8.)).child(note(
                    Lucide::Info,
                    "Once a folder is linked, you pick where new sessions run and whether agents trust it.",
                    palette,
                ))),
            palette,
        )
    }

    /// The Folder section while the set-up dialog is minimized (board C3): one row with its progress, Cancel and Open.
    pub(super) fn render_setting_up(&self, setting_up: &SettingUp, palette: Palette, cx: &mut Context<Self>) -> Div {
        let open = primary_small("project-here-setting-up-open", None, "Open", true, palette).on_click(cx.listener(
            |this, _, window, cx| {
                this.here_do(window, cx, |workspace, _, _, window, cx| {
                    Here::open_set_up(workspace, window, cx)
                });
            },
        ));
        let cancel = small_button("project-here-setting-up-cancel", None, "Cancel", false, true, palette).on_click(
            cx.listener(|this, _, window, cx| {
                this.here_do(window, cx, |workspace, _, _, _, cx| Here::cancel_set_up(workspace, cx));
            }),
        );
        let tile = div()
            .flex_none()
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::tokens::radius::CONTROL))
            .bg(palette.selected)
            .child(glyph(Lucide::Download, palette.icon).size(px(14.)));
        // Monochrome: the bar is ink on the selected fill; a failure says so in words, not colour.
        let bar = div().h(px(4.)).w_full().rounded(px(2.)).bg(palette.selected).child(
            div()
                .h_full()
                .rounded(px(2.))
                .bg(palette.foreground)
                .w(relative(setting_up.fraction())),
        );
        let row = h_flex()
            .id("project-here-setting-up")
            .debug_selector(|| "project-here-setting-up".into())
            .items_start()
            .min_h(px(60.))
            .p(px(12.))
            .gap(px(12.))
            .text_size(px(13.5))
            .child(tile)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_color(palette.foreground)
                            .child(setting_up.now.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(palette.muted)
                            .child(setting_up.line()),
                    )
                    .when(!setting_up.failed, |text| text.child(div().pt(px(8.)).child(bar))),
            )
            .child(h_flex().flex_none().pt(px(2.)).gap(px(8.)).child(cancel).child(open));
        section(
            section_head("Folder", Some("Setting up on this computer".into()), None, palette),
            None,
            v_flex()
                .child(crate::motion::fade_in(
                    list(vec![row.into_any_element()], palette),
                    "project-here-setting-up-in",
                ))
                .child(div().mt(px(8.)).child(note(
                    Lucide::Info,
                    "It keeps going while you work. The sidebar chip opens it too.",
                    palette,
                ))),
            palette,
        )
    }
}

/// One way in: a tile, a name over its line (and the folder it uses, in mono), and its button at the right.
fn choice_row(
    id: &'static str,
    icon: Lucide,
    name: &'static str,
    line: &'static str,
    path: Option<String>,
    action: AnyElement,
    palette: Palette,
) -> Stateful<Div> {
    let tile = div()
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .bg(palette.selected)
        .child(glyph(icon, palette.icon).size(px(14.)));
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .items_start()
        .min_h(px(60.))
        .p(px(12.))
        .gap(px(12.))
        .text_size(px(13.5))
        .child(tile)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(div().truncate().text_color(palette.foreground).child(name))
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(palette.muted)
                        .child(line),
                )
                .children(path.map(|path| {
                    div()
                        .truncate()
                        .font_family(crate::pages::ui::MONO)
                        .text_size(px(11.5))
                        .text_color(palette.muted)
                        .child(path)
                })),
        )
        .child(div().flex_none().pt(px(2.)).child(action))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{FolderArrival, clone_line};

    #[test]
    fn only_a_folder_linked_while_the_tab_shows_rises() {
        let start = Instant::now();
        let mut opened_linked = FolderArrival::default();
        opened_linked.see(true, start);
        assert!(!opened_linked.rising(start), "there when the tab opened: still");

        let mut arrival = FolderArrival::default();
        arrival.see(false, start);
        let linked = start + Duration::from_secs(5);
        arrival.see(true, linked);
        assert!(arrival.rising(linked));
        assert_eq!(arrival.seq, 1);
        assert!(
            !arrival.rising(linked + Duration::from_secs(1)),
            "the motion has played"
        );

        let mut away = FolderArrival::default();
        away.see(false, start);
        away.forget();
        away.see(true, linked);
        assert!(!away.rising(linked), "linked out of sight: still");
    }

    #[test]
    fn the_clone_line_counts_the_repositories_or_says_why_it_cant() {
        assert!(clone_line(0).contains("no repositories"));
        assert_eq!(clone_line(1), "Clones its repository into a new folder");
        assert_eq!(clone_line(3), "Clones its repositories into a new folder");
    }
}
