//! The open page's header in the Workbench's Artifacts tab, one row as Claude Desktop's artifact view. On the left the
//! title with a chevron, and the version stepper. The title's menu holds the session's artifacts to switch to
//! (`artifact_switcher.rs`), the page's versions, Reload, Copy source, Export… and the Library's actions for it (Open
//! in browser, Copy link, Version history, Delete…). On the right Comments, Full view, then Share for the page's owner
//! (its popover, `page_share.rs`) or Remix for a reader. The header has no Close: the Artifacts tab closes from the
//! Workbench strip, as its other tools do. In a session, ‹ leads, back to the list of its artifacts
//! (`artifact_list.rs`).
//! Comments is a split button, as Claude's: the bubble (or Alt+C) turns the page's comment mode on and off, and the
//! chevron's menu shows the page's comments list (`page_comments.rs`) with the open threads' count.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::sharing::Audience;

use super::page_share::Tab;
use super::share_ui::{share_face, share_tip};
use super::{View, Workspace, bar_button};
use crate::library::{Action, Open};
use crate::palette::Palette;

/// How many of the newest versions the title's menu lists; Version history… has them all.
const VERSIONS_LISTED: u32 = 10;

/// Below this Workbench width, Share shows its icon only, so the title keeps room before anything else gives way.
pub(super) const SHARE_LABEL_MIN_WIDTH: f32 = 400.;

impl Workspace {
    /// The header, `height` tall: the title and its menu, the version stepper, Comments, Full view, then Share or
    /// Remix. `narrow` drops Share's label and the stepper's.
    pub(super) fn render_page_header(
        &self,
        title: SharedString,
        height: f32,
        narrow: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let full = self.side.page_full();
        // Read from the Library, the page fills the main view: ‹ Artifacts leads, Open in session joins Share, and Full
        // view has nothing to add.
        let reading = self.library_reading();
        let media = self.artifact_media().is_some();
        // On media, Full view needs the file read; in a narrow Workbench it moves into ⋯ (`ArtifactMedia::menu`).
        let full_button = !reading && (!media || (self.artifact_media_ready() && !narrow));
        h_flex()
            .h(px(height))
            .flex_none()
            .pl(px(crate::side::INSET - 8.))
            .pr(px(8.))
            .gap(px(4.))
            .border_b_1()
            .border_color(palette.border)
            .when(reading, |header| header.child(self.render_library_back(narrow, cx)))
            // In a session, ‹ goes back to its list of artifacts (`artifact_list.rs`).
            .when(self.has_artifact_list_back(), |header| {
                header.child(self.render_artifact_list_back(cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(self.render_page_title(title, reading && narrow, narrow && !reading, palette, cx))
                    .children(match self.artifact_media() {
                        Some(shown) => shown.render_stepper(narrow, palette, cx.entity().downgrade()),
                        None => self.render_version_stepper(narrow, palette, cx),
                    }),
            )
            .children(self.render_open_in_session(reading && !narrow, cx))
            .children(self.render_page_comments_button(palette, cx))
            .when(full_button, |header| {
                header.child(
                    bar_button(
                        "page-full-view",
                        if full { Lucide::Minimize2 } else { Lucide::Maximize2 },
                        palette,
                    )
                    .debug_selector(|| "page-full-view".into())
                    .tooltip(move |window, cx| {
                        Tooltip::new(if full { "Leave full view (Esc)" } else { "Full view" }).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if media && !full {
                            this.artifact_media_full_view(window, cx);
                        } else {
                            this.toggle_page_full_view(window, cx);
                        }
                    })),
                )
            })
            .children(self.render_page_share(narrow, cx))
    }

    /// Whether the header leads with ‹, back to the Artifacts tab's Library page (`artifact_list.rs`): in any session
    /// the tab is offered in.
    pub(super) fn has_artifact_list_back(&self) -> bool {
        matches!(self.view, View::Code(_) | View::Chat)
            && !self.library_reading()
            && (self.side.lists_artifacts() || self.offers_artifacts_page())
    }

    /// ‹, back to all artifacts: an icon only, so the title keeps the header's room.
    fn render_artifact_list_back(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("artifact-list-back")
            .icon(Lucide::ChevronLeft)
            .ghost()
            .flex_none()
            .w(px(28.))
            .h(px(28.))
            .accessibility_label("Back to all artifacts")
            .tooltip("All artifacts")
            .debug_selector(|| "artifact-list-back".into())
            .on_click(cx.listener(|this, _, window, cx| this.show_artifact_list(window, cx)))
            .into_any_element()
    }

    /// Open in session, when `shown` and the app knows the session the page came from.
    fn render_open_in_session(&self, shown: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !shown || self.page_origin().is_none() {
            return None;
        }
        Some(
            Button::new("page-open-in-session")
                .label("Open in session")
                .ghost()
                .flex_none()
                .tooltip("Go to the session that made this page")
                .debug_selector(|| "page-open-in-session".into())
                .on_click(cx.listener(|this, _, window, cx| this.open_page_in_session(window, cx)))
                .into_any_element(),
        )
    }

    /// The title, with a chevron that opens its menu (`page_title_menu`). A title too long for the header fades out at
    /// its right edge, as a sidebar session's does (`title_fade.rs`), and hovering it shows the whole title.
    /// `session_first` and `narrow` are for the menu.
    fn render_page_title(
        &self,
        title: SharedString,
        session_first: bool,
        narrow: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workspace = cx.entity().downgrade();
        Button::new("page-title")
            .child(super::title_fade::fitted_fading_title(title.clone()))
            .dropdown_caret(true)
            .ghost()
            // A button does not shrink by default, so a long title would push past Share and Full view.
            .flex_shrink(1.)
            .min_w(px(0.))
            .max_w_full()
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .tooltip(title.clone())
            .accessibility_label(format!("{title}. Versions and actions"))
            .debug_selector(|| "page-title".into())
            // The menu is built when it opens, not on every frame: it walks the session's blocks.
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| {
                let Some(workspace) = workspace.upgrade() else {
                    return menu;
                };
                workspace.update(cx, |this, cx| {
                    this.page_title_menu(menu, session_first, narrow, palette, cx)
                })
            })
            .into_any_element()
    }

    /// The title's menu: Open in session when the header had no room for it (`session_first`), the session's
    /// artifacts, then the page's versions and its actions. On an image or a video: Open with default app and
    /// Download… (`ArtifactMedia::menu`), with Full view first when `narrow`.
    fn page_title_menu(
        &self,
        mut menu: PopupMenu,
        session_first: bool,
        narrow: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        if session_first && self.page_origin().is_some() {
            let open = cx.entity().downgrade();
            menu = menu
                .item(PopupMenuItem::new("Open in session").on_click(move |_, window, cx| {
                    if let Some(workspace) = open.upgrade() {
                        workspace.update(cx, |this, cx| this.open_page_in_session(window, cx));
                    }
                }))
                .separator();
        }
        let artifacts = self.session_artifacts(cx);
        if !artifacts.is_empty() {
            menu = self.artifact_switcher_menu(menu, artifacts, palette, cx).separator();
        }
        if let Some(shown) = self.artifact_media() {
            return shown.menu(menu, narrow, cx.entity().downgrade());
        }
        menu = self.page_versions_menu(menu, cx);
        let workspace = cx.entity().downgrade();
        let act = move |run: fn(&mut Workspace, &mut Window, &mut Context<Workspace>)| {
            let workspace = workspace.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |this, cx| run(this, window, cx));
                }
            }
        };
        if self.page_reloads() {
            menu =
                menu.item(PopupMenuItem::new("Reload").on_click(act(|this, window, cx| this.reload_page(window, cx))));
        }
        if self.page_source_path().is_some() {
            menu = menu.item(PopupMenuItem::new("Copy source").on_click(act(|this, _, cx| this.copy_page_source(cx))));
        }
        if self.page_owned().is_some() {
            menu = menu.item(
                PopupMenuItem::new("Export…")
                    .on_click(act(|this, window, cx| this.open_page_share(Tab::Export, window, cx))),
            );
        }
        self.page_menu(menu.separator(), cx)
    }

    /// The open page's versions the app knows, newest first, the latest marked and the shown one checked. A pick shows
    /// that version, as the stepper does.
    fn page_versions_menu(&self, mut menu: PopupMenu, cx: &Context<Self>) -> PopupMenu {
        let (Some(id), Some((shown, newest))) = (self.page_id(), self.page_version_steps()) else {
            return menu;
        };
        if newest < 2 {
            return menu;
        }
        menu = menu.label("Versions");
        for version in (newest.saturating_sub(VERSIONS_LISTED) + 1..=newest).rev() {
            let workspace = cx.entity().downgrade();
            let id = id.to_string();
            let label = if version == newest {
                format!("Version {version} · Latest")
            } else {
                format!("Version {version}")
            };
            menu = menu.item(
                PopupMenuItem::new(label)
                    .checked(version == shown)
                    .on_click(move |_, _, cx| {
                        if let Some(workspace) = workspace.upgrade() {
                            workspace.update(cx, |this, cx| this.open_page_version(&id, version, cx));
                        }
                    }),
            );
        }
        menu.separator()
    }

    /// ‹ v2 of 3 ›: the open page's versions, when it has more than one. `narrow` keeps the arrows only.
    fn render_version_stepper(&self, narrow: bool, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (shown, newest) = self.page_version_steps().filter(|(_, newest)| *newest > 1)?;
        let (back, forward) = super::artifact_switcher::steps(shown, newest);
        let arrow = |id: &'static str, icon: Lucide, to: Option<u32>, forward: bool, cx: &mut Context<Self>| {
            let tip: SharedString = match to {
                Some(version) => format!("Version {version}").into(),
                None if forward => "This is the newest version".into(),
                None => "This is the first version".into(),
            };
            bar_button(id, icon, palette)
                .debug_selector(move || id.into())
                .when(to.is_none(), |button| button.opacity(0.4).cursor_default())
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.step_page_version(forward, cx)))
        };
        Some(
            h_flex()
                .flex_none()
                .items_center()
                .child(arrow("page-version-back", Lucide::ChevronLeft, back, false, cx))
                .when(!narrow, |stepper| {
                    stepper.child(
                        div()
                            .px(px(2.))
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .debug_selector(|| "page-version".into())
                            .child(format!("v{shown} of {newest}")),
                    )
                })
                .child(arrow("page-version-forward", Lucide::ChevronRight, forward, true, cx))
                .into_any_element(),
        )
    }

    /// Comments, as Claude's artifacts: a split button. The bubble turns comment mode on and off (filled with the
    /// accent while on) and carries a blue dot while someone wrote since the person last looked; the chevron's menu
    /// shows the comments list. None for a page without comments for you (a shared chat, a page Gateway did not name,
    /// or one Gateway refuses comments on).
    fn render_page_comments_button(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.page_comments_state(cx)?;
        let tip: SharedString = comment_mode_label(state.open).into();
        let bubble = div()
            .id("page-comment-mode")
            .debug_selector(|| "page-comment-mode".into())
            .relative()
            .size(px(28.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_l(px(crate::tokens::radius::CONTROL))
            .cursor_pointer()
            .when(state.mode, |bubble| bubble.bg(palette.primary))
            .when(!state.mode, |bubble| bubble.hover(|style| style.bg(palette.hover)))
            .active(|style| style.opacity(0.8))
            .child(
                super::glyph(
                    Lucide::MessageSquare,
                    if state.mode {
                        palette.primary_foreground
                    } else {
                        palette.icon
                    },
                )
                .size(px(16.)),
            )
            .when(state.unread && !state.mode, |bubble| {
                bubble.child(
                    div()
                        .debug_selector(|| "page-comments-unread".into())
                        .absolute()
                        .top(px(4.))
                        .right(px(4.))
                        .size(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(palette.background)
                        .bg(palette.status_info),
                )
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_page_comment_mode(cx)));
        let workspace = cx.entity().downgrade();
        let (open, shown) = (state.open.unwrap_or(0), state.shown);
        let chevron = Button::new("page-comments-more")
            .ghost()
            .compact()
            .h(px(28.))
            .w(px(18.))
            .rounded_r(px(crate::tokens::radius::CONTROL))
            .icon(Icon::new(Lucide::ChevronDown).size(px(12.)).text_color(palette.icon))
            .accessibility_label("More comment options")
            .tooltip("More comment options")
            .debug_selector(|| "page-comments-more".into())
            .dropdown_menu(move |menu, _, _| {
                let workspace = workspace.clone();
                menu.min_w(px(200.)).item(
                    PopupMenuItem::element(move |_, _| {
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .child("Show all comments")
                            .child(div().flex_1())
                            .child(div().text_color(palette.faint).child(open.to_string()))
                    })
                    .checked(shown)
                    .on_click(move |_, _, cx| {
                        if let Some(workspace) = workspace.upgrade() {
                            workspace.update(cx, |this, cx| this.toggle_page_comments(cx));
                        }
                    }),
                )
            });
        Some(
            h_flex()
                .id("page-comments")
                .debug_selector(|| "page-comments".into())
                .flex_none()
                .rounded(px(crate::tokens::radius::CONTROL))
                .when(shown && !state.mode, |split| split.bg(palette.selected))
                .child(bubble)
                .child(chevron)
                .into_any_element(),
        )
    }

    /// Share, for a page of yours the Library lists: it opens the Share popover (`page_share.rs`). Its icon is the
    /// general access once the popover read it: a lock, a building for the organization, a globe for anyone with the
    /// link. Remix, for a page shared with you. None for anything else.
    fn render_page_share(&self, narrow: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let admin = self
            .org_scope
            .account(cx)
            .is_some_and(|a| matches!(a.role.as_str(), "owner" | "admin"));
        let item = self.page_item()?;
        if !item.actions(admin).contains(&Action::Share) {
            if item.revoked || !matches!(item.open, Open::SharedPage(_)) {
                return None;
            }
            return Some(
                Button::new("page-remix")
                    .icon(Lucide::GitFork)
                    .ghost()
                    .when(!narrow, |button| button.label("Remix"))
                    .flex_none()
                    .accessibility_label("Remix")
                    .tooltip("Make a copy of your own and open a chat on it")
                    .debug_selector(|| "page-remix".into())
                    .on_click(cx.listener(|this, _, _, cx| this.remix_page(cx)))
                    .into_any_element(),
            );
        }
        let shared = self.page_shared();
        let icon = match self.page_share_general(cx) {
            Some(Some(Audience::Org)) => Lucide::Building2,
            Some(Some(Audience::Public)) => Lucide::Globe,
            Some(_) => Lucide::Lock,
            None => share_face(shared).0,
        };
        Some(
            Button::new("page-share")
                .icon(icon)
                .ghost()
                .when(!narrow, |button| button.label("Share"))
                .flex_none()
                .accessibility_label("Share")
                .tooltip(share_tip(shared))
                .debug_selector(|| "page-share".into())
                .on_click(cx.listener(|this, _, window, cx| this.open_page_share(Tab::Share, window, cx)))
                .into_any_element(),
        )
    }
}

/// What the comment bubble says to a screen reader and in its tooltip: its key and the open threads.
fn comment_mode_label(open: Option<usize>) -> String {
    match open {
        Some(open) if open > 0 => format!("Comment (Alt+C), {open} open"),
        _ => "Comment (Alt+C)".into(),
    }
}

#[cfg(test)]
#[path = "page_header_tests.rs"]
mod view_tests;

#[cfg(test)]
mod label_tests {
    #[test]
    fn the_comment_bubble_names_its_key_and_the_open_threads() {
        assert_eq!(super::comment_mode_label(None), "Comment (Alt+C)");
        assert_eq!(super::comment_mode_label(Some(0)), "Comment (Alt+C)");
        assert_eq!(super::comment_mode_label(Some(1)), "Comment (Alt+C), 1 open");
        assert_eq!(super::comment_mode_label(Some(3)), "Comment (Alt+C), 3 open");
    }
}
