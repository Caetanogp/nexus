//! This computer's "Setup on this computer" (design `pag_i8xeH4ovaaSN`, boards TC2 and TC3): the script that runs once
//! in the project's folder here, right after its repos are cloned (`folder_setup_run.rs`), and again on Run again. The
//! project's own copy runs its saved script, else the Nexus default, the same script as in the cloud
//! (`nexus_workbench::default_setup::SCRIPT`), which the workbench resolves the same way (`LocalSetup`). The default is
//! never saved: "Use the Nexus default" clears the saved script. Edit opens the script in place; Save keeps it for this
//! computer only. The section shows the last run: when, how it ended, and its log.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::default_setup::{LocalSetup, PROJECT_ROOT, SCRIPT};
use nexus_workbench::folder_setup::FolderRun;

use super::super::folder_setup_run::{run_and_keep, setup_runner, status_word};
use super::super::project_clone_here_setup::log_box;
use super::super::{glyph, status_glyph};
use super::general::{section, section_head};
use super::setup_parts::{folder_of, tip, why};
use super::view::{note, primary_small, small_button};
use super::{PageEvent, ProjectPage};
use crate::palette::Palette;

/// The section's state: what was read for the folder, and the editor while open.
#[derive(Default)]
pub(super) struct HereSetup {
    /// The local project read, its folder, and its setup; None until read.
    pub read: Option<(String, std::path::PathBuf, LocalSetup)>,
    /// How the folder's setup last ran; None: not run yet.
    pub last: Option<FolderRun>,
    /// The local project being read.
    pub reading: Option<String>,
    pub editor: Option<Entity<TextareaState>>,
    pub saving: bool,
    /// Run again runs.
    pub running: bool,
    pub show_log: bool,
    pub error: Option<SharedString>,
}

/// The line under the steps: not run yet, or when the last run ended and how.
pub(super) fn run_line(last: Option<&FolderRun>, now_ms: i64) -> String {
    let Some(run) = last else {
        return "Not run yet".into();
    };
    let when = nexus_workbench::session_sync::control::ago(run.at_ms, now_ms);
    match run.exit_code {
        Some(code) if run.failed() => format!("Last run {when} · {} · exit {code}", status_word(run)),
        _ => format!("Last run {when} · {}", status_word(run)),
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// The script box's label: the default's name and line, or the person's own.
pub(super) fn script_label(setup: &LocalSetup) -> (&'static str, Option<&'static str>) {
    match setup {
        LocalSetup::Saved(_) => ("Your script", None),
        LocalSetup::Default | LocalSetup::None => ("Nexus default", Some("Used until you change it")),
    }
}

/// What Save keeps: the typed script, or nothing when it is blank or the Nexus default as it is (the default is
/// never copied into the store, so it can change with Nexus).
pub(super) fn to_save(typed: &str) -> Option<String> {
    let typed = typed.trim();
    (!typed.is_empty() && typed != SCRIPT.trim()).then(|| typed.to_string())
}

/// The prompt of Write it in a session: read the repos and draft a setup script for this computer.
pub(super) fn write_prompt(project: &str, repos: &[String], current: &str) -> String {
    let folders = repos
        .iter()
        .map(|repo| format!("`{}` ({repo})", folder_of(repo)))
        .collect::<Vec<_>>()
        .join(", ");
    let folders = if folders.is_empty() {
        String::new()
    } else {
        format!(" Its repos are {folders}.")
    };
    format!(
        "Draft the setup script for this computer of the project {project}.{folders}\n\n\
         Read the repos and find what they need before work starts here: dependencies, generated files, and local \
         config.\n\n\
         The project's folder on this computer holds its repos side by side, one folder each. The script runs once \
         in that folder with `/bin/sh`, right after the repos are cloned, and again when I press Run again. \
         `${PROJECT_ROOT}` is that folder. It must never fail, so end it with `exit 0`.\n\n\
         The script that runs now:\n\n```sh\n{current}```\n\n\
         Give the whole script in one sh block, for me to save in Project settings › This computer › Setup on this \
         computer."
    )
}

impl ProjectPage {
    /// Read the saved script of local project `local`, the project's own copy here, its folder and the folder's last
    /// setup run, off the UI thread.
    pub(super) fn read_here_setup(&mut self, local: String, cx: &mut Context<Self>) {
        let state = &mut self.here_setup;
        if state.reading.as_deref() == Some(local.as_str())
            || state.read.as_ref().is_some_and(|(id, _, _)| *id == local)
        {
            return;
        }
        state.reading = Some(local.clone());
        let read = cx.background_spawn({
            let local = local.clone();
            async move {
                let store = crate::local_store::open()?.ok_or("The sessions' store isn't on this computer.")?;
                let saved = store.project_setup(&local).map_err(|error| error.to_string())?;
                let folder = store
                    .project(&local)
                    .map_err(|error| error.to_string())?
                    .ok_or("That project is no longer open.")?
                    .path;
                let folder = std::path::PathBuf::from(folder);
                let last = super::super::folder_setup_run::last_run(&folder);
                Ok::<_, String>((saved, folder, last))
            }
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.here_setup;
                if state.reading.as_deref() != Some(local.as_str()) {
                    return;
                }
                state.reading = None;
                match read {
                    // The tab shows only a Gateway project's own copy, which runs the default with no script.
                    Ok((saved, folder, last)) => {
                        state.read = Some((local, folder, LocalSetup::of(saved, true)));
                        state.last = last;
                    }
                    Err(error) => state.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Run again: the current script, now, in the folder. Its run shows in the section and is kept.
    fn run_here_setup(&mut self, cx: &mut Context<Self>) {
        let Some((_, folder, setup)) = self.here_setup.read.clone() else {
            return;
        };
        if self.here_setup.running {
            return;
        }
        let Some(script) = nexus_workbench::folder_setup::runnable(&setup, cfg!(windows)).map(str::to_string) else {
            self.here_setup.error = Some("The Nexus default is an sh script, so it doesn't run on Windows.".into());
            cx.notify();
            return;
        };
        let projects = self
            .host
            .upgrade()
            .and_then(|workspace| Some(workspace.read(cx).runner.as_ref()?.projects()));
        self.here_setup.running = true;
        self.here_setup.error = None;
        let run = run_and_keep(
            folder,
            script,
            setup_runner(),
            projects,
            cx.background_executor().clone(),
        );
        cx.spawn(async move |this, cx| {
            let run = run.await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.here_setup;
                state.running = false;
                state.show_log = run.failed();
                state.last = Some(run);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn edit_here_setup(&mut self, script: String, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 24).submit_on_enter(false));
        editor.update(cx, |state, cx| {
            state.set_value(script, window, cx);
            state.focus(window, cx);
        });
        self.here_setup.editor = Some(editor);
        self.here_setup.error = None;
        cx.notify();
    }

    /// Save `script` for the folder here; None clears it, so the Nexus default runs.
    fn save_here_setup(&mut self, script: Option<String>, cx: &mut Context<Self>) {
        let Some((local, folder, _)) = self.here_setup.read.clone() else {
            return;
        };
        let projects = self
            .host
            .upgrade()
            .and_then(|workspace| Some(workspace.read(cx).runner.as_ref()?.projects()));
        let Some(projects) = projects else {
            self.here_setup.error = Some("Another Nexus app holds the sessions here, so this can't change now.".into());
            cx.notify();
            return;
        };
        self.here_setup.saving = true;
        self.here_setup.error = None;
        let answer = projects.set_setup(local.clone(), script.unwrap_or_default());
        cx.spawn(async move |this, cx| {
            let saved = answer.await.unwrap_or_else(|_| Err("The save stopped.".into()));
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.here_setup;
                state.saving = false;
                match saved {
                    Ok(saved) => {
                        state.read = Some((local, folder, LocalSetup::of(saved, true)));
                        state.editor = None;
                    }
                    Err(error) => state.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// "Setup on this computer", for the project's own copy here (`local`).
    pub(super) fn render_here_setup(&self, local: &str, palette: Palette, cx: &mut Context<Self>) -> Div {
        let state = &self.here_setup;
        let setup = state
            .read
            .as_ref()
            .filter(|(id, _, _)| id == local)
            .map(|(_, _, setup)| setup);
        let errors = state.error.clone().map(|error| {
            div()
                .debug_selector(|| "project-here-setup-error".into())
                .mb(px(12.))
                .child(note(Lucide::X, error, palette))
        });
        if let Some(editor) = state.editor.clone() {
            return self.render_here_editor(editor, palette, cx).children(errors);
        }
        let Some(setup) = setup else {
            return section(
                section_head("Setup on this computer", None, None, palette),
                None,
                div().children(errors),
                palette,
            );
        };
        let current = setup.script().unwrap_or(SCRIPT).to_string();
        let edit = small_button(
            "project-here-setup-edit",
            Some(Lucide::Pencil),
            "Edit",
            false,
            !state.saving,
            palette,
        )
        .on_click(cx.listener({
            let current = current.clone();
            move |this, _, window, cx| this.edit_here_setup(current.clone(), window, cx)
        }));
        let running = state.running;
        let again = small_button(
            "project-here-setup-run",
            Some(Lucide::RefreshCw),
            if running { "Running…" } else { "Run again" },
            false,
            !running,
            palette,
        )
        .when(!running, |again| {
            again.on_click(cx.listener(|this, _, _, cx| this.run_here_setup(cx)))
        });
        let actions = h_flex().gap(px(8.)).child(again).child(edit);
        let name = self.name(cx);
        let repos: Vec<String> = self
            .project(cx)
            .map(|project| project.repos.into_iter().map(|repo| repo.full_name).collect())
            .unwrap_or_default();
        let prompt = write_prompt(&name, &repos, &current);
        let row = local.to_string();
        let write = small_button(
            "project-here-setup-write-session",
            Some(Lucide::MessageCircle),
            "Write it in a session",
            false,
            true,
            palette,
        )
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(PageEvent::HereSession {
                local: row.clone(),
                prompt: prompt.clone(),
            })
        }));
        let (title, line) = script_label(setup);
        let body = v_flex()
            .child(why(
                "Runs once in this project's folder, right after its repos are cloned, so sessions here start ready. \
                 Run it again after you change it or pull new dependencies.",
                palette,
            ))
            .child(steps(palette))
            .child(self.render_last_run(palette, cx))
            .child(div().mt(px(12.)).child(tip(
                "project-here-setup-tip",
                "Let an agent write it.",
                "In a new session here, it reads the repos and drafts a script for this computer.",
                write.into_any_element(),
                palette,
            )))
            .children(errors)
            .child(
                h_flex()
                    .debug_selector(move || format!("project-here-setup-label-{title}"))
                    .gap(px(8.))
                    .mt(px(4.))
                    .mb(px(8.))
                    .text_size(px(12.5))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(title),
                    )
                    .children(line.map(|line| div().text_size(px(12.)).text_color(palette.faint).child(line))),
            )
            .child(script_box(&current, palette));
        section(
            section_head(
                "Setup on this computer",
                None,
                Some(actions.into_any_element()),
                palette,
            ),
            None,
            body,
            palette,
        )
        .debug_selector(|| "project-here-setup".into())
    }

    /// The last run: "Not run yet", running, or when it ended and how, with View log.
    fn render_last_run(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let state = &self.here_setup;
        let (icon, color, line) = if state.running {
            (
                Lucide::LoaderCircle,
                palette.muted,
                "Running in the project's folder…".to_string(),
            )
        } else {
            let icon = match &state.last {
                None => Lucide::Circle,
                Some(run) if run.failed() => Lucide::X,
                Some(_) => Lucide::Check,
            };
            let color = if state.last.is_some() {
                palette.foreground
            } else {
                palette.faint
            };
            (icon, color, run_line(state.last.as_ref(), now_ms()))
        };
        let shown = state.show_log;
        let view = state.last.as_ref().filter(|_| !state.running).map(|_| {
            small_button(
                "project-here-setup-log",
                None,
                if shown { "Hide log" } else { "View log" },
                true,
                true,
                palette,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.here_setup.show_log = !this.here_setup.show_log;
                cx.notify();
            }))
        });
        let log = state
            .last
            .as_ref()
            .filter(|_| shown && !state.running)
            .map(|run| log_box("project-here-setup-log-box", &run.log, palette));
        v_flex()
            .mt(px(12.))
            .gap(px(8.))
            .child(
                h_flex()
                    .debug_selector(|| "project-here-setup-last-run".into())
                    .gap(px(8.))
                    .child(status_glyph("project-here-setup-mark", icon, color, px(14.)))
                    .child(div().flex_1().text_size(px(12.5)).text_color(palette.muted).child(line))
                    .children(view),
            )
            .children(log)
    }

    fn render_here_editor(&self, editor: Entity<TextareaState>, palette: Palette, cx: &mut Context<Self>) -> Div {
        let saving = self.here_setup.saving;
        let typed = editor.clone();
        section(
            section_head(
                "Setup on this computer",
                Some("Only on this computer".into()),
                None,
                palette,
            ),
            None,
            v_flex()
                .child(why(
                    format!(
                        "Runs in this project's folder, which holds its repos side by side. ${PROJECT_ROOT} is that \
                         folder."
                    ),
                    palette,
                ))
                .child(
                    div()
                        .id("project-here-setup-editor")
                        .debug_selector(|| "project-here-setup-editor".into())
                        .px(px(14.))
                        .py(px(12.))
                        .rounded(px(crate::tokens::radius::CONTROL))
                        .border_1()
                        .border_color(palette.icon)
                        .bg(palette.raised)
                        .font_family(crate::pages::ui::MONO)
                        .text_size(px(12.5))
                        .child(Textarea::new(&editor).appearance(false)),
                )
                .child(
                    h_flex()
                        .mt(px(12.))
                        .gap(px(8.))
                        .child(
                            primary_small("project-here-setup-save", None, "Save", !saving, palette).when(
                                !saving,
                                |save| {
                                    save.on_click(cx.listener(move |this, _, _, cx| {
                                        let script = to_save(&typed.read(cx).value());
                                        this.save_here_setup(script, cx)
                                    }))
                                },
                            ),
                        )
                        .child(
                            small_button("project-here-setup-cancel", None, "Cancel", true, true, palette).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.here_setup.editor = None;
                                    this.here_setup.error = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(div().flex_1())
                        .child(
                            small_button(
                                "project-here-setup-default",
                                None,
                                "Use the Nexus default",
                                true,
                                !saving,
                                palette,
                            )
                            .when(!saving, |reset| {
                                reset.on_click(cx.listener(|this, _, _, cx| this.save_here_setup(None, cx)))
                            }),
                        ),
                )
                .child(div().mt(px(12.)).child(note(
                    Lucide::Info,
                    "Runs when you press Run again, and after the next clone.",
                    palette,
                ))),
            palette,
        )
    }
}

/// Clone the repos › Run the setup › Sessions start. The setup's own step is raised.
fn steps(palette: Palette) -> Div {
    let arrow = || {
        div()
            .flex()
            .items_center()
            .child(glyph(Lucide::ChevronRight, palette.icon).size(px(14.)))
    };
    let step = |n: &'static str, name: &'static str, line: &'static str, here: bool| {
        v_flex()
            .flex_1()
            .min_w(px(0.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .border_1()
            .border_color(palette.border)
            .when(here, |step| step.bg(palette.raised))
            .child(div().text_size(px(11.5)).text_color(palette.faint).child(n))
            .child(div().text_size(px(13.)).text_color(palette.foreground).child(name))
            .child(div().text_size(px(11.5)).text_color(palette.faint).child(line))
    };
    h_flex()
        .debug_selector(|| "project-here-setup-steps".into())
        .items_stretch()
        .gap(px(8.))
        .child(step("1", "Clone the repos", "Into the project's folder", false))
        .child(arrow())
        .child(step("2", "Run the setup", "In the project's folder", true))
        .child(arrow())
        .child(step("3", "Sessions start", "Ready to work", false))
}

/// The script, read-only, comments faint.
fn script_box(script: &str, palette: Palette) -> Div {
    let lines = script.lines().map(|line| {
        let comment = line.trim_start().starts_with('#');
        div()
            .px(px(14.))
            .min_h(px(21.))
            .text_color(if comment { palette.faint } else { palette.foreground })
            .child(line.to_string())
    });
    v_flex()
        .debug_selector(|| "project-here-setup-script".into())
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

#[cfg(test)]
mod tests {
    use nexus_workbench::default_setup::{LocalSetup, SCRIPT};
    use nexus_workbench::event::SetupStatus;
    use nexus_workbench::folder_setup::FolderRun;

    use super::{run_line, script_label, to_save, write_prompt};

    #[test]
    fn the_last_run_says_not_run_yet_or_when_and_how_it_ended() {
        assert_eq!(run_line(None, 0), "Not run yet");
        let run = |status, exit_code| FolderRun {
            at_ms: 0,
            status,
            exit_code,
            log: String::new(),
        };
        assert_eq!(
            run_line(Some(&run(SetupStatus::Done, Some(0))), 3 * 60_000),
            "Last run 3 min ago · Done"
        );
        assert_eq!(
            run_line(Some(&run(SetupStatus::Failed, Some(1))), 0),
            "Last run just now · Failed · exit 1"
        );
        assert_eq!(
            run_line(Some(&run(SetupStatus::TimedOut, None)), 0),
            "Last run just now · Timed out"
        );
    }

    #[test]
    fn the_box_says_whether_the_default_or_your_script_runs() {
        assert_eq!(
            script_label(&LocalSetup::Default),
            ("Nexus default", Some("Used until you change it"))
        );
        assert_eq!(script_label(&LocalSetup::Saved("npm ci".into())), ("Your script", None));
    }

    #[test]
    fn saving_the_default_as_it_is_or_a_blank_keeps_the_default() {
        assert_eq!(to_save(SCRIPT), None);
        assert_eq!(to_save("  \n"), None);
        assert_eq!(to_save(" pnpm i \n"), Some("pnpm i".into()));
    }

    #[test]
    fn the_write_prompt_is_for_this_computer_and_carries_the_current_script() {
        let prompt = write_prompt("Shop", &["acme/web".into()], SCRIPT);
        assert!(prompt.contains("setup script for this computer of the project Shop"));
        assert!(prompt.contains("`web` (acme/web)"));
        assert!(prompt.contains(&format!("`${}`", nexus_workbench::default_setup::PROJECT_ROOT)));
        assert!(prompt.contains("runs once in that folder"));
        assert!(prompt.contains(SCRIPT));
        assert!(prompt.contains("Project settings › This computer"));
    }
}
