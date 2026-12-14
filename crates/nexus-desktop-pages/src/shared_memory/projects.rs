//! The page's Projects list: each Code project on this computer and whether its agents share notes with your other
//! projects (`nexus_workbench::memory_sharing`). The list reads the store; a change goes through the runner, which
//! owns it.

use std::sync::Arc;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_agent_memory::Sharing;

use super::SharedMemory;
use super::view::pill;
use crate::palette::Palette;
use crate::ui;

/// What a change of a project's choice says: notes never move on their own.
pub(super) const CHANGED: &str = "Existing notes stay where they are. Move them from the list.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProjectSharing {
    pub id: String,
    pub name: String,
    pub sharing: Sharing,
}

/// Reads the projects and their choices, off the UI thread.
pub(super) type ReadProjects = Arc<dyn Fn() -> Vec<ProjectSharing> + Send + Sync>;

/// The Code projects in this computer's store. None there yet, or a store kept only in the app's memory, lists none.
pub(super) fn read_local() -> Vec<ProjectSharing> {
    let Ok(Some(store)) = crate::local_store::open() else {
        return Vec::new();
    };
    store
        .projects()
        .unwrap_or_default()
        .into_iter()
        .map(|project| ProjectSharing {
            sharing: store.memory_sharing(&project.id).unwrap_or(Sharing::Repository),
            id: project.id,
            name: project.name,
        })
        .collect()
}

/// How a choice reads.
pub(super) fn label(sharing: Sharing) -> &'static str {
    match sharing {
        Sharing::Shared => "Shared",
        Sharing::Repository => "This repository only",
        Sharing::Off => "Off",
    }
}

impl SharedMemory {
    /// Keep a project's choice through the runner, then read the page again.
    pub(super) fn set_project_sharing(&mut self, project: String, sharing: Sharing, cx: &mut Context<Self>) {
        if self.busy
            || !self
                .snapshot
                .projects
                .iter()
                .any(|item| item.id == project && item.sharing != sharing)
        {
            return;
        }
        let Some(answer) = self.save_project.as_ref().and_then(|save| save(project, sharing, cx)) else {
            self.error = Some("Open Code once to change a project's memory.".into());
            cx.notify();
            return;
        };
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let saved = answer
                .await
                .unwrap_or_else(|_| Err("The Code sessions stopped before they answered.".into()));
            let applied = this.update(cx, |page, cx| {
                page.busy = false;
                match saved {
                    Ok(_) => page.operate(|_, _| Ok(Some(CHANGED.into())), cx),
                    Err(error) => {
                        page.error = Some(error);
                        cx.notify();
                    }
                }
            });
            if let Err(error) = applied {
                eprintln!("Shared memory page closed: {error}");
            }
        })
        .detach();
    }

    /// Each project with its memory choices.
    pub(super) fn project_list(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if self.snapshot.projects.is_empty() {
            return None;
        }
        let rows = self.snapshot.projects.iter().enumerate().map(|(index, project)| {
            let choice = |sharing: Sharing, cx: &mut Context<Self>| {
                let id = project.id.clone();
                let selector = format!("memory-project-{index}-{}", sharing.as_str());
                pill(
                    SharedString::from(selector.clone()),
                    label(sharing),
                    project.sharing == sharing,
                    palette,
                )
                .debug_selector(move || selector.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_project_sharing(id.clone(), sharing, cx);
                }))
            };
            let detail = match project.sharing {
                Sharing::Shared => "Agents here save notes for all your projects and read theirs.",
                Sharing::Repository => "Agents here keep notes to this repository.",
                Sharing::Off => "Shared memory is off for this project.",
            };
            let choices = h_flex()
                .gap_2()
                .child(choice(Sharing::Shared, cx))
                .child(choice(Sharing::Repository, cx))
                .child(choice(Sharing::Off, cx));
            Some(ui::setting_row(project.name.clone(), detail, choices, palette).into_any_element())
        });
        Some(
            gpui_kit::component::v_flex()
                .child(ui::group_head("Projects", palette))
                .child(ui::group(rows.collect::<Vec<_>>(), palette)),
        )
    }
}
