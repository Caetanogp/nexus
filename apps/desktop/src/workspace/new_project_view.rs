//! How New project looks (design `pag_efI7bKnKBTc3`, M4): the Add a project shell (520 wide, centred in the window, it
//! fades in and rises 8 px), a name, Acme or Only me, the repositories as chips with their picker, people and teams with
//! theirs, and a footer that is always there. While it saves, the footer names the step; a made project with a step
//! missing says what, with Retry for only that. Local mode adds a Folder field and its own footer.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::new_project::{DialogEvent, Load, NewProjectDialog, Picker};
use super::project_dialog::view::project_button;
use super::{glyph, status_glyph};
use crate::models::local_clone::CloneState;
use crate::models::project_create::{Access, LinkedRepo, Owner, Step, listed_in};
use crate::models::project_writes::StepState;
use crate::motion;
use crate::pages::PageId;
use crate::palette::Palette;
use crate::workspace::glass::FloatingGround;

/// A field's label: 12 px, quiet, with an optional word after it.
pub(super) fn label(text: &'static str, after: Option<&'static str>, palette: Palette) -> Div {
    h_flex()
        .mt(px(16.))
        .mb(px(6.))
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(palette.secondary)
        .child(text)
        .children(after.map(|after| div().text_color(palette.faint).child(after)))
}

/// One quiet line with its 12 px icon: why, or what.
pub(super) fn line(
    id: impl Into<ElementId>,
    icon: Lucide,
    color: Hsla,
    text: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .items_start()
        .gap(px(8.))
        .pt(px(6.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.muted)
        .child(div().pt(px(2.5)).child(glyph(icon, color).size(px(12.))))
        .child(div().flex_1().min_w(px(0.)).child(text.into()))
}

/// How far a dialog opened at `opened` has come in: 0 when it opens, 1 once `motion::UI_LONG` has passed, eased out.
/// It counts from the dialog's own open time, not from element state, so a frame that drops that state can't restart
/// the fade and leave the dialog faint.
pub(super) fn dialog_reveal(opened: std::time::Instant, now: std::time::Instant) -> f32 {
    let t = now.saturating_duration_since(opened).as_secs_f32() / motion::UI_LONG.as_secs_f32();
    if t >= 1. { 1. } else { motion::ease_out(t.max(0.)) }
}

/// The overlay and the panel every dialog of this kind uses; `width` is 520 for New project, 600 for Import. Centred
/// in the window. `reveal` (`dialog_reveal`) fades the overlay in and lifts the panel the last 8 px. The shell makes
/// the panel and lays its ground first, then `content`: on a see-through window the ground is frosted glass, a child
/// that must paint under the rest, or it blurs and tints the dialog's own text.
#[allow(clippy::too_many_arguments)]
pub(super) fn dialog_shell(
    id: &'static str,
    panel_id: &'static str,
    width: f32,
    palette: Palette,
    reveal: f32,
    window: &mut Window,
    on_away: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    content: impl IntoIterator<Item = AnyElement>,
) -> AnyElement {
    if reveal < 1. {
        window.request_animation_frame();
    }
    let panel = v_flex()
        .id(panel_id)
        .debug_selector(move || id.into())
        .occlude()
        .relative()
        .w(px(width))
        .max_w(relative(0.94))
        .max_h(relative(0.86))
        .rounded(px(16.))
        .floating_ground(16., palette.pop, false, &palette)
        .shadow(palette.pop_shadow(palette.border))
        .text_size(px(13.5))
        .text_color(palette.foreground)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(content);
    deferred(
        div()
            .id(SharedString::from(format!("{id}-overlay")))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(palette.scrim)
            .opacity(reveal)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, on_away)
            .child(panel.top(px(8. * (1. - reveal)))),
    )
    .with_priority(2)
    .into_any_element()
}

/// The dialog's title row: the title and Close, which alone takes `on_close` (off while it can't close).
pub(super) fn title_row(
    id: &'static str,
    title: impl Into<SharedString>,
    closable: bool,
    palette: Palette,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let close = div()
        .id(id)
        .debug_selector(move || id.into())
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .when(closable, |close| {
            close
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .on_click(on_close)
        })
        .when(!closable, |close| close.opacity(0.4))
        .child(glyph(Lucide::X, palette.icon));
    h_flex()
        .id(SharedString::from(format!("{id}-row")))
        .px(px(24.))
        .pt(px(20.))
        .pb(px(8.))
        .gap(px(16.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .child(title.into()),
        )
        .child(close)
}

/// A chip: a repository picked, or one being saved.
fn chip(
    id: impl Into<ElementId>,
    icon: Lucide,
    icon_color: Hsla,
    text: SharedString,
    failed: bool,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(26.))
        .pl(px(8.))
        .pr(px(6.))
        .gap(px(6.))
        .rounded(px(8.))
        .text_size(px(12.5))
        .when(!failed, |chip| chip.bg(palette.hover))
        .when(failed, |chip| chip.border_1().border_color(palette.status_failed))
        .child(status_glyph("mark", icon, icon_color, px(12.)))
        .child(text)
}

/// The segmented Acme | Only me.
fn segment(id: &'static str, icon: Lucide, text: SharedString, on: bool, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .h(px(28.))
        .px(px(12.))
        .gap(px(6.))
        .rounded(px(8.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if on { palette.foreground } else { palette.muted })
        .when(on, |segment| segment.bg(palette.selected))
        .when(!on, |segment| {
            segment
                .cursor_pointer()
                .hover(|style| style.text_color(palette.foreground))
        })
        .child(glyph(icon, if on { palette.foreground } else { palette.icon }).size(px(13.)))
        .child(text)
}

/// A picker's box under its field: its search, its rows, and a quiet foot.
pub(super) fn picker_box(
    id: &'static str,
    search: AnyElement,
    rows: Vec<AnyElement>,
    foot: Option<AnyElement>,
    palette: Palette,
) -> Stateful<Div> {
    v_flex()
        .id(id)
        .debug_selector(move || id.into())
        .mt(px(6.))
        .p(px(4.))
        .rounded(px(12.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.pop)
        .child(
            h_flex()
                .h(px(34.))
                .px(px(8.))
                .gap(px(8.))
                .mb(px(4.))
                .border_b_1()
                .border_color(palette.border)
                .child(glyph(Lucide::Search, palette.icon).size(px(14.)))
                .child(div().flex_1().min_w(px(0.)).child(search)),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-rows")))
                .debug_selector(move || format!("{id}-rows"))
                .max_h(px(220.))
                .overflow_y_scroll()
                // The list scrolls alone: a wheel over it never moves the dialog under it.
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .children(rows),
        )
        .children(foot.map(|foot| {
            div()
                .mt(px(4.))
                .px(px(8.))
                .pt(px(6.))
                .pb(px(4.))
                .border_t_1()
                .border_color(palette.border)
                .text_size(px(12.))
                .text_color(palette.faint)
                .child(foot)
        }))
}

/// A checkbox: filled with a check when on, faint when it can't be picked. On, it is the filled control's pair, as the
/// primary button: `primary` with a `primary_foreground` check. Both are solid; `background` is see-through on a
/// frosted window and lost the check against the fill.
pub(super) fn checkbox(on: bool, enabled: bool, palette: Palette) -> Div {
    div()
        .flex_none()
        .size(px(16.))
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(if on { palette.primary } else { palette.icon })
        .when(on, |box_| {
            box_.bg(palette.primary)
                .child(glyph(Lucide::Check, palette.primary_foreground).size(px(12.)))
        })
        .when(!enabled, |box_| box_.opacity(0.4))
}

/// A list row inside a picker.
pub(super) fn pick_row(id: impl Into<ElementId>, palette: Palette) -> Stateful<Div> {
    h_flex()
        .id(id)
        .min_h(px(36.))
        .px(px(8.))
        .gap(px(10.))
        .rounded(px(8.))
        .text_size(px(13.5))
        .hover(|style| style.bg(palette.hover))
}

/// A name and a quiet word after it on the same line ("Alice Admin  you", "platform  2 people"); the name gives way.
pub(super) fn name_with(name: SharedString, after: Option<SharedString>, palette: Palette) -> Div {
    h_flex()
        .flex_1()
        .min_w(px(0.))
        .gap(px(6.))
        .child(div().min_w(px(0.)).truncate().child(name))
        .children(after.map(|after| quiet_text(after, palette)))
}

pub(super) fn quiet_text(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .flex_none()
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text.into())
}

impl Render for NewProjectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        self.render_dialog(palette, window, cx)
    }
}

impl NewProjectDialog {
    fn render_dialog(&self, palette: Palette, window: &mut Window, cx: &Context<Self>) -> AnyElement {
        let reveal = dialog_reveal(self.opened, cx.background_executor().now());
        let creating = self.mode.read(cx).creating();
        let made = creating.and_then(|creating| creating.project.as_ref());
        let busy = creating.is_some_and(|creating| creating.busy());
        let title: SharedString = match made {
            Some(project) if !busy => format!("{} is made", project.name).into(),
            _ => "New project".into(),
        };
        let body = if made.is_some() && !busy {
            self.render_partial(palette, cx)
        } else {
            self.render_form(busy, palette, cx)
        };
        let content = [
            title_row(
                "new-project-close",
                title,
                !busy && !self.cloning(),
                palette,
                cx.listener(|this, _, window, cx| this.close(window, cx)),
            )
            .into_any_element(),
            div()
                .id("new-project-scroll")
                .overflow_y_scroll()
                .flex_1()
                .min_h(px(0.))
                .px(px(24.))
                .pb(px(20.))
                .child(body)
                .into_any_element(),
            self.render_footer(palette, cx),
        ];
        dialog_shell(
            "new-project",
            "new-project-panel",
            520.,
            palette,
            reveal,
            window,
            cx.listener(|this, _, window, cx| this.close(window, cx)),
            content,
        )
    }

    fn render_form(&self, busy: bool, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let creating = self.mode.read(cx).creating();
        let refused = creating.and_then(|creating| creating.refused.clone());
        // The name's refusal shows while the field still holds the refused name.
        let same_name = creating.is_some_and(|creating| creating.draft.name == self.name.read(cx).value().trim());
        let name_refused = refused
            .as_ref()
            .filter(|(_, name)| *name && same_name)
            .map(|(why, _)| why.clone());
        let other_refused = refused.filter(|(_, name)| !*name).map(|(why, _)| why);
        let personal_org = self.who.personal_org;
        let org = self.who.org.clone();
        let mut body = v_flex().when(busy, |body| body.opacity(0.6));
        body = body.child(label("Name", None, palette).mt(px(8.))).child(
            h_flex()
                .id("new-project-name")
                .h(px(36.))
                .px(px(10.))
                .rounded(px(10.))
                .border_1()
                .border_color(if name_refused.is_some() {
                    palette.status_failed
                } else {
                    palette.border
                })
                .bg(palette.background)
                .child(
                    div().flex_1().min_w(px(0.)).child(
                        Input::new(&self.name)
                            .appearance(false)
                            .disabled(busy || self.clones.is_some()),
                    ),
                ),
        );
        if let Some(why) = name_refused {
            body = body.child(
                line("new-project-name-error", Lucide::X, palette.status_failed, why, palette)
                    .debug_selector(|| "new-project-name-error".into()),
            );
        }
        // Local mode: the project is its folder (design L-FOLDER). It follows the name until Choose… picks another.
        if self.local(cx) {
            body = body
                .child(label("Folder", None, palette))
                .child(self.render_folder(busy, palette, cx));
            if let Some(why) = self.folder_error.clone() {
                body = body.child(
                    line(
                        "new-project-folder-error",
                        Lucide::X,
                        palette.status_failed,
                        why,
                        palette,
                    )
                    .debug_selector(|| "new-project-folder-error".into()),
                );
            }
        }
        if !personal_org {
            let company = self.owner == Owner::Company;
            body = body.child(label("Belongs to", None, palette)).child(
                h_flex()
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.background)
                    .w_auto()
                    .flex_none()
                    .child(
                        segment(
                            "new-project-company",
                            Lucide::Building,
                            org.clone().into(),
                            company,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.set_owner(Owner::Company, cx))),
                    )
                    .child(
                        segment(
                            "new-project-personal",
                            Lucide::User,
                            "Only me".into(),
                            !company,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.set_owner(Owner::Personal, cx))),
                    ),
            );
            if !company {
                body = body.child(
                    line(
                        "new-project-personal-line",
                        Lucide::Info,
                        palette.icon,
                        format!("Only you see a personal project. You can move it to {org} later; it can't move back."),
                        palette,
                    )
                    .debug_selector(|| "new-project-personal-line".into()),
                );
            }
        }
        body = body
            .child(label("Repositories", Some("optional"), palette))
            .child(self.render_repos(palette, cx));
        if self.owner == Owner::Company && !personal_org {
            body = body
                .child(self.render_people_label(palette, cx))
                .child(self.render_members(palette, cx));
        }
        if let Some(why) = other_refused {
            body = body.child(
                line("new-project-refused", Lucide::X, palette.status_failed, why, palette)
                    .debug_selector(|| "new-project-refused".into())
                    .pt(px(16.)),
            );
        }
        body.into_any_element()
    }

    /// Local mode's Folder field: the folder the project will be, home shown as `~`, and Choose… inside it.
    fn render_folder(&self, busy: bool, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let busy = busy || self.clones.is_some();
        let shown: SharedString = self
            .folder(cx)
            .map(|folder| crate::paths::shown(&folder))
            .unwrap_or_default()
            .into();
        h_flex()
            .id("new-project-folder")
            .debug_selector(|| "new-project-folder".into())
            .h(px(36.))
            .pl(px(10.))
            .pr(px(4.))
            .gap(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(if self.folder_error.is_some() {
                palette.status_failed
            } else {
                palette.border
            })
            .bg(palette.background)
            .child(glyph(Lucide::Folder, palette.icon).size(px(14.)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(palette.secondary)
                    .child(shown),
            )
            .child(
                div()
                    .id("new-project-folder-choose")
                    .debug_selector(|| "new-project-folder-choose".into())
                    .flex_none()
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(palette.border)
                    .text_size(px(12.5))
                    .when(busy, |button| button.opacity(0.4))
                    .when(!busy, |button| {
                        button
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.hover))
                            .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)))
                    })
                    .child("Choose…"),
            )
            .into_any_element()
    }

    fn render_repos(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let linked = match &self.linked {
            Load::Ready(linked) => linked,
            Load::Loading => {
                return quiet_text(format!("Reading {}'s repositories…", self.who.org.clone()), palette)
                    .into_any_element();
            }
            Load::Failed(why) => {
                return line(
                    "new-project-repos-failed",
                    Lucide::X,
                    palette.status_failed,
                    why.clone(),
                    palette,
                )
                .into_any_element();
            }
        };
        if linked.is_empty() {
            return self.render_no_linked_repos(palette, cx);
        }
        let open = self.picker == Some(Picker::Repos);
        let cloning = self.clones.is_some();
        let chips = h_flex()
            .flex_wrap()
            .gap(px(6.))
            .children(self.repos.iter().map(|repo| {
                let picked = repo.clone();
                // Once the clones start (Local mode), each chip marks its clone and can't be taken off.
                let state = self.clone_state(&repo.key);
                let (icon, color) = state.map_or((Lucide::GitBranch, palette.icon), |state| {
                    super::new_project_clone_view::clone_look(state, palette)
                });
                let selector = format!("new-project-chip-{}", repo.key);
                chip(
                    SharedString::from(selector.clone()),
                    icon,
                    color,
                    super::new_project_clone_view::clone_text(&repo.full_name, state),
                    matches!(state, Some(CloneState::Failed(_))),
                    palette,
                )
                .debug_selector(move || selector.clone())
                .when(state.is_none(), |chip| {
                    chip.child(
                        div()
                            .id(SharedString::from(format!("new-project-chip-x-{}", repo.key)))
                            .cursor_pointer()
                            .child(glyph(Lucide::X, palette.icon).size(px(12.)))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_repo(picked.clone(), cx))),
                    )
                })
            }))
            .when(!cloning, |chips| {
                chips.child(
                    chip(
                        "new-project-add-repo",
                        Lucide::Plus,
                        palette.icon,
                        "Add".into(),
                        false,
                        palette,
                    )
                    .debug_selector(|| "new-project-add-repo".into())
                    .cursor_pointer()
                    .when(open, |chip| chip.bg(palette.selected))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_picker(Picker::Repos, window, cx))),
                )
            });
        // The chips and the picker are one field: a press anywhere else closes the picker.
        let mut repos = v_flex()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_picker(Picker::Repos, cx)))
            .child(chips)
            .children(self.render_clone_failures(palette));
        if open {
            let query = self.search.read(cx).value().to_lowercase();
            let projects = self
                .mode
                .read(cx)
                .gateway_projects()
                .map(|listed| listed.projects.as_slice())
                .unwrap_or_default();
            let mut rows: Vec<AnyElement> = Vec::new();
            if self.github_unknown() {
                rows.push(
                    line(
                        "new-project-github-unknown",
                        Lucide::Info,
                        palette.icon,
                        if self.github_waiting {
                            "Waiting for GitHub in your browser…"
                        } else {
                            "Connect GitHub to see which ones you can read."
                        },
                        palette,
                    )
                    .debug_selector(|| "new-project-github-unknown".into())
                    .px(px(8.))
                    .pb(px(4.))
                    .when(!self.github_waiting, |row| {
                        row.child(
                            div()
                                .id("new-project-github-connect")
                                .text_color(palette.foreground)
                                .cursor_pointer()
                                .child("Connect")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::ConnectGithub))),
                        )
                    })
                    .into_any_element(),
                );
            }
            rows.extend(
                linked
                    .iter()
                    .filter(|repo| query.is_empty() || repo.full_name.to_lowercase().contains(&query))
                    .map(|repo| self.render_repo_row(repo, projects, palette, cx)),
            );
            if rows.is_empty() {
                rows.push(
                    quiet_text("No repository matches.", palette)
                        .px(px(8.))
                        .py(px(8.))
                        .into_any_element(),
                );
            }
            let foot = format!(
                "The repositories {} linked with the Nexus GitHub App.",
                self.who.org.clone()
            );
            repos = repos.child(picker_box(
                "new-project-repo-picker",
                Input::new(&self.search).appearance(false).into_any_element(),
                rows,
                Some(div().child(foot).into_any_element()),
                palette,
            ));
        }
        repos.into_any_element()
    }

    fn render_repo_row(
        &self,
        repo: &LinkedRepo,
        projects: &[crate::models::project_store::ProjectSummary],
        palette: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let access = self.repo_access(&repo.full_name);
        let readable = access != Access::Unreadable;
        let picked = self.picked_repo(&repo.key);
        let elsewhere = listed_in(projects, &repo.full_name);
        let pick = repo.clone();
        let mut row = pick_row(SharedString::from(format!("new-project-repo-{}", repo.key)), palette)
            .child(checkbox(picked, readable, palette))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .when(!readable, |name| name.text_color(palette.faint))
                    .child(repo.full_name.clone()),
            )
            .when(repo.private, |row| {
                row.child(glyph(Lucide::Lock, palette.icon).size(px(12.)))
            });
        row = if !readable {
            let why = format!(
                "Your GitHub account can't read {}. Ask an owner of {} on GitHub for access.",
                repo.full_name,
                repo.full_name.split('/').next().unwrap_or_default()
            );
            row.debug_selector(|| "new-project-repo-unreadable".into())
                .child(
                    h_flex()
                        .gap(px(4.))
                        .child(glyph(Lucide::Ban, palette.icon).size(px(12.)))
                        .child(quiet_text("No access on GitHub", palette)),
                )
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(why.clone()).build(window, cx))
        } else {
            row.cursor_pointer()
                .children((!elsewhere.is_empty()).then(|| quiet_text(format!("In {}", elsewhere.join(", ")), palette)))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_repo(pick.clone(), cx)))
        };
        row.into_any_element()
    }

    /// The organization has linked no repositories: an admin is sent to Settings › Repositories; a member is told who
    /// to ask. The project can still be made.
    fn render_no_linked_repos(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let org = self.who.org.clone();
        let admin = self.who.admin;
        v_flex()
            .id("new-project-no-repos")
            .debug_selector(|| "new-project-no-repos".into())
            .gap(px(2.))
            .px(px(16.))
            .py(px(16.))
            .rounded(px(12.))
            .border_1()
            .border_color(palette.border)
            .text_size(px(13.))
            .text_color(palette.muted)
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.foreground)
                    .child(format!("{org} has no linked repositories yet")),
            )
            .child(if admin {
                "An admin links them with the Nexus GitHub App, in Settings › Repositories.".to_string()
            } else {
                format!("Ask an admin of {org} to link them with the Nexus GitHub App.")
            })
            .when(admin, |block| {
                block.child(
                    div().pt(px(10.)).child(
                        project_button(
                            "new-project-open-repositories",
                            "Open Repositories",
                            false,
                            true,
                            palette,
                        )
                        .h(px(28.))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_settings(PageId::Repositories, window, cx)),
                        ),
                    ),
                )
            })
            .into_any_element()
    }

    /// A made project with a step missing: what saved, what didn't and why.
    fn render_partial(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let Some(creating) = self.mode.read(cx).creating() else {
            return div().into_any_element();
        };
        let mut body = v_flex().debug_selector(|| "new-project-partial".into()).child(
            quiet_text(
                "One part didn't save. The project stays; Retry finishes only what's missing.",
                palette,
            )
            .pt(px(4.)),
        );
        let repos: Vec<_> = creating
            .writes
            .iter()
            .filter(|write| matches!(write.step, Step::Repo(_)))
            .collect();
        if !repos.is_empty() {
            body = body
                .child(label("Repositories", None, palette))
                .child(h_flex().flex_wrap().gap(px(6.)).children(repos.iter().map(|write| {
                    let Step::Repo(repo) = &write.step else { unreachable!() };
                    let failed = matches!(write.state, StepState::Failed(_));
                    let (icon, color) = state_icon(&write.state, palette);
                    chip(
                        SharedString::from(format!("new-project-saved-{}", repo.key)),
                        icon,
                        color,
                        repo.full_name.clone().into(),
                        failed,
                        palette,
                    )
                })));
            for write in &repos {
                if let StepState::Failed(why) = &write.state {
                    body = body.child(line(
                        SharedString::from(format!("new-project-why-{}", write.key)),
                        Lucide::X,
                        palette.status_failed,
                        why.clone(),
                        palette,
                    ));
                }
            }
        }
        let members: Vec<_> = creating
            .writes
            .iter()
            .filter(|write| matches!(write.step, Step::Member(_)))
            .collect();
        if !members.is_empty() {
            body = body.child(label("People and teams", None, palette));
            for write in members {
                let Step::Member(member) = &write.step else { continue };
                let (icon, color) = state_icon(&write.state, palette);
                body = body.child(
                    pick_row(
                        SharedString::from(format!("new-project-saved-member-{}", member.who.id)),
                        palette,
                    )
                    .child(avatar(
                        &member.who.name,
                        member.who.subject == crate::models::project_create::Subject::Team,
                        palette,
                    ))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(member.who.name.clone()))
                    .child(status_glyph("mark", icon, color, px(12.)))
                    .child(quiet_text(member.role.label(), palette)),
                );
                if let StepState::Failed(why) = &write.state {
                    body = body.child(line(
                        SharedString::from(format!("new-project-why-{}", write.key)),
                        Lucide::X,
                        palette.status_failed,
                        why.clone(),
                        palette,
                    ));
                }
            }
        }

        body.into_any_element()
    }

    fn render_footer(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        if let Some(reason) = self.local_reason(cx) {
            return self.render_local_footer(reason, palette, cx);
        }
        let creating = self.mode.read(cx).creating();
        let busy = creating.is_some_and(|creating| creating.busy());
        let made = creating.is_some_and(|creating| creating.project.is_some());
        let offline = self.mode.read(cx).offline();
        let note: Option<(Lucide, SharedString)> =
            if let Some(progress) = creating.and_then(|creating| creating.progress()) {
                Some((Lucide::LoaderCircle, progress.into()))
            } else if offline {
                Some((
                    Lucide::CloudOff,
                    "You're offline. Create waits until Nexus reconnects.".into(),
                ))
            } else if made {
                None
            } else if self.owner == Owner::Company && !self.who.personal_org {
                Some((
                    Lucide::Info,
                    "Members see its sessions. GitHub still decides who reads each repo.".into(),
                ))
            } else {
                None
            };
        let mut footer = h_flex()
            .px(px(24.))
            .py(px(16.))
            .gap(px(8.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                h_flex()
                    .id("new-project-note")
                    .debug_selector(|| "new-project-note".into())
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(8.))
                    .items_start()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(palette.faint)
                    .children(note.map(|(icon, text)| {
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(8.))
                            .items_start()
                            .child(
                                div()
                                    .pt(px(2.5))
                                    .child(status_glyph("mark", icon, palette.icon, px(12.))),
                            )
                            .child(div().flex_1().min_w(px(0.)).child(text))
                    })),
            );
        if made && !busy {
            let missing = creating.map(|creating| creating.missing().len()).unwrap_or(0);
            footer = footer
                .child(
                    project_button("new-project-open", "Open project", false, true, palette)
                        .on_click(cx.listener(|this, _, window, cx| this.open_partial(window, cx))),
                )
                .child({
                    let enabled = !offline && missing > 0;
                    let label: &'static str = match missing {
                        1 => "Retry 1",
                        2 => "Retry 2",
                        3 => "Retry 3",
                        _ => "Retry",
                    };
                    project_button("new-project-retry", label, true, enabled, palette).when(enabled, |button| {
                        button.on_click(
                            cx.listener(|this, _, _, cx| this.mode.update(cx, |mode, cx| mode.retry_create(cx))),
                        )
                    })
                });
        } else {
            let can_create = self.blocked(cx).is_none();
            footer = footer
                .child(
                    project_button("new-project-cancel", "Cancel", false, !busy, palette).when(!busy, |button| {
                        button.on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                    }),
                )
                .child(
                    project_button(
                        "new-project-create",
                        if busy { "Creating…" } else { "Create project" },
                        true,
                        can_create,
                        palette,
                    )
                    .when(can_create, |button| {
                        button.on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                    }),
                );
        }
        footer.into_any_element()
    }

    /// Local mode's footer (design `pag_efI7bKnKBTc3`, L-DEFAULT): the unavailable line and what a plain project keeps,
    /// then Cancel, "Make it on this computer", and Create greyed as other unavailable parts are.
    fn render_local_footer(&self, reason: SharedString, palette: Palette, cx: &Context<Self>) -> AnyElement {
        if let Some(clones) = &self.clones {
            return self.render_clone_footer(clones, palette, cx);
        }
        let here = self.can_make_here(cx);
        let note: SharedString = format!(
            "{reason} On this computer a project is its folder, with its repositories cloned into it. People wait for \
             cloud projects."
        )
        .into();
        v_flex()
            .px(px(24.))
            .py(px(16.))
            .gap(px(12.))
            .border_t_1()
            .border_color(palette.border)
            .child(
                h_flex()
                    .id("new-project-note")
                    .debug_selector(|| "new-project-note".into())
                    .gap(px(8.))
                    .items_start()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(palette.faint)
                    .child(div().pt(px(2.5)).child(glyph(Lucide::Info, palette.icon).size(px(12.))))
                    .child(div().flex_1().min_w(px(0.)).child(note)),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        project_button("new-project-cancel", "Cancel", false, true, palette)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        project_button("new-project-here", "Make it on this computer", false, here, palette)
                            .when(here, |button| {
                                button.on_click(cx.listener(|this, _, _, cx| this.make_here(cx)))
                            }),
                    )
                    .child(
                        project_button("new-project-create", "Create project", true, true, palette)
                            .opacity(super::projects_mode::UNAVAILABLE)
                            .cursor_default(),
                    ),
            )
            .into_any_element()
    }
}

/// A step's mark: done, working, waiting or failed.
fn state_icon(state: &StepState, palette: Palette) -> (Lucide, Hsla) {
    match state {
        StepState::Done => (Lucide::Check, palette.status_running),
        StepState::Running => (Lucide::LoaderCircle, palette.muted),
        StepState::Waiting => (Lucide::Circle, palette.faint),
        StepState::Failed(_) => (Lucide::X, palette.status_failed),
    }
}

/// A person's initials, or a team's icon, in a 20 px square.
pub(super) fn avatar(name: &str, team: bool, palette: Palette) -> Div {
    let initials: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    div()
        .flex_none()
        .size(px(20.))
        .rounded(px(6.))
        .bg(palette.selected)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_family(crate::pages::ui::MONO)
        .text_color(palette.secondary)
        .when(team, |avatar| {
            avatar.child(glyph(Lucide::Users, palette.icon).size(px(12.)))
        })
        .when(!team, |avatar| avatar.child(initials))
}
