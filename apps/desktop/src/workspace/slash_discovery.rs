//! Read skills from the selected Code execution host as soon as the slash word opens.

use gpui_kit::{App, Context};
use nexus_desktop_composer::slash_menu::discovery::Context as SkillContext;
use nexus_desktop_new_session::place::RunPlace;
use nexus_workbench::code_skills::{CALL, FEATURE, Inventory, Target};
use nexus_workbench::harness::harness;

use super::{View, Workspace};
use crate::workspace::run_place;

pub(super) fn skill_context(workspace: &Workspace, cx: &App) -> Option<SkillContext> {
    let machines = crate::machines::get();
    let scope = workspace.code_scope.clone();
    match &workspace.view {
        View::Code(view) if !view.is_draft() => {
            let session = workspace.code_session()?;
            harness(session.agent).session_features().skill_probe?;
            let machine = session.machine.clone();
            let (cwd, provider) = if let Some(machine) = &machine {
                let thread = machines.thread(machine, &view.id)?;
                let source = thread.side_chat.then_some(thread.source_thread_id.as_deref()).flatten();
                let tree = match source {
                    Some(source) => machines.thread(machine, source)?.worktree,
                    None => thread.worktree,
                };
                let cwd = match tree {
                    Some(tree) if !tree.removed => tree.path.into(),
                    Some(_) => return None,
                    None => machines
                        .projects_on(machine)
                        .into_iter()
                        .find(|project| project.id == session.project_id)?
                        .path
                        .into(),
                };
                (cwd, thread.provider)
            } else {
                let code = workspace.code.as_ref()?;
                (code.folder(&view.id).ok()?.path, code.summary(&view.id).ok()??.provider)
            };
            Some(SkillContext {
                target: Target::Session {
                    thread_id: view.id.clone(),
                },
                agent: session.agent,
                via: session.via,
                scope,
                project: session.project_id.clone(),
                cwd,
                machine,
                generation: session.connection.as_ref().map(|live| live.generation.clone()),
                account: session.account.clone(),
                provider,
                draft: None,
                live: session.live,
            })
        }
        View::NewCode | View::Code(_) => {
            let agent = workspace.code_form.agent;
            harness(agent).session_features().skill_probe?;
            let place = run_place::place(workspace, cx);
            let project = run_place::start_project(workspace).or_else(|| {
                (workspace.code_form.plain && place == RunPlace::ThisComputer)
                    .then(|| {
                        workspace
                            .projects
                            .iter()
                            .find(|project| project.empty_workspace && project.machine.is_none())
                    })
                    .flatten()
            })?;
            let machine = match place {
                RunPlace::ThisComputer => None,
                RunPlace::Server { id, .. } => Some(id),
                RunPlace::Cloud | RunPlace::Running { .. } => return None,
            };
            // A future worktree's checkout can supply a different inventory. Read it after it exists.
            if project.branch.is_some() && (workspace.code_form.worktree || workspace.code_form.review.on) {
                return None;
            }
            let cwd = if let Some(machine) = &machine {
                machines
                    .projects_on(machine)
                    .into_iter()
                    .find(|entry| entry.id == project.id)?
                    .path
                    .into()
            } else {
                workspace.code.as_ref()?.project_folder(&project.id).ok()?
            };
            let via = workspace.code_form.effective_via();
            Some(SkillContext {
                target: Target::Project {
                    project_id: project.id.clone(),
                    agent,
                    via,
                },
                agent,
                via,
                scope,
                project: project.id.clone(),
                cwd,
                machine,
                generation: None,
                account: None,
                provider: workspace.code_form.provider.clone(),
                draft: match &workspace.view {
                    View::Code(view) => Some(view.id.clone()),
                    _ => None,
                },
                live: false,
            })
        }
        _ => None,
    }
}

pub(super) fn skill_word(workspace: &Workspace, cx: &App) -> bool {
    if !matches!(workspace.view, View::Code(_) | View::NewCode) {
        return false;
    }
    let text = workspace.composer.text.read(cx);
    workspace
        .slash
        .word(&text.value(), text.cursor(), !text.selected_range().is_empty())
        .is_some()
}

/// Start a read for the composer's context when its kept answer is missing or stale
/// ([`FRESH`](nexus_desktop_composer::slash_menu::discovery::FRESH)). The menu draws at once with what is kept; the
/// answer redraws it. A closed menu leaves a running read alone, so its answer is ready for the next "/".
pub(in crate::workspace) fn refresh(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    if !skill_word(workspace, cx) {
        return;
    }
    let Some(context) = skill_context(workspace, cx) else {
        return;
    };
    if !workspace.slash.discovery.needs_read(&context) {
        return;
    }
    let id = match &context.target {
        Target::Project { project_id, .. } => project_id,
        Target::Session { thread_id } => thread_id,
    };
    let Some(runs) = workspace.runs(id) else { return };
    if context
        .machine
        .as_ref()
        .is_some_and(|machine| !crate::machines::get().has_feature(machine, FEATURE))
    {
        return;
    }
    let Ok(args) = serde_json::to_value(&context.target) else {
        return;
    };
    let serial = workspace.slash.discovery.begin(context);
    let read = runs.call(CALL, args);
    workspace.slash.discovery.task = Some(cx.spawn(async move |this, cx| {
        let inventory = read
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|value| serde_json::from_value::<Inventory>(value).ok());
        let _ = this.update(cx, |this: &mut Workspace, cx: &mut Context<Workspace>| {
            let current = skill_context(this, cx);
            this.slash.discovery.finish(serial, current.as_ref(), inventory);
            cx.notify();
        });
    }));
}
