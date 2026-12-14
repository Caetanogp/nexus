//! The page's dialogs, in New project's shell (`new_project_view::dialog_shell`): add a secret, replace one, and the
//! confirms for deleting a secret and removing a member (boards SEC-ADD, SEC-REPLACE, SEC-DELETE, SEC-FAILED,
//! MEM-REMOVE). A secret's value field never echoes, and it is cleared when Save sends it or the save fails.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::new_project_view::{dialog_reveal, dialog_shell, title_row};
use super::view::{failure, rich};
use super::{Dialog, ProjectPage};
use crate::models::project_part_writes::SecretSave;
use crate::models::project_parts_parse::secret_name_ok;
use crate::models::project_repo_base::typed_base;
use crate::palette::Palette;

impl ProjectPage {
    pub(super) fn render_dialog(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let project = self.name(cx);
        let (save, base_save, writes_on) = {
            let mode = self.mode.read(cx);
            let page = self.gateway_id().and_then(|id| mode.page(id));
            (
                page.map(|page| page.writes.secret_save.clone()).unwrap_or_default(),
                page.map(|page| page.writes.base_save.clone()).unwrap_or_default(),
                mode.writes_on(),
            )
        };
        // A saved secret or base closes its dialog.
        if (save == SecretSave::Saved && matches!(dialog, Dialog::AddSecret { .. } | Dialog::Replace { .. }))
            || (base_save == SecretSave::Saved && matches!(dialog, Dialog::Base { .. }))
        {
            cx.defer_in(window, |this, _, cx| this.close_dialog(cx));
        }
        let saving = save == SecretSave::Saving;
        let reveal = dialog_reveal(self.dialog_opened, cx.background_executor().now());
        let away = cx.listener(|this, _, _, cx| this.close_dialog(cx));
        let content: Vec<AnyElement> = match dialog {
            Dialog::AddSecret { name, value } => {
                let typed = name.read(cx).value().trim().to_string();
                let bad_name = !typed.is_empty() && !secret_name_ok(&typed);
                let failed = match &save {
                    SecretSave::Failed(line) => Some(line.clone()),
                    _ => None,
                };
                let ready = self.secret_draft(cx).is_some() && writes_on && !saving;
                let mut body = v_flex()
                    .child(label("Name"))
                    .child(field(name, bad_name, true, palette))
                    .children(bad_name.then(|| hint("Use upper case letters, digits and _.", palette)))
                    .child(label("Value"))
                    .child(field(value, failed.is_some(), true, palette));
                if let Some(line) = failed {
                    body = body.child(div().mt(px(12.)).child(failed_line(&line, palette)));
                }
                vec![
                    title_row(
                        "project-secret-dialog-close",
                        format!("Add a secret to {project}"),
                        !saving,
                        palette,
                        cx.listener(|this, _, _, cx| this.close_dialog(cx)),
                    )
                    .into_any_element(),
                    dialog_body(body, palette),
                    footer(
                        Some("Sealed when you save. Sessions get it; no one can read it back."),
                        "Save",
                        ready,
                        false,
                        palette,
                        cx.listener(|this, _, window, cx| this.save_secret(window, cx)),
                        cx,
                    ),
                ]
            }
            Dialog::Replace { name, value } => {
                let failed = match &save {
                    SecretSave::Failed(line) => Some(line.clone()),
                    _ => None,
                };
                let secret = self
                    .gateway_id()
                    .and_then(|id| self.mode.read(cx).page(id))
                    .and_then(|page| page.secrets.value.as_ref())
                    .and_then(|secrets| secrets.iter().find(|secret| &secret.name == name))
                    .cloned();
                let changed = secret
                    .map(|secret| {
                        let by = secret.updated_by.as_deref().map(|by| self.person_name(by, cx));
                        let at = secret.updated_at.as_deref().map(super::view::when);
                        match (by, at) {
                            (Some(by), Some(at)) => format!("Changed by {by}, {at}. "),
                            (Some(by), None) => format!("Changed by {by}. "),
                            _ => String::new(),
                        }
                    })
                    .unwrap_or_default();
                let ready = self.secret_draft(cx).is_some() && writes_on && !saving;
                let mut body = v_flex()
                    .child(label("New value"))
                    .child(field(value, failed.is_some(), true, palette))
                    .child(
                        div()
                            .mt(px(10.))
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(palette.muted)
                            .child(format!(
                                "{changed}Running sessions keep the old value; new ones get this."
                            )),
                    );
                if let Some(line) = failed {
                    body = body.child(div().mt(px(12.)).child(failed_line(&line, palette)));
                }
                vec![
                    title_row(
                        "project-secret-dialog-close",
                        format!("Replace {name}"),
                        !saving,
                        palette,
                        cx.listener(|this, _, _, cx| this.close_dialog(cx)),
                    )
                    .into_any_element(),
                    dialog_body(body, palette),
                    footer(
                        None,
                        "Replace",
                        ready,
                        false,
                        palette,
                        cx.listener(|this, _, window, cx| this.save_secret(window, cx)),
                        cx,
                    ),
                ]
            }
            Dialog::DeleteSecret(name) => {
                let secret = name.clone();
                confirm(
                    format!("Delete {name}?"),
                    format!(
                        "New sessions in {project} won't get it, and a setup that reads it will fail its next check. This can't be undone."
                    ),
                    "Delete",
                    writes_on,
                    palette,
                    cx.listener(move |this, _, _, cx| this.delete_secret(secret.clone(), cx)),
                    cx,
                )
            }
            Dialog::Remove { row, name } => {
                let (member, who) = (row.clone(), name.clone());
                let first = name.split_whitespace().next().unwrap_or(name).to_string();
                let text = if row.subject == crate::models::project_create::Subject::Team {
                    format!(
                        "{name}'s people stop seeing {project}'s sessions, unless they are members another way. Their own sessions stay theirs."
                    )
                } else {
                    format!(
                        "{first} stops seeing {project}'s sessions and can't start new ones here. Their own sessions stay theirs. They stay in {}.",
                        self.org
                    )
                };
                confirm(
                    format!("Remove {name} from {project}?"),
                    text,
                    "Remove",
                    writes_on,
                    palette,
                    cx.listener(move |this, _, _, cx| this.change_member(member.clone(), None, who.clone(), cx)),
                    cx,
                )
            }
            Dialog::RemoveRepo(repo) => {
                let gone = repo.clone();
                confirm(
                    format!("Remove {} from {project}?", repo.full_name),
                    format!(
                        "New sessions in {project} won't have it. Copies already cloned on each computer stay. The project's setup is checked again."
                    ),
                    "Remove",
                    writes_on,
                    palette,
                    cx.listener(move |this, _, _, cx| this.remove_repo(gone.clone(), cx)),
                    cx,
                )
            }
            Dialog::Base { repo, branch } => {
                let typed = typed_base(&branch.read(cx).value());
                let ready = typed.is_ok();
                let failed = match &base_save {
                    SecretSave::Failed(line) => Some(line.clone()),
                    _ => None,
                };
                let saving = base_save == SecretSave::Saving;
                let mut body = v_flex().child(label("Branch")).child(field(
                    branch,
                    typed.is_err() || failed.is_some(),
                    true,
                    palette,
                ));
                if let Err(why) = typed {
                    body = body.child(hint(why, palette));
                }
                if let Some(line) = failed {
                    body = body.child(div().mt(px(12.)).child(failed_line(&line, palette)));
                }
                vec![
                    title_row(
                        "project-base-dialog-close",
                        format!("Base branch of {}", repo.full_name),
                        !saving,
                        palette,
                        cx.listener(|this, _, _, cx| this.close_dialog(cx)),
                    )
                    .into_any_element(),
                    dialog_body(body, palette),
                    footer(
                        Some("Cloud machines clone it at this branch. Leave it empty for the default branch."),
                        "Save",
                        ready && writes_on && !saving,
                        false,
                        palette,
                        cx.listener(|this, _, _, cx| this.save_base(cx)),
                        cx,
                    ),
                ]
            }
        };
        Some(dialog_shell(
            "project-dialog",
            "project-dialog-panel",
            480.,
            palette,
            reveal,
            window,
            away,
            content,
        ))
    }
}

fn label(text: &'static str) -> Div {
    div().mt(px(14.)).mb(px(6.)).text_size(px(12.)).child(text)
}

fn hint(text: &'static str, palette: Palette) -> Div {
    div()
        .mt(px(6.))
        .text_size(px(12.))
        .text_color(palette.status_failed)
        .child(text)
}

/// A text field in the dialog's style: a 36 px box, monospace for a secret's name and value.
fn field(input: &Entity<InputState>, failed: bool, mono: bool, palette: Palette) -> Div {
    h_flex()
        .h(px(36.))
        .px(px(10.))
        .rounded(px(10.))
        .border_1()
        .border_color(if failed { palette.status_failed } else { palette.border })
        .bg(palette.background)
        .when(mono, |field| field.font_family(crate::pages::ui::MONO))
        .child(div().flex_1().min_w(px(0.)).child(Input::new(input).appearance(false)))
}

fn failed_line(line: &str, palette: Palette) -> AnyElement {
    let (bold, rest) = line
        .split_once(". ")
        .map_or((line.to_string(), String::new()), |(a, b)| {
            (format!("{a}."), b.to_string())
        });
    failure("project-secret-failed", bold, rest, None, palette)
        .mb(px(0.))
        .into_any_element()
}

fn dialog_body(body: Div, palette: Palette) -> AnyElement {
    div()
        .px(px(24.))
        .pb(px(20.))
        .text_color(palette.muted)
        .child(body)
        .into_any_element()
}

/// The footer: a quiet note on the left, Cancel and the action.
fn footer(
    note: Option<&'static str>,
    action: &'static str,
    ready: bool,
    danger: bool,
    palette: Palette,
    on_action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &mut Context<ProjectPage>,
) -> AnyElement {
    let button = h_flex()
        .id("project-dialog-action")
        .debug_selector(|| "project-dialog-action".into())
        .h(px(32.))
        .px(px(14.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .text_size(px(13.5))
        .font_weight(FontWeight::MEDIUM)
        .bg(if danger { palette.status_failed } else { palette.primary })
        .text_color(if danger { white() } else { palette.primary_foreground })
        .child(action)
        .map(|button| {
            if ready {
                crate::pages::ui::focusable(button, palette)
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .on_click(on_action)
            } else {
                button.opacity(0.4)
            }
        });
    h_flex()
        .px(px(24.))
        .py(px(14.))
        .gap(px(8.))
        .border_t_1()
        .border_color(palette.border)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(palette.faint)
                .children(note),
        )
        .child(crate::pages::ui::focusable(
            h_flex()
                .id("project-dialog-cancel")
                .h(px(32.))
                .px(px(14.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .border_1()
                .border_color(palette.border)
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .on_click(cx.listener(|this, _, _, cx| this.close_dialog(cx)))
                .child("Cancel"),
            palette,
        ))
        .child(button)
        .into_any_element()
}

/// A confirm: the question, what it does, Cancel and the red action.
fn confirm(
    title: String,
    text: String,
    action: &'static str,
    ready: bool,
    palette: Palette,
    on_action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &mut Context<ProjectPage>,
) -> Vec<AnyElement> {
    vec![
        h_flex()
            .px(px(24.))
            .pt(px(20.))
            .pb(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .into_any_element(),
        div()
            .px(px(24.))
            .pt(px(4.))
            .pb(px(20.))
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(palette.muted)
            .child(rich(&[(&text, false)], palette))
            .into_any_element(),
        footer(None, action, ready, true, palette, on_action, cx),
    ]
}
