//! The Share popover's drawing, in Claude's layout: the head, the page's card, Share | Export, then the tab. Share has
//! the field to add people, people with access and their roles, general access, and a foot with who can open the link
//! and Copy link. The gear's settings take the tabs' place until it is clicked again.

use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_core::sharing::Audience;

use super::glass::FloatingGround;
use super::page_share::{PageShare, Tab};
use super::page_share_access::{self as rules, Role};
use super::share_ui::{icon_button, ring, secondary};
use super::{glyph, page_comment_rules};
use crate::pages::ui;
use crate::palette::Palette;

/// The popover's width, as Claude's; a narrower Workbench takes the pane less its insets.
pub(super) const WIDTH: f32 = 440.;

impl Render for PageShare {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        let body = if self.settings {
            self.render_settings(palette, cx)
        } else {
            v_flex()
                .child(self.render_card(palette))
                .child(self.render_tabs(palette, cx))
                .child(match self.tab {
                    Tab::Share => self.render_share_tab(palette, cx),
                    Tab::Export => self.render_export_tab(palette, cx),
                })
                .into_any_element()
        };
        let foot = (!self.settings && self.tab == Tab::Share && self.ready).then(|| self.render_foot(palette, cx));
        v_flex()
            .id("page-share")
            .debug_selector(|| "page-share-popover".into())
            .track_focus(&self.focus)
            .key_context("PageShare")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .occlude()
            .w_full()
            .max_h_full()
            .min_h(px(0.))
            .rounded(px(12.))
            .floating_ground(12., palette.menu, true, &palette)
            .border_1()
            .border_color(ring(palette))
            .shadow(palette.pop_shadow(palette.border))
            .text_size(px(13.))
            .text_color(palette.foreground)
            .child(self.render_head(palette, cx))
            .child(
                div()
                    .id("page-share-scroll")
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(body),
            )
            .children(foot)
    }
}

impl PageShare {
    /// "Share this artifact", the gear and Close.
    fn render_head(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let settings = self.settings;
        h_flex()
            .flex_none()
            .h(px(48.))
            .pl(px(16.))
            .pr(px(10.))
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(if settings { "Settings" } else { "Share this artifact" }),
            )
            .child(
                icon_button("page-share-settings", Lucide::Settings, palette)
                    .when(settings, |button| button.bg(palette.selected))
                    .aria_label("Settings")
                    .tooltip(|window, cx| Tooltip::new("Settings").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
            )
            .child(
                icon_button("page-share-close", Lucide::X, palette)
                    .aria_label("Close")
                    .tooltip(|window, cx| Tooltip::new("Close  Esc").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
    }

    /// The page's card: its kind's icon and its title.
    fn render_card(&self, palette: Palette) -> Div {
        let kind = crate::library::Kind::of_format(self.format());
        h_flex()
            .mx(px(16.))
            .p(px(10.))
            .gap(px(12.))
            .rounded(px(10.))
            .bg(palette.raised)
            .border_1()
            .border_color(palette.border.opacity(0.8))
            .child(
                div()
                    .flex_none()
                    .w(px(56.))
                    .h(px(40.))
                    .rounded(px(6.))
                    .bg(palette.selected)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph(super::library_view::kind_glyph(kind), palette.icon).size(px(18.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.page.title.clone()),
            )
    }

    fn render_tabs(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str, label: &'static str, which: Tab, cx: &mut Context<Self>| {
            ui::tab(id, label, self.tab == which, palette)
                .flex_1()
                .justify_center()
                .on_click(cx.listener(move |this, _, _, cx| this.show(which, cx)))
        };
        div().px(px(16.)).pt(px(12.)).child(
            ui::tabs(palette)
                .w_full()
                .child(tab("page-share-tab-share", "Share", Tab::Share, cx))
                .child(tab("page-share-tab-export", "Export", Tab::Export, cx)),
        )
    }

    /// The field, people with access and general access; loading rows or the error until the shares are read.
    fn render_share_tab(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if !self.ready {
            return self.render_unready(palette, cx);
        }
        let org = self.sharer.org.clone();
        let mut tab = v_flex().px(px(16.)).pt(px(12.)).pb(px(8.)).gap(px(2.)).child(
            div()
                .min_h(px(34.))
                .px(px(4.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .bg(palette.menu_hover)
                .child(Input::new(&self.input).appearance(false).disabled(self.busy)),
        );
        for (kind, id, name) in self.suggestions(cx) {
            let row_id = SharedString::from(format!("page-share-suggest-{}-{id}", kind.key()));
            let sub = if kind == Audience::Teams {
                "Team".to_string()
            } else {
                id.clone()
            };
            tab = tab.child(
                person_row(row_id, kind == Audience::Teams, &name, &sub, palette)
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.menu_hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.add(kind, &id, window, cx))),
            );
        }
        tab = tab.child(note("People with access", palette)).child(
            person_row(
                "page-share-owner".into(),
                false,
                &format!("{} (you)", self.sharer.name),
                &self.sharer.email,
                palette,
            )
            .child(div().flex_none().px(px(8.)).text_color(palette.faint).child("Owner")),
        );
        let share = cx.entity().downgrade();
        for member in &self.access.members {
            let (kind, id) = (member.kind, member.id.clone());
            let sub = match kind {
                Audience::Teams => "Team".to_string(),
                Audience::External => format!("{id} · outside {org}"),
                _ => id.clone(),
            };
            let row_id = SharedString::from(format!("page-share-member-{}-{id}", kind.key()));
            let share = share.clone();
            let menu = role_menu(
                format!("{row_id}-role").into(),
                member.role,
                rules::roles(kind),
                true,
                move |role, cx| {
                    share.update(cx, |this, cx| this.set_role(kind, &id, role, cx)).ok();
                },
            );
            tab = tab.child(
                person_row(
                    row_id,
                    kind == Audience::Teams,
                    &self.name_of(kind, &member.id),
                    &sub,
                    palette,
                )
                .child(menu),
            );
        }
        tab.child(note("General access", palette))
            .child(self.render_general(palette, cx))
            .children(problem_line(self.problem.as_deref(), palette))
            .into_any_element()
    }

    /// General access: its icon, the level's menu and what it means, and its role.
    fn render_general(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let org = self.sharer.org.clone();
        let general = self.access.general;
        let level = general.map(|(kind, _)| kind);
        let (icon, caption) = match level {
            Some(Audience::Org) => (Lucide::Building2, "Members sign in to open it."),
            Some(Audience::Public) => (Lucide::Globe, "No sign-in needed. Search engines don't list it."),
            _ => (Lucide::Lock, "Only the people above can open it."),
        };
        let mut levels = vec![None];
        if !self.sharer.personal {
            levels.push(Some(Audience::Org));
        }
        levels.push(Some(Audience::Public));
        let blocked: Vec<_> = levels
            .iter()
            .map(|level| level.and_then(|kind| self.blocked(kind)))
            .collect();
        let share = cx.entity().downgrade();
        let menu_org = org.clone();
        let picker = Button::new("page-share-general")
            .label(rules::general_label(level, &org))
            .ghost()
            .compact()
            .dropdown_caret(true)
            .debug_selector(|| "page-share-general".into())
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                for (at, choice) in levels.iter().copied().enumerate() {
                    let share = share.clone();
                    menu = menu.item(
                        PopupMenuItem::new(rules::general_label(choice, &menu_org))
                            .checked(choice == level)
                            .disabled(blocked[at].is_some())
                            .on_click(move |_, _, cx| {
                                share.update(cx, |this, cx| this.set_general(choice, cx)).ok();
                            }),
                    );
                    if let Some(reason) = blocked[at] {
                        menu = menu.label(reason);
                    }
                }
                menu
            });
        let share = cx.entity().downgrade();
        let role = general.map(|(kind, role)| {
            role_menu(
                "page-share-general-role".into(),
                role,
                rules::roles(kind),
                false,
                move |role, cx| {
                    if let Some(role) = role {
                        share.update(cx, |this, cx| this.set_general_role(role, cx)).ok();
                    }
                },
            )
        });
        h_flex()
            .min_h(px(52.))
            .gap(px(10.))
            .child(
                div()
                    .flex_none()
                    .size(px(32.))
                    .rounded_full()
                    .bg(palette.selected)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph(icon, palette.icon).size(px(16.))),
            )
            .child(
                v_flex().flex_1().min_w(px(0.)).items_start().child(picker).child(
                    div()
                        .px(px(8.))
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(caption),
                ),
            )
            .children(role)
    }

    /// Who can open the link, and Copy link.
    fn render_foot(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let says = if self.busy {
            "Saving…".to_string()
        } else {
            rules::who_opens(&self.access, &self.sharer.org)
        };
        let copy = if self.has_link() {
            secondary(
                "page-share-copy",
                Some(if self.copied { Lucide::Check } else { Lucide::Link }),
                if self.copied { "Copied" } else { "Copy link" },
                palette,
            )
            .on_click(cx.listener(|this, _, _, cx| this.copy_link(cx)))
            .into_any_element()
        } else {
            ui::disabled_button("page-share-copy", "Copy link", palette).into_any_element()
        };
        h_flex()
            .flex_none()
            .px(px(16.))
            .py(px(12.))
            .gap(px(12.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(says),
            )
            .child(copy)
    }

    /// The page as a file this app saves, its source, and the other formats in the browser.
    fn render_export_tab(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let row = |id: &'static str, label: &'static str, detail: &'static str| {
            v_flex()
                .id(id)
                .px(px(10.))
                .py(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|style| style.bg(palette.menu_hover))
                .child(label)
                .child(div().text_size(px(12.)).text_color(palette.faint).child(detail))
        };
        let link = self.page.link.clone();
        v_flex()
            .px(px(6.))
            .pt(px(8.))
            .pb(px(12.))
            .child(
                row("page-export-html", "Standalone HTML", "Opens offline")
                    .on_click(cx.listener(|this, _, _, cx| this.export("html", cx))),
            )
            .child(
                row("page-export-svg", "SVG", "Shapes and text you can edit, for Figma")
                    .on_click(cx.listener(|this, _, _, cx| this.export("svg", cx))),
            )
            .child(
                row("page-export-copy-source", "Copy source", "The page as written")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_source(cx))),
            )
            .child(
                row(
                    "page-export-source",
                    "Download source",
                    "The page as written, as a file",
                )
                .on_click(cx.listener(|this, _, _, cx| this.download_source(cx))),
            )
            .when_some(link, |tab, link| {
                tab.child(
                    row(
                        "page-export-browser",
                        "PDF, PowerPoint, PNG or zip",
                        "Export them in your browser",
                    )
                    .on_click(move |_, _, cx| crate::external_link::open(&link, cx)),
                )
            })
            .children(self.note.clone().map(|note| {
                div()
                    .px(px(10.))
                    .pt(px(6.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(note)
            }))
            .into_any_element()
    }

    /// The gear's settings: which version readers see, and when the public link expires.
    fn render_settings(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = self.follows_latest();
        let locked = self.busy || !self.ready;
        let caption = if on {
            "Readers see each new version as you write it. Editors always write the latest.".to_string()
        } else {
            format!(
                "Readers see version {} only. Editors always write the latest.",
                self.access.pin.unwrap_or(1)
            )
        };
        let mut tabs = ui::tabs(palette).flex_wrap();
        for (value, label) in self.expiry_choices() {
            let picked = self.expiry == value;
            tabs = tabs.child(
                ui::tab(
                    SharedString::from(format!("page-share-expiry-{value}")),
                    label,
                    picked,
                    palette,
                )
                .when(!locked, |tab| {
                    tab.on_click(cx.listener(move |this, _, _, cx| this.set_expiry(value.clone(), cx)))
                }),
            );
        }
        v_flex()
            .px(px(16.))
            .pb(px(16.))
            .gap(px(14.))
            .child(
                h_flex()
                    .gap(px(12.))
                    .child(setting("Always show the latest version", caption, palette))
                    .child(
                        ui::switch("page-share-latest", on, locked, palette).when(!locked, |switch| {
                            switch.on_click(cx.listener(move |this, _, _, cx| this.set_follow_latest(!on, cx)))
                        }),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(8.))
                    .child(setting(
                        "Public link expires",
                        "For anyone with the link. A new expiry makes a new link.".into(),
                        palette,
                    ))
                    .child(tabs),
            )
            .children(problem_line(self.problem.as_deref(), palette))
            .into_any_element()
    }

    /// Loading rows, or the error with Retry.
    fn render_unready(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if self.busy {
            return div()
                .px(px(16.))
                .py(px(20.))
                .text_color(palette.faint)
                .child("Loading who has access…")
                .into_any_element();
        }
        v_flex()
            .px(px(16.))
            .py(px(16.))
            .gap(px(12.))
            .children(problem_line(
                Some(
                    self.problem
                        .as_deref()
                        .unwrap_or("Couldn't load sharing for this artifact."),
                ),
                palette,
            ))
            .child(
                secondary("page-share-retry", Some(Lucide::RotateCcw), "Retry", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
            )
            .into_any_element()
    }
}

/// A person's or a team's row: the avatar, the name and a second line. The caller adds what goes on the right.
fn person_row(id: SharedString, team: bool, name: &str, sub: &str, palette: Palette) -> Stateful<Div> {
    let avatar = div()
        .flex_none()
        .size(px(32.))
        .rounded_full()
        .bg(palette.selected)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .when(team, |avatar| {
            avatar.child(glyph(Lucide::Users, palette.icon).size(px(16.)))
        })
        .when(!team, |avatar| avatar.child(page_comment_rules::initials(name)));
    h_flex()
        .id(id)
        .min_h(px(48.))
        .px(px(4.))
        .gap(px(10.))
        .rounded(px(6.))
        .child(avatar)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(div().truncate().child(name.to_string()))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(sub.to_string()),
                ),
        )
}

/// A role and its menu: `choices`, then Remove access when `remove`. `pick` gets the role, or none to remove.
fn role_menu(
    id: SharedString,
    current: Role,
    choices: Vec<Role>,
    remove: bool,
    pick: impl Fn(Option<Role>, &mut App) + 'static,
) -> AnyElement {
    let pick = Rc::new(pick);
    Button::new(id)
        .label(current.label())
        .ghost()
        .compact()
        .dropdown_caret(true)
        .flex_none()
        .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
            for role in choices.iter().copied() {
                let pick = pick.clone();
                menu = menu.item(
                    PopupMenuItem::new(role.label())
                        .checked(role == current)
                        .on_click(move |_, _, cx| pick(Some(role), cx)),
                );
            }
            if remove {
                let pick = pick.clone();
                menu = menu
                    .separator()
                    .item(PopupMenuItem::new("Remove access").on_click(move |_, _, cx| pick(None, cx)));
            }
            menu
        })
        .into_any_element()
}

/// A small faint line above a group.
fn note(text: &'static str, palette: Palette) -> Div {
    div()
        .pt(px(12.))
        .pb(px(4.))
        .px(px(4.))
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text)
}

/// A setting's name and what it means.
fn setting(label: &'static str, caption: String, palette: Palette) -> Div {
    v_flex()
        .flex_1()
        .min_w(px(0.))
        .child(div().line_height(px(20.)).child(label))
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(palette.faint)
                .child(caption),
        )
}

fn problem_line(problem: Option<&str>, palette: Palette) -> Option<Div> {
    problem.map(|problem| {
        div()
            .pt(px(8.))
            .px(px(4.))
            .line_height(px(18.))
            .text_color(palette.destructive)
            .child(problem.to_string())
    })
}
