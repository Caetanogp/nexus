//! The Setup tab's explainer (design `pag_i8xeH4ovaaSN`, boards SU1–SU4): when the script runs, the three facts about
//! it, which script runs, and the tip that an agent can write it. The words are plain functions with tests; the tab
//! (`setup.rs`) places the parts and wires their buttons.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::super::glyph;
use super::general::card_row;
use super::view::{list, rich};
use crate::models::project_parts_parse::Setup;
use crate::palette::Palette;

/// The script that runs while a project has none of its own. Shown as it is, never copied.
pub(super) const DEFAULT_SCRIPT: &str = nexus_workbench::default_setup::SCRIPT;

/// A repository's folder in the project's folder: its name, after the owner.
pub(super) fn folder_of(full_name: &str) -> &str {
    full_name.rsplit('/').next().unwrap_or(full_name)
}

/// The first step's quiet line, with the project's real repo count.
pub(super) fn clone_line(repos: usize) -> String {
    match repos {
        0 => "None yet: add them on General".into(),
        1 => "Its one repo, in the project's folder".into(),
        n => format!("All {n}, side by side in the project's folder"),
    }
}

/// The one-line explainer over a saved script and the editor (boards SU2–SU4).
pub(super) fn one_line(example: Option<&str>) -> String {
    let example = example.map(|name| format!(", such as {name}")).unwrap_or_default();
    format!(
        "Runs once on each new cloud machine, after the repos are cloned and before the agent starts. It runs in the \
         project's folder, where each repo is a folder by its name{example}. It gets the project's secrets."
    )
}

/// Which script runs now, as "Which script runs" shows it: whether the saved one runs, and its quiet line. A project
/// session runs the project's saved script when it has one, else the Nexus default (`nexus_workbench::cloud_setup`).
pub(super) fn which_runs(setup: &Setup, by: Option<&str>) -> (bool, String) {
    let Some(current) = setup.current_version else {
        return (false, "None yet".into());
    };
    let by = by.map(|by| format!(", by {by}")).unwrap_or_default();
    (true, format!("Version {current}{by}"))
}

/// "When the setup script runs" (board SU1): the line, the three steps, the facts.
pub(super) fn when_it_runs(repos: usize, example: Option<&str>, palette: Palette) -> Div {
    let arrow = || {
        div()
            .flex()
            .items_center()
            .child(glyph(Lucide::ChevronRight, palette.icon).size(px(14.)))
    };
    let reach: AnyElement = match example {
        Some(name) => h_flex()
            .flex_wrap()
            .gap(px(3.))
            .child("In the project's folder;")
            .child(div().font_family(crate::pages::ui::MONO).child(format!("cd {name}")))
            .child("reaches a repo")
            .into_any_element(),
        None => div().child("In the project's folder").into_any_element(),
    };
    let steps = h_flex()
        .items_stretch()
        .gap(px(8.))
        .child(step(
            "1",
            "Clone the repos",
            clone_line(repos).into_any_element(),
            false,
            palette,
        ))
        .child(arrow())
        .child(step("2", "Run the setup script", reach, true, palette))
        .child(arrow())
        .child(step(
            "3",
            "The agent starts",
            "Your message runs".into_any_element(),
            false,
            palette,
        ));
    let fact = |id: &'static str, icon: Lucide, name: &'static str, line: &'static str| {
        card_row(id, icon, name, Some(line.into()), palette).into_any_element()
    };
    let facts = list(
        vec![
            fact(
                "project-setup-fact-here",
                Lucide::Laptop,
                "Not on this computer",
                "Sessions here use your folder as it is.",
            ),
            fact(
                "project-setup-fact-secrets",
                Lucide::KeyRound,
                "Gets the project's secrets",
                "As environment variables. Never your own sign-ins.",
            ),
            fact(
                "project-setup-fact-default-never-fails",
                Lucide::Shield,
                "The default never fails",
                "It skips what it can't install, so the agent still starts.",
            ),
        ],
        palette,
    )
    .mt(px(12.));
    v_flex()
        .debug_selector(|| "project-setup-when".into())
        .child(why(
            "Each cloud session gets a new machine. The script prepares it once, before the agent starts. Install \
             what work in these repos needs: dependencies, tools, a database.",
            palette,
        ))
        .child(steps)
        .child(facts)
}

/// One step of three: its number, its name and its quiet line. The script's own step is raised.
fn step(n: &'static str, name: &'static str, line: AnyElement, here: bool, palette: Palette) -> Div {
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
}

/// The muted line under a section's head.
pub(super) fn why(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .mb(px(12.))
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(palette.muted)
        .child(text.into())
}

/// "Which script runs": the saved one, else the default, the one that runs marked.
pub(super) fn which_script(saved_runs: bool, saved_line: String, palette: Palette) -> Div {
    list(
        vec![
            choice(
                "project-setup-runs-saved",
                "1",
                "A script saved here",
                Some(saved_line),
                saved_runs,
                palette,
            ),
            choice(
                "project-setup-runs-default",
                "2",
                "The Nexus default",
                (!saved_runs).then(|| "Installs every repo's dependencies from its lockfile".to_string()),
                !saved_runs,
                palette,
            ),
        ],
        palette,
    )
}

/// A row of "Which script runs": its number, its name over a quiet line, and "Runs now" on the one that runs.
fn choice(
    id: &'static str,
    n: &'static str,
    name: &'static str,
    line: Option<String>,
    on: bool,
    palette: Palette,
) -> AnyElement {
    let number = div()
        .flex_none()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(10.))
        .border_1()
        .text_size(px(11.))
        .map(|number| {
            if on {
                number
                    .bg(palette.foreground)
                    .border_color(palette.foreground)
                    .text_color(palette.primary_foreground)
            } else {
                number.border_color(palette.border).text_color(palette.muted)
            }
        })
        .child(n);
    h_flex()
        .id(id)
        .debug_selector(move || if on { format!("{id}-on") } else { id.to_string() })
        .min_h(px(44.))
        .px(px(12.))
        .py(px(8.))
        .gap(px(12.))
        .when(on, |row| row.bg(palette.raised))
        .text_size(px(13.))
        .child(number)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .child(
                    div()
                        .text_color(if on { palette.foreground } else { palette.faint })
                        .child(name),
                )
                .children(line.map(|line| div().text_size(px(12.)).text_color(palette.faint).child(line))),
        )
        .children(on.then(|| {
            div()
                .flex_none()
                .px(px(8.))
                .py(px(1.))
                .rounded_full()
                .border_1()
                .border_color(palette.border)
                .text_size(px(11.5))
                .text_color(palette.foreground)
                .child("Runs now")
        }))
        .into_any_element()
}

/// The tip that an agent can write the script: a bold start, the rest, and its button.
pub(super) fn tip(id: &'static str, bold: &str, text: &str, button: AnyElement, palette: Palette) -> Div {
    h_flex()
        .debug_selector(move || id.into())
        .gap(px(12.))
        .pl(px(12.))
        .pr(px(8.))
        .py(px(8.))
        .mb(px(12.))
        .rounded(px(crate::tokens::radius::CONTROL))
        .border_1()
        .border_color(palette.border)
        .child(glyph(Lucide::MessageCircle, palette.icon).size(px(14.)))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(palette.muted)
                .child(rich(&[(&format!("{bold} "), true), (text, false)], palette)),
        )
        .child(button)
}

/// The prompt of Write it in a session: read the repos and draft the script for an admin to save.
pub(super) fn write_prompt(project: &str, repos: &[String]) -> String {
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
        "Draft the cloud setup script of the project {project}.{folders}\n\n\
         Read the project's repos and find what work in them needs on a new machine: dependencies, tools, and \
         services such as a database.\n\n\
         The script runs once on each new cloud machine, after the repos are cloned and before the agent starts. It \
         runs in the project's folder, where each repo is a folder by its name, so `cd <name>` reaches a repo. It \
         gets the project's secrets as environment variables. The script must be bash.\n\n\
         While the project has no script, Nexus runs this default:\n\n```bash\n{DEFAULT_SCRIPT}```\n\n\
         Give the whole script in one bash block, for a project admin to save on the project's Setup tab."
    )
}

#[cfg(test)]
mod tests {
    use crate::models::project_parts_parse::Setup;

    #[test]
    fn the_first_step_counts_the_projects_repos() {
        assert_eq!(super::clone_line(3), "All 3, side by side in the project's folder");
        assert_eq!(super::clone_line(1), "Its one repo, in the project's folder");
        assert!(super::clone_line(0).contains("General"));
        assert_eq!(super::folder_of("acme/api-service"), "api-service");
    }

    #[test]
    fn a_saved_script_runs_else_the_default() {
        let setup = |current: Option<u64>| Setup {
            current_version: current,
            ..Default::default()
        };
        assert_eq!(super::which_runs(&setup(None), None), (false, "None yet".into()));
        assert_eq!(
            super::which_runs(&setup(Some(2)), Some("Ruy")),
            (true, "Version 2, by Ruy".into())
        );
    }

    #[test]
    fn the_write_prompt_asks_for_a_bash_script_for_an_admin_to_save() {
        let prompt = super::write_prompt("Web App", &["acme/web".into(), "acme/api-service".into()]);
        assert!(prompt.contains("`api-service` (acme/api-service)"));
        assert!(prompt.contains("runs once on each new cloud machine"));
        assert!(prompt.contains("The script must be bash"));
        assert!(prompt.contains("project admin to save on the project's Setup tab"));
        assert!(prompt.contains(super::DEFAULT_SCRIPT), "the default, as it is");
        assert!(!prompt.contains(".agents/setup"));
        assert!(super::one_line(Some("api-service")).contains("such as api-service"));
    }
}
