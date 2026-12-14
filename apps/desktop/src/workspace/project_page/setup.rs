//! The Setup tab (boards SET-*, L-SETUP): the setup script, its check status and its versions. The Gateway reports a
//! check only when it ends (no route gives its steps live), so Verifying shows the version and how long it has run. A
//! failed check names the failed step (`failedStep`, no log) and offers the fixes. An admin edits the script in place
//! (saving a version starts a check) and checks again; a member reads it and can draft a change in a session.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::glyph;
use super::view::{
    actions, body, empty_box, failure, info_line, list, note, or_list, primary_small, rich, small_button, when,
};
use super::{ProjectPage, Tab, Target};
use crate::models::project_parts::SetupRead;
use crate::models::project_store::SetupStatus;
use crate::palette::Palette;

impl ProjectPage {
    pub(super) fn render_setup(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _ = window;
        if let Target::Local { line, .. } = &self.target {
            return empty_box(
                "project-page-unavailable",
                line.clone(),
                "A checked setup for cloud sessions comes with cloud projects. Cloud sessions from a repository work as before.",
                None,
                palette,
            )
            .into_any_element();
        }
        let mode = self.mode.read(cx);
        let Some(page) = self.gateway_id().and_then(|id| mode.page(id)) else {
            return skeleton(palette);
        };
        let Some(read) = page.setup.value.clone() else {
            if let Some(error) = page.setup.error.clone() {
                let text = if page.setup.offline {
                    "It loads when Nexus reconnects. Nothing is queued.".to_string()
                } else {
                    error
                };
                return failure(
                    "project-setup-error",
                    "Setup didn't load.",
                    text,
                    Some(actions(vec![
                        small_button(
                            "project-setup-retry",
                            Some(Lucide::RefreshCw),
                            "Retry",
                            false,
                            true,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
                        .into_any_element(),
                    ])),
                    palette,
                )
                .into_any_element();
            }
            return skeleton(palette);
        };
        let name = self.name(cx);
        let admin = self.admin(cx);
        let writes_on = mode.writes_on();
        let busy = page.writes.setup_busy();
        let offline = mode.offline();
        let line = page.writes.setup_line.clone();
        let setup = &read.setup;
        let status = setup.status.unwrap_or(SetupStatus::Unknown);
        let mut column = v_flex();
        if let Some(line) = line {
            let (bold, rest) = line
                .split_once(". ")
                .map_or((line.clone(), String::new()), |(a, b)| (format!("{a}."), b.to_string()));
            column = column.child(failure("project-setup-refused", bold, rest, None, palette));
        }
        if !admin {
            let admins = self.admin_names(cx);
            let prompt = propose_prompt(&name, setup.script.as_deref());
            column = column.child(info_line(
                "project-setup-ask",
                Lucide::Lock,
                "Only project admins change the setup.",
                Some(if admins.is_empty() {
                    "Draft a change in a session.".to_string()
                } else {
                    format!("Ask {}, or draft a change in a session.", or_list(&admins))
                }),
                Some(actions(vec![
                    small_button(
                        "project-setup-propose",
                        Some(Lucide::MessageCircle),
                        "Propose a change",
                        false,
                        true,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.session(prompt.clone(), window, cx)))
                    .into_any_element(),
                ])),
                palette,
            ));
        }
        let can_write = admin && writes_on && !busy;
        // The script, being edited.
        if let Some(editor) = self.editor.as_ref().filter(|_| admin) {
            let next = setup.current_version.map_or(1, |version| version + 1);
            let editor_state = editor.clone();
            column = column
                .child(rich(
                    &[
                        (&format!("Version {next}. "), true),
                        (
                            "Saving it starts a check on a clean cloud machine. Cloud sessions use it once it passes.",
                            false,
                        ),
                    ],
                    palette,
                ))
                .child(
                    div()
                        .id("project-setup-editor")
                        .debug_selector(|| "project-setup-editor".into())
                        .mt(px(12.))
                        .px(px(14.))
                        .py(px(12.))
                        .rounded(px(crate::tokens::radius::CONTROL))
                        .border_1()
                        .border_color(palette.muted)
                        .bg(palette.raised)
                        .font_family(crate::pages::ui::MONO)
                        .text_size(px(12.5))
                        .child(Textarea::new(editor).appearance(false)),
                )
                .child(
                    h_flex()
                        .mt(px(12.))
                        .gap(px(8.))
                        .child(
                            primary_small(
                                "project-setup-save",
                                None,
                                format!("Save version {next}"),
                                can_write,
                                palette,
                            )
                            .when(can_write, |save| {
                                save.on_click(cx.listener(move |this, _, _, cx| {
                                    let script = editor_state.read(cx).value().to_string();
                                    this.save_setup(Some(script), cx)
                                }))
                            }),
                        )
                        .child(
                            small_button("project-setup-cancel", None, "Cancel", true, true, palette).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.editor = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                );
            let side = versions(&read, |id| self.person_name(id, cx), palette);
            return body(column, Some(side)).into_any_element();
        }
        // No version saved and never checked: Needs setup.
        if setup.current_version.is_none() && status == SetupStatus::Unknown {
            let buttons = admin.then(|| {
                actions(vec![
                    primary_small(
                        "project-setup-write",
                        Some(Lucide::Pencil),
                        "Write a setup",
                        can_write,
                        palette,
                    )
                    .when(can_write, |write| {
                        write.on_click(cx.listener(|this, _, window, cx| this.edit_setup(String::new(), window, cx)))
                    })
                    .into_any_element(),
                    small_button(
                        "project-setup-check-repos",
                        None,
                        "Check the repos' own",
                        false,
                        can_write,
                        palette,
                    )
                    .when(can_write, |check| {
                        check.on_click(cx.listener(|this, _, _, cx| this.save_setup(None, cx)))
                    })
                    .into_any_element(),
                ])
            });
            return column
                .child(empty_box(
                    "project-setup-none",
                    "No setup yet",
                    format!(
                        "Cloud sessions in {name} run each repo's own .agents/setup, if it has one. Write a setup to install what sessions need. Nexus checks it on a clean cloud machine before sessions use it."
                    ),
                    buttons,
                    palette,
                ))
                .into_any_element();
        }
        let current = setup.current_version.unwrap_or(0);
        let kept = setup
            .verified_version
            .filter(|verified| *verified != current)
            .map(|verified| format!("version {verified}"));
        let check_again = |id: &'static str| {
            small_button(id, Some(Lucide::RefreshCw), "Check again", true, can_write, palette)
                .when(can_write, |check| {
                    check.on_click(cx.listener(|this, _, _, cx| this.save_setup(None, cx)))
                })
        };
        let edit = {
            let script = setup.script.clone().unwrap_or_default();
            small_button(
                "project-setup-edit",
                Some(Lucide::Pencil),
                "Edit",
                false,
                can_write,
                palette,
            )
            .when(can_write, |edit| {
                edit.on_click(cx.listener(move |this, _, window, cx| this.edit_setup(script.clone(), window, cx)))
            })
        };
        match status {
            SetupStatus::Failed => {
                let step = setup.failed_step.clone();
                let keeps = match &kept {
                    Some(kept) => format!("Cloud sessions keep using {kept}."),
                    None => "Cloud sessions run without a checked setup.".to_string(),
                };
                // No script at all: no secret fixes that, so the fix is to write one. A member has Propose a change
                // above.
                if found_no_script(setup.script.as_deref(), step.as_deref()) {
                    let buttons = admin.then(|| {
                        actions(vec![
                            primary_small(
                                "project-setup-write",
                                Some(Lucide::Pencil),
                                "Write a setup",
                                can_write,
                                palette,
                            )
                            .when(can_write, |write| {
                                write.on_click(
                                    cx.listener(|this, _, window, cx| this.edit_setup(String::new(), window, cx)),
                                )
                            })
                            .into_any_element(),
                        ])
                    });
                    column = column.child(failure(
                        "project-setup-failed",
                        "The check found no setup script.",
                        format!(
                            "{keeps} Write a setup to install what sessions need, or add .agents/setup to the project's first repository."
                        ),
                        buttons,
                        palette,
                    ));
                } else {
                    let bold = match &step {
                        Some(step) => format!("Version {current} failed at {step}."),
                        None => format!("Version {current} failed."),
                    };
                    let prompt = fix_prompt(&name, setup.script.as_deref(), step.as_deref());
                    let mut buttons = Vec::new();
                    if admin {
                        buttons.push(
                            small_button(
                                "project-setup-add-secret",
                                Some(Lucide::KeyRound),
                                "Add a secret",
                                false,
                                writes_on,
                                palette,
                            )
                            .when(writes_on, |add| {
                                add.on_click(cx.listener(|this, _, window, cx| {
                                    this.open_tab(Tab::Secrets, cx);
                                    this.add_secret(window, cx);
                                }))
                            })
                            .into_any_element(),
                        );
                    }
                    buttons.push(
                        small_button(
                            "project-setup-fix",
                            Some(Lucide::MessageCircle),
                            "Fix it in a session",
                            false,
                            true,
                            palette,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| this.session(prompt.clone(), window, cx)))
                        .into_any_element(),
                    );
                    if admin {
                        // A failed script is the one most often edited: Edit stays at hand.
                        buttons.push(edit.into_any_element());
                        buttons.push(check_again("project-setup-check").into_any_element());
                    }
                    column = column.child(failure(
                        "project-setup-failed",
                        bold,
                        format!("{keeps} A missing secret is the usual cause."),
                        Some(actions(buttons)),
                        palette,
                    ));
                }
            }
            SetupStatus::Verifying => {
                let elapsed = setup.updated_at.as_deref().map(elapsed).unwrap_or_default();
                let keeps = match &kept {
                    Some(kept) => format!(" Cloud sessions keep {kept} until it passes."),
                    None => String::new(),
                };
                column = column.child(status_lead(
                    Lucide::LoaderCircle,
                    palette.muted,
                    &format!("Checking version {current}"),
                    &format!(" on a clean cloud machine{elapsed}.{keeps}"),
                    None,
                    palette,
                ));
            }
            SetupStatus::Ok => {
                let verified = setup.verified_version.unwrap_or(current);
                let at = setup
                    .verified_at
                    .as_deref()
                    .map(when)
                    .map(|at| format!(" {at}"))
                    .unwrap_or_default();
                let commit = setup
                    .verified_commit
                    .as_deref()
                    .map(|commit| format!(", at commit {}", &commit[..commit.len().min(7)]))
                    .unwrap_or_default();
                let buttons = admin.then(|| {
                    h_flex()
                        .gap(px(8.))
                        .child(check_again("project-setup-check"))
                        .child(edit)
                        .into_any_element()
                });
                column = column.child(status_lead(
                    Lucide::Check,
                    palette.status_running,
                    "Cloud ready.",
                    &format!(" Version {verified} passed on a clean cloud machine{at}{commit}."),
                    buttons,
                    palette,
                ));
            }
            SetupStatus::Unknown => {
                let buttons = admin.then(|| {
                    h_flex()
                        .gap(px(8.))
                        .child(check_again("project-setup-check"))
                        .child(
                            small_button(
                                "project-setup-edit",
                                Some(Lucide::Pencil),
                                "Edit",
                                false,
                                can_write,
                                palette,
                            )
                            .when(can_write, |edit| {
                                let script = setup.script.clone().unwrap_or_default();
                                edit.on_click(
                                    cx.listener(move |this, _, window, cx| this.edit_setup(script.clone(), window, cx)),
                                )
                            }),
                        )
                        .into_any_element()
                });
                column = column.child(status_lead(
                    Lucide::CircleDashed,
                    palette.icon,
                    &format!("Version {current} isn't checked yet."),
                    " Cloud sessions use it once a check passes.",
                    buttons,
                    palette,
                ));
            }
        }
        if offline {
            column = column.child(div().mb(px(12.)).child(note(
                Lucide::WifiOff,
                "You're offline. Changes come back when Nexus reconnects.",
                palette,
            )));
        }
        column = column.child(script_box(
            setup.script.as_deref().unwrap_or(""),
            setup.failed_step.as_deref().filter(|_| status == SetupStatus::Failed),
            palette,
        ));
        column = column.child(div().mt(px(12.)).child(note(
            Lucide::Info,
            if status == SetupStatus::Verifying {
                format!("You can close this page. The chip on {name} shows the result.")
            } else {
                "A new version is checked on a clean cloud machine first. Cloud sessions use it once it passes."
                    .to_string()
            },
            palette,
        )));
        let side = versions(&read, |id| self.person_name(id, cx), palette);
        body(column, Some(side)).into_any_element()
    }
}

/// The status line over the script: its icon, a bold first part, the rest, and its buttons.
fn status_lead(
    icon: Lucide,
    color: Hsla,
    bold: &str,
    text: &str,
    buttons: Option<AnyElement>,
    palette: Palette,
) -> Div {
    h_flex()
        .debug_selector(|| "project-setup-status".into())
        .gap(px(12.))
        .mb(px(12.))
        .child(glyph(icon, color).size(px(16.)))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(13.))
                .line_height(px(19.5))
                .text_color(palette.muted)
                .child(rich(&[(bold, true), (text, false)], palette)),
        )
        .children(buttons)
}

/// The script, read-only, its failed step marked.
fn script_box(script: &str, failed: Option<&str>, palette: Palette) -> Div {
    let lines = script.lines().map(|line| {
        let bad = failed.is_some_and(|step| !step.is_empty() && line.trim() == step.trim());
        let comment = line.trim_start().starts_with('#');
        div()
            .px(px(14.))
            .min_h(px(21.))
            .when(bad, |line| line.bg(palette.status_failed.opacity(0.10)))
            .text_color(if comment { palette.faint } else { palette.foreground })
            .child(line.to_string())
    });
    v_flex()
        .debug_selector(|| "project-setup-script".into())
        .py(px(12.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .border_1()
        .border_color(palette.border)
        .bg(palette.raised)
        .font_family(crate::pages::ui::MONO)
        .text_size(px(12.5))
        .line_height(px(21.))
        .overflow_hidden()
        .children(lines)
}

/// The versions on the side, newest first: the checked one marked, the current one with its state.
fn versions(read: &SetupRead, name_of: impl Fn(&str) -> String, palette: Palette) -> AnyElement {
    let setup = &read.setup;
    let rows = read.versions.iter().map(|version| {
        let current = setup.current_version == Some(version.version);
        let (icon, color) = match (current, setup.status) {
            (true, Some(SetupStatus::Verifying)) => (Some(Lucide::LoaderCircle), palette.muted),
            (true, Some(SetupStatus::Failed)) => (Some(Lucide::X), palette.status_failed),
            _ if setup.verified_version == Some(version.version) => (Some(Lucide::Check), palette.status_running),
            _ => (None, palette.icon),
        };
        let by = if version.created_by.is_empty() {
            String::new()
        } else {
            name_of(&version.created_by)
        };
        let meta = [by, when(&version.created_at)]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        h_flex()
            .h(px(34.))
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(crate::tokens::radius::INLINE))
            .when(current, |row| row.bg(palette.selected))
            .text_size(px(13.))
            .child(match icon {
                Some(icon) => glyph(icon, color).size(px(14.)).into_any_element(),
                None => div().w(px(14.)).into_any_element(),
            })
            .child(format!("Version {}", version.version))
            .child(div().ml_auto().text_size(px(12.)).text_color(palette.faint).child(meta))
    });
    v_flex()
        .debug_selector(|| "project-setup-versions".into())
        .child(
            div()
                .mb(px(6.))
                .ml(px(2.))
                .text_size(px(12.))
                .text_color(palette.faint)
                .child("Versions"),
        )
        .children(rows)
        .into_any_element()
}

/// The first load: the status line, the script and the versions as grey bars.
fn skeleton(palette: Palette) -> AnyElement {
    let bar = |width: f32| div().h(px(10.)).w(px(width)).rounded(px(5.)).bg(palette.hover);
    body(
        v_flex()
            .debug_selector(|| "project-page-loading".into())
            .gap(px(12.))
            .child(bar(360.))
            .child(list(
                vec![
                    v_flex()
                        .p(px(16.))
                        .gap(px(12.))
                        .child(bar(180.))
                        .child(bar(320.))
                        .child(bar(250.))
                        .into_any_element(),
                ],
                palette,
            )),
        Some(
            v_flex()
                .gap(px(10.))
                .child(bar(140.))
                .child(bar(120.))
                .into_any_element(),
        ),
    )
    .into_any_element()
}

/// " · 1m 40s" since a check started.
fn elapsed(since: &str) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(since) else {
        return String::new();
    };
    let seconds = (chrono::Utc::now() - at.with_timezone(&chrono::Utc))
        .num_seconds()
        .max(0);
    match seconds {
        0..60 => format!(" · {seconds}s"),
        60..3600 => format!(" · {}m {}s", seconds / 60, seconds % 60),
        _ => format!(" · {}h {}m", seconds / 3600, (seconds % 3600) / 60),
    }
}

/// The prompt of Propose a change: draft a new setup for an admin to save.
fn propose_prompt(project: &str, script: Option<&str>) -> String {
    let current = script.filter(|script| !script.trim().is_empty()).map_or_else(
        || "It has no setup script yet.".to_string(),
        |script| format!("Its setup script now:\n\n```sh\n{script}\n```"),
    );
    format!(
        "Draft a change to the cloud setup script of the project {project}, for a project admin to save. {current}\n\nSay what you would change and why, then give the whole new script."
    )
}

/// How a check's failed step begins when it found no script at all: no saved one, and no `.agents/setup` in the
/// project's first repository (nexus-host `setup_check.rs` words it so).
const NO_SCRIPT_STEP: &str = "No setup script";

/// Whether a failed check found no script to run: the project has none saved, and the step says the repository has
/// none either. A secret fixes nothing then; writing a setup does.
fn found_no_script(script: Option<&str>, step: Option<&str>) -> bool {
    script.is_none_or(|script| script.trim().is_empty())
        && step.is_some_and(|step| step.trim_start().starts_with(NO_SCRIPT_STEP))
}

/// The prompt of Fix it in a session: the script and the step that failed.
fn fix_prompt(project: &str, script: Option<&str>, step: Option<&str>) -> String {
    let step = step.map_or_else(|| "a step".to_string(), |step| format!("`{step}`"));
    format!(
        "The cloud setup check of the project {project} failed at {step}. Find why and fix it.\n\nThe setup script:\n\n```sh\n{}\n```",
        script.unwrap_or("")
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_fix_prompt_names_the_step_and_carries_the_script() {
        let prompt = super::fix_prompt("Web App", Some("pnpm i\npnpm db:migrate"), Some("pnpm db:migrate"));
        assert!(prompt.contains("failed at `pnpm db:migrate`"));
        assert!(prompt.contains("pnpm i\npnpm db:migrate"));
        assert!(super::propose_prompt("Web App", None).contains("no setup script yet"));
    }

    #[test]
    fn a_check_that_found_no_script_asks_for_one() {
        let none = "No setup script: add .agents/setup to acme/web, or save a setup for the project";
        assert!(super::found_no_script(None, Some(none)));
        assert!(super::found_no_script(Some("  \n"), Some(none)));
        // A saved script that failed, or another step, is fixed in the script or with a secret.
        assert!(!super::found_no_script(Some("pnpm i"), Some(none)));
        assert!(!super::found_no_script(
            None,
            Some("Running the setup script: .agents/setup failed")
        ));
        assert!(!super::found_no_script(
            None,
            Some("Cloning acme/web: Repository not found.")
        ));
        assert!(!super::found_no_script(None, None));
    }
}
