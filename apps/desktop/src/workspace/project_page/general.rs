//! The General tab (design `pag_8x0WthVvlrT8`, boards S2 and S6): the project's name, its repositories with the
//! branch new work starts from, whom it belongs to, and Delete project. Each change saves on its own: Enter or a click
//! away for the name, with a quiet Saved mark; the row's own action for a repository. A member reads it all with the
//! controls off, under one line that says why.

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::{glyph, status_glyph};
use super::view::{failure, info_line, list, small_button};
use super::{Dialog, Menu, ProjectPage, Target};
use crate::models::project_create::Subject;
use crate::models::project_repo_base::shown_base;
use crate::models::project_repo_edit::{RepoChange, addable};
use crate::models::project_store::Kind;
use crate::motion;
use crate::palette::Palette;

/// How long the Saved mark stays before it fades out.
const SAVED_STAY: Duration = Duration::from_secs(2);

/// The Saved mark's opacity `since` the project took the name (board M1): it fades in, stays, then fades out. None
/// once gone.
pub(super) fn saved_opacity(since: Duration) -> Option<f32> {
    let fade_in = motion::UI;
    let gone = SAVED_STAY + motion::UI_EXIT;
    if since < fade_in {
        Some(since.as_secs_f32() / fade_in.as_secs_f32())
    } else if since < SAVED_STAY {
        Some(1.)
    } else if since < gone {
        Some(1. - (since - SAVED_STAY).as_secs_f32() / motion::UI_EXIT.as_secs_f32())
    } else {
        None
    }
}

/// A section's head: its name in medium weight, a quiet count or line after it, and its action at the right.
pub(super) fn section_head(title: &str, after: Option<String>, action: Option<AnyElement>, palette: Palette) -> Div {
    h_flex()
        .gap(px(8.))
        .mb(px(8.))
        .text_size(px(13.))
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.strong)
                .child(title.to_string()),
        )
        .children(after.map(|after| div().text_color(palette.faint).child(after)))
        .child(div().flex_1())
        .children(action)
}

/// A section: its head, an optional line on why it matters, and its body.
pub(super) fn section(head: Div, why: Option<&str>, body: impl IntoElement, palette: Palette) -> Div {
    v_flex()
        .mb(px(24.))
        .child(head)
        .children(why.map(|why| {
            div()
                .mb(px(8.))
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(palette.muted)
                .child(why.to_string())
        }))
        .child(body)
}

/// A card row: its icon, a name over an optional quiet line, and what sits at its right.
pub(super) fn card_row(
    id: impl Into<SharedString>,
    icon: Lucide,
    name: impl Into<SharedString>,
    detail: Option<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let name: SharedString = name.into();
    h_flex()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .min_h(px(44.))
        .px(px(12.))
        .py(px(8.))
        .gap(px(10.))
        .text_size(px(13.))
        .child(status_glyph("mark", icon, palette.icon, px(16.)))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(div().truncate().text_color(palette.foreground).child(name))
                .children(detail.map(|detail| {
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(detail)
                })),
        )
}

/// A small square button with one icon.
pub(super) fn icon_button(id: impl Into<SharedString>, icon: Lucide, enabled: bool, palette: Palette) -> Stateful<Div> {
    let id: SharedString = id.into();
    let button = div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .flex_none()
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::tokens::radius::CONTROL))
        .child(glyph(icon, palette.icon).size(px(14.)));
    if enabled {
        button.cursor_pointer().hover(|style| style.bg(palette.hover))
    } else {
        button.opacity(0.4)
    }
}

impl ProjectPage {
    pub(super) fn render_general(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let local = matches!(self.target, Target::Local { .. });
        let admin = local || self.admin(cx);
        let writes_on = local || self.mode.read(cx).writes_on();
        let mut column = v_flex().max_w(px(super::view::COLUMN));
        if !admin {
            column = column.child(info_line(
                "project-general-lock",
                Lucide::Lock,
                "Only a project admin can change these. This computer's settings are yours.",
                None,
                None,
                palette,
            ));
        }
        column = column.child(self.render_name(admin && writes_on, palette, window, cx));
        if !local {
            column = column
                .child(self.render_repos(admin, writes_on, palette, cx))
                .child(self.render_belongs(admin, palette, cx));
            if let Some(memory) = self.render_memory(palette, cx) {
                column = column.child(memory);
            }
            if admin {
                column = column.child(self.render_delete(writes_on, palette, cx));
            }
        }
        column.into_any_element()
    }

    fn render_name(&mut self, editable: bool, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let why = match &self.target {
            Target::Local { .. } => "Only this computer's list shows it. The folder keeps its own name.".to_string(),
            Target::Gateway { .. } if self.personal(cx) => "Only you see it.".to_string(),
            Target::Gateway { .. } => format!("Everyone in {} sees it.", self.org),
        };
        let saved = self.name_saved(cx);
        if saved.is_some() {
            window.request_animation_frame();
        }
        let error = self.gateway_id().and_then(|id| self.mode.read(cx).error_of(id));
        let field: AnyElement = if editable {
            div()
                .debug_selector(|| "project-general-name".into())
                .flex_1()
                .child(Input::new(&self.name_field))
                .into_any_element()
        } else {
            div()
                .debug_selector(|| "project-general-name-read".into())
                .flex_1()
                .px(px(10.))
                .h(px(34.))
                .flex()
                .items_center()
                .rounded(px(crate::tokens::radius::CONTROL))
                .border_1()
                .border_color(palette.border)
                .text_color(palette.muted)
                .child(self.name(cx))
                .into_any_element()
        };
        let mark = saved.map(|opacity| {
            h_flex()
                .debug_selector(|| "project-general-saved".into())
                .flex_none()
                .gap(px(4.))
                .text_size(px(12.))
                .text_color(palette.muted)
                .opacity(opacity)
                .child(glyph(Lucide::Check, palette.icon).size(px(14.)))
                .child("Saved")
        });
        let body = v_flex()
            .child(h_flex().gap(px(10.)).child(field).children(mark))
            .children(error.map(|error| {
                div()
                    .debug_selector(|| "project-general-name-error".into())
                    .mt(px(6.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(error)
            }));
        section(
            section_head("Name", None, None, palette),
            editable.then_some(why.as_str()),
            body,
            palette,
        )
    }

    fn render_repos(&self, admin: bool, writes_on: bool, palette: Palette, cx: &mut Context<Self>) -> Div {
        let Some(project) = self.project(cx) else {
            return div();
        };
        let id = project.id.clone();
        let mode = self.mode.read(cx);
        let change = mode.repo_change(&id).cloned();
        let line = mode.repo_line(&id).map(str::to_string);
        let saved = mode.page(&id).map(|page| page.writes.bases.clone()).unwrap_or_default();
        let can = admin && writes_on && change.is_none();
        let add = admin.then(|| {
            let open = self.menu == Some(Menu::AddRepo);
            small_button(
                "project-repos-add",
                Some(Lucide::Plus),
                "Add repository",
                false,
                can,
                palette,
            )
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(can, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::AddRepo, cx)))
            })
            .when(open, |button| button.child(self.add_repo_menu(&project, palette, cx)))
            .into_any_element()
        });
        let count = project.repos.len();
        let mut rows: Vec<AnyElement> = project
            .repos
            .iter()
            .enumerate()
            .map(|(ix, repo)| {
                let base = shown_base(repo, &saved).unwrap_or_else(|| "Default branch".into());
                let removing = change == Some(RepoChange::Removing(repo.full_name.clone()));
                let editable = can && repo.repo_key.is_some();
                let mut row = card_row(
                    SharedString::from(format!("project-repo-{ix}")),
                    Lucide::GitBranch,
                    repo.full_name.clone(),
                    removing.then(|| "Removing…".into()),
                    palette,
                );
                let branch = h_flex()
                    .id(("project-repo-branch", ix))
                    .debug_selector(move || format!("project-repo-branch-{ix}"))
                    .flex_none()
                    .h(px(26.))
                    .px(px(8.))
                    .gap(px(4.))
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(base);
                row = row.child(if editable {
                    let repo = repo.clone();
                    branch
                        .border_1()
                        .border_color(palette.border)
                        .cursor_pointer()
                        .hover(|style| style.bg(palette.hover))
                        .child(glyph(Lucide::ChevronDown, palette.icon).size(px(12.)))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_base(repo.clone(), window, cx)))
                        .into_any_element()
                } else {
                    branch.into_any_element()
                });
                if admin {
                    let repo = repo.clone();
                    row = row.child(
                        icon_button(format!("project-repo-remove-{ix}"), Lucide::X, editable, palette).when(
                            editable,
                            |button| {
                                button.on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_dialog(Dialog::RemoveRepo(repo.clone()), cx)
                                }))
                            },
                        ),
                    );
                }
                row.into_any_element()
            })
            .collect();
        if let Some(RepoChange::Adding(name)) = &change {
            rows.push(
                card_row(
                    "project-repo-adding",
                    Lucide::LoaderCircle,
                    name.clone(),
                    Some("Adding…".into()),
                    palette,
                )
                .into_any_element(),
            );
        }
        let mut body = v_flex();
        if let Some(line) = line {
            let (bold, rest) = line
                .split_once(". ")
                .map_or((line.clone(), String::new()), |(a, b)| (format!("{a}."), b.to_string()));
            body = body.child(failure("project-repos-refused", bold, rest, None, palette));
        }
        body = if rows.is_empty() {
            body.child(
                div()
                    .debug_selector(|| "project-repos-empty".into())
                    .text_size(px(12.5))
                    .text_color(palette.faint)
                    .child("No repositories yet. Sessions start in an empty folder."),
            )
        } else {
            body.child(list(rows, palette))
        };
        section(
            section_head("Repositories", (count > 0).then(|| count.to_string()), add, palette),
            admin.then_some("Sessions in this project work on these. The branch is where new work starts."),
            body,
            palette,
        )
    }

    /// Add repository's list: the organization's linked repositories the project does not have.
    fn add_repo_menu(
        &self,
        project: &crate::models::project_store::ProjectSummary,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mode = self.mode.read(cx);
        let mut menu = super::super::code_dock::menu_box("project-repos-menu", 280., palette)
            .debug_selector(|| "project-repos-menu".into())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        match mode.linked_for_offer() {
            Some(Some(linked)) => {
                let choices = addable(linked, project);
                if choices.is_empty() {
                    menu = menu.child(menu_note(
                        format!(
                            "Every repository linked to {} is in it. Link more in GitHub settings.",
                            self.org
                        ),
                        palette,
                    ));
                }
                for (ix, repo) in choices.into_iter().enumerate() {
                    let repo = repo.clone();
                    let label = repo.full_name.clone();
                    menu = menu.child(
                        div().id(("project-repos-pick", ix)).child(
                            super::super::sidebar::menu_row("project-repos-pick", Lucide::GitBranch, label, palette)
                                .debug_selector(move || format!("project-repos-pick-{ix}"))
                                .on_click(cx.listener(move |this, _, _, cx| this.add_repo(repo.clone(), cx))),
                        ),
                    );
                }
            }
            Some(None) => menu = menu.child(menu_note("Reading the linked repositories…".into(), palette)),
            None => menu = menu.child(menu_note("The linked repositories didn't load.".into(), palette)),
        }
        div()
            .absolute()
            .top(px(30.))
            .right_0()
            .child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    fn render_belongs(&self, admin: bool, palette: Palette, cx: &mut Context<Self>) -> Div {
        let personal = self.project(cx).is_some_and(|project| project.kind == Kind::Personal);
        let (name, detail) = if personal {
            (
                "Only you".to_string(),
                "A personal project: nobody else sees it.".to_string(),
            )
        } else {
            let rows = self
                .gateway_id()
                .and_then(|id| self.mode.read(cx).page(id))
                .and_then(|page| page.members.value.clone());
            let detail = rows.map(|rows| {
                let teams = rows.iter().filter(|row| row.subject == Subject::Team).count();
                let people = rows.len() - teams;
                let mut text = match (people, teams) {
                    (1, 0) => "1 member.".to_string(),
                    (n, 0) => format!("{n} members."),
                    (n, 1) => format!("{n} {} and 1 team.", if n == 1 { "member" } else { "members" }),
                    (n, t) => format!("{n} {} and {t} teams.", if n == 1 { "member" } else { "members" }),
                };
                if admin {
                    text = text.replace('.', ". Change them in Members.");
                }
                text
            });
            (self.org.clone(), detail.unwrap_or_default())
        };
        let row = card_row(
            "project-general-belongs",
            if personal { Lucide::User } else { Lucide::Users },
            name,
            (!detail.is_empty()).then(|| detail.into()),
            palette,
        );
        section(
            section_head("Belongs to", None, None, palette),
            None,
            list(vec![row.into_any_element()], palette),
            palette,
        )
    }

    fn render_delete(&self, writes_on: bool, palette: Palette, cx: &mut Context<Self>) -> Div {
        let can = writes_on && self.project(cx).is_some();
        let gone = if self.personal(cx) {
            "Gone from your projects. Sessions on each computer stay.".to_string()
        } else {
            format!("Gone for everyone in {}. Sessions on each computer stay.", self.org)
        };
        let button = h_flex()
            .id("project-general-delete")
            .debug_selector(|| "project-general-delete".into())
            .flex_none()
            .h(px(28.))
            .px(px(12.))
            .rounded_full()
            .border_1()
            .border_color(palette.destructive.opacity(0.5))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.destructive)
            .child("Delete project…");
        let button = if can {
            button
                .cursor_pointer()
                .hover(|style| style.bg(palette.destructive.opacity(0.08)))
                .on_click(cx.listener(|this, _, _, cx| this.delete_project(cx)))
        } else {
            button.opacity(0.4)
        };
        h_flex()
            .debug_selector(|| "project-general-danger".into())
            .mt(px(8.))
            .px(px(14.))
            .py(px(12.))
            .gap(px(16.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .border_1()
            .border_color(palette.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .child("Delete project"),
                    )
                    .child(gone),
            )
            .child(button)
    }
}

/// A quiet line in a menu.
fn menu_note(text: String, palette: Palette) -> Div {
    div()
        .px(px(8.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(palette.faint)
        .child(text)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{SAVED_STAY, saved_opacity};
    use crate::motion;

    #[::core::prelude::v1::test]
    fn the_saved_mark_fades_in_stays_and_fades_out() {
        assert_eq!(saved_opacity(Duration::ZERO), Some(0.));
        assert_eq!(saved_opacity(motion::UI), Some(1.));
        assert_eq!(saved_opacity(Duration::from_millis(1500)), Some(1.));
        let leaving = saved_opacity(SAVED_STAY + motion::UI_EXIT / 2).unwrap();
        assert!(leaving > 0. && leaving < 1., "{leaving}");
        assert_eq!(saved_opacity(SAVED_STAY + motion::UI_EXIT), None);
    }
}
