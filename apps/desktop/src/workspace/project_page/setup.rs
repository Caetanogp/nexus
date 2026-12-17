//! The Setup tab (design `pag_i8xeH4ovaaSN`, boards SU1–SU4): what the setup script is, when it runs and which one
//! runs, the script, its check status and its versions. A project with no saved script runs the Nexus default: the tab
//! explains the script, shows the default read-only and offers to write one (SU1, SU2), with no failure whatever an
//! older check said. A saved script shows its check: passed, checking or not checked (SU3), or the failure and its
//! fixes (SU4). New cloud sessions run the latest saved version, checked or not. The Gateway reports a check only
//! when it ends, so Checking shows the version and how long it has run. An admin edits the script in place (saving a
//! version starts a check) and checks again; a member reads it and can draft a change in a session.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::projects_mode::{GITHUB_CONNECTION_WHERE, GITHUB_CONNECTION_WHY};
use super::super::status_glyph;
use super::general::{section, section_head};
use super::setup_parts::{DEFAULT_SCRIPT, folder_of, one_line, tip, which_runs, which_script, why, write_prompt};
use super::view::{
    actions, body, empty_box, failure, info_line, list, note, or_list, primary_small, rich, small_button, when,
};
use super::{PageEvent, ProjectPage, Tab, Target};
use crate::models::project_parts::SetupRead;
use crate::models::project_parts_parse::SetupFailure;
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
        let repos: Vec<String> = self
            .project(cx)
            .map(|project| project.repos.into_iter().map(|repo| repo.full_name).collect())
            .unwrap_or_default();
        let example = repos.first().map(|repo| folder_of(repo).to_string());
        let mut column = v_flex();
        if let Some(line) = line {
            let (bold, rest) = line
                .split_once(". ")
                .map_or((line.clone(), String::new()), |(a, b)| (format!("{a}."), b.to_string()));
            column = column.child(failure("project-setup-refused", bold, rest, None, palette));
        }
        if !admin {
            let admins = self.admin_names(cx);
            let prompt = match setup.script.as_deref().filter(|_| setup.current_version.is_some()) {
                Some(script) => propose_prompt(&name, script),
                None => write_prompt(&name, &repos),
            };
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
        let write_in_session = |id: &'static str, ghost: bool| {
            let prompt = write_prompt(&name, &repos);
            small_button(
                id,
                Some(Lucide::MessageCircle),
                "Write it in a session",
                ghost,
                true,
                palette,
            )
            .on_click(cx.listener(move |this, _, window, cx| this.session(prompt.clone(), window, cx)))
            .into_any_element()
        };
        let side = versions(&read, |id| self.person_name(id, cx), palette);
        // The script, being edited (SU2).
        if let Some(editor) = self.editor.as_ref().filter(|_| admin) {
            let next = setup.current_version.map_or(1, |version| version + 1);
            let editor_state = editor.clone();
            let caption = setup
                .current_version
                .is_none()
                .then(|| "Starts from the Nexus default".to_string());
            column = column
                .child(why(one_line(example.as_deref()), palette).mb(px(24.)))
                .child(section_head(&format!("Version {next}"), caption, None, palette))
                .child(tip(
                    "project-setup-stuck",
                    "Stuck?",
                    "An agent in this project can read the repos and draft the script.",
                    write_in_session("project-setup-write-session", true),
                    palette,
                ))
                .child(
                    div()
                        .id("project-setup-editor")
                        .debug_selector(|| "project-setup-editor".into())
                        .px(px(14.))
                        .py(px(12.))
                        .rounded(px(crate::tokens::radius::CONTROL))
                        .border_1()
                        .border_color(palette.icon)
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
                )
                .child(div().mt(px(12.)).child(note(
                    Lucide::Info,
                    "New cloud sessions run it as soon as you save it. Saving also checks it on a clean cloud machine.",
                    palette,
                )));
            return body(column, Some(side)).into_any_element();
        }
        // No saved script: the Nexus default runs (SU1). An old check's status means nothing here.
        let Some(current) = setup.current_version else {
            let write = admin.then(|| {
                primary_small(
                    "project-setup-write",
                    Some(Lucide::Pencil),
                    "Write your own",
                    can_write,
                    palette,
                )
                .when(can_write, |write| {
                    write.on_click(
                        cx.listener(|this, _, window, cx| this.edit_setup(DEFAULT_SCRIPT.to_string(), window, cx)),
                    )
                })
                .into_any_element()
            });
            let (saved_runs, saved_line) = which_runs(setup, None);
            column = column
                .child(section(
                    section_head("When the setup script runs", None, None, palette),
                    None,
                    super::setup_parts::when_it_runs(repos.len(), example.as_deref(), palette),
                    palette,
                ))
                .child(section(
                    section_head(
                        "Which script runs",
                        Some("The one saved here, else the default".into()),
                        None,
                        palette,
                    ),
                    None,
                    which_script(saved_runs, saved_line, palette),
                    palette,
                ))
                .child(section_head("Nexus default", None, write, palette))
                .children(admin.then(|| {
                    tip(
                        "project-setup-agent-tip",
                        "Let an agent write it.",
                        "In a new session here, it reads the repos and drafts a script for you to save.",
                        write_in_session("project-setup-write-session", false),
                        palette,
                    )
                }))
                .child(script_box("project-setup-default", DEFAULT_SCRIPT, None, palette));
            return body(column, Some(side)).into_any_element();
        };
        // A saved script (SU3, SU4).
        let status = setup.status.unwrap_or(SetupStatus::Unknown);
        column = column.child(why(one_line(example.as_deref()), palette).mb(px(24.)));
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
        let github = setup.failure() == Some(SetupFailure::GithubConnection);
        if github {
            // Nexus's own GitHub connection failed the check, not the script: a secret or a session cannot fix it.
            let mut buttons = vec![
                small_button(
                    "project-setup-connect-github",
                    Some(Lucide::Github),
                    "Connect GitHub",
                    false,
                    true,
                    palette,
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PageEvent::ConnectGithub)))
                .into_any_element(),
            ];
            if admin {
                buttons.push(check_again("project-setup-check").into_any_element());
            }
            column = column.child(failure(
                "project-setup-failed-github",
                format!("Version {current} wasn't checked."),
                format!("{GITHUB_CONNECTION_WHY} {GITHUB_CONNECTION_WHERE}"),
                Some(actions(buttons)),
                palette,
            ));
        } else if status == SetupStatus::Failed {
            let step = setup.failed_step.clone();
            let bold = match &step {
                Some(step) => format!("Version {current} failed at {step}."),
                None => format!("Version {current} failed."),
            };
            let prompt = fix_prompt(&name, setup.script.as_deref(), step.as_deref());
            let mut buttons = vec![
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
            ];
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
                buttons.push(check_again("project-setup-check").into_any_element());
            }
            column = column.child(failure(
                "project-setup-failed",
                bold,
                "New cloud sessions run this version, so their machines fail setup too. A missing secret is the usual \
                 cause.",
                Some(actions(buttons)),
                palette,
            ));
        } else {
            let by = read
                .versions
                .iter()
                .find(|version| version.version == current)
                .filter(|version| !version.created_by.is_empty())
                .map(|version| self.person_name(&version.created_by, cx));
            let (saved_runs, saved_line) = which_runs(setup, by.as_deref());
            column = column.child(section(
                section_head("Which script runs", None, None, palette),
                None,
                which_script(saved_runs, saved_line, palette),
                palette,
            ));
        }
        let head_actions = admin.then(|| {
            let mut row = h_flex().gap(px(8.));
            if status != SetupStatus::Failed {
                row = row.child(check_again("project-setup-check"));
            }
            row.child(edit).into_any_element()
        });
        column = column.child(section_head(&format!("Version {current}"), None, head_actions, palette));
        match status {
            SetupStatus::Failed => {}
            SetupStatus::Verifying => {
                let elapsed = setup.updated_at.as_deref().map(elapsed).unwrap_or_default();
                column = column.child(status_lead(
                    Lucide::LoaderCircle,
                    palette.muted,
                    &format!("Checking version {current}"),
                    &format!(" on a clean cloud machine{elapsed}."),
                    palette,
                ));
            }
            SetupStatus::Ok => {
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
                column = column.child(status_lead(
                    Lucide::Check,
                    palette.status_running,
                    "Passed",
                    &format!(" on a clean cloud machine{at}{commit}."),
                    palette,
                ));
            }
            SetupStatus::Unknown => {
                column = column.child(status_lead(
                    Lucide::CircleDashed,
                    palette.icon,
                    "Not checked yet.",
                    " New cloud sessions run it. Check it to learn whether it works on a clean machine.",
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
            "project-setup-script",
            setup.script.as_deref().unwrap_or(""),
            // Gateway's GitHub line is no line of the script: nothing to mark.
            setup
                .failed_step
                .as_deref()
                .filter(|_| status == SetupStatus::Failed && !github),
            palette,
        ));
        if status == SetupStatus::Verifying {
            column = column.child(div().mt(px(12.)).child(note(
                Lucide::Info,
                format!("You can close this page. The chip on {name} shows the result."),
                palette,
            )));
        }
        body(column, Some(side)).into_any_element()
    }
}

/// The status line over the script: its icon, a bold first part and the rest.
fn status_lead(icon: Lucide, color: Hsla, bold: &str, text: &str, palette: Palette) -> Div {
    h_flex()
        .debug_selector(|| "project-setup-status".into())
        .gap(px(12.))
        .mb(px(12.))
        .child(status_glyph("project-setup-status-mark", icon, color, px(16.)))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(13.))
                .line_height(px(19.5))
                .text_color(palette.muted)
                .child(rich(&[(bold, true), (text, false)], palette)),
        )
}

/// A script, read-only, its failed step marked.
fn script_box(id: &'static str, script: &str, failed: Option<&str>, palette: Palette) -> Div {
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
        .debug_selector(move || id.into())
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
                Some(icon) => status_glyph(
                    SharedString::from(format!("project-setup-version-mark-{}", version.version)),
                    icon,
                    color,
                    px(14.),
                ),
                None => div().w(px(14.)).into_any_element(),
            })
            .child(format!("Version {}", version.version))
            .child(div().ml_auto().text_size(px(12.)).text_color(palette.faint).child(meta))
    });
    let empty = read.versions.is_empty().then(|| {
        div()
            .px(px(2.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(palette.faint)
            .child("None yet. Saving your own script makes version 1.")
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
        .children(empty)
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

/// The prompt of Propose a change: draft a change to the saved script for an admin to save.
fn propose_prompt(project: &str, script: &str) -> String {
    format!(
        "Draft a change to the cloud setup script of the project {project}, for a project admin to save. Its setup \
         script now:\n\n```bash\n{script}\n```\n\nSay what you would change and why, then give the whole new script."
    )
}

/// The prompt of Fix it in a session: the script and the step that failed.
fn fix_prompt(project: &str, script: Option<&str>, step: Option<&str>) -> String {
    let step = step.map_or_else(|| "a step".to_string(), |step| format!("`{step}`"));
    format!(
        "The cloud setup check of the project {project} failed at {step}. Find why and fix it. The script runs in \
         bash, in the project's folder, where each repo is a folder by its name.\n\nThe setup script:\n\n```bash\n{}\n```",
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
        assert!(super::propose_prompt("Web App", "pnpm i").contains("pnpm i"));
    }
}
