//! Open project files before the first agent turn, and hand them to a session in the same checkout.
use super::{Scope, SidePane};
use crate::code::CodeStore;
use crate::side::{Place, files::FilesState};
use crate::workspace::{files_detach::Key, runs::Source};
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Checkout {
    project: String,
    folder: PathBuf,
    data: PathBuf,
    scope: String,
}

#[derive(Default)]
pub(in crate::workspace) struct ProjectEditor {
    active: Option<Checkout>,
    parked: HashMap<Checkout, FilesState>,
    handoff: Option<(Checkout, String)>,
}

impl ProjectEditor {
    pub(super) fn select(&mut self, scope: &Scope, place: &Place, code: Option<&CodeStore>) {
        self.active = match (scope, place, code) {
            (Scope::Project(project), Place::Here(Ok(folder)), Some(code)) => {
                let (data, scope) = code.store_source();
                Some(Checkout {
                    project: project.clone(),
                    folder: folder.path.clone(),
                    data: data.to_path_buf(),
                    scope: scope.to_owned(),
                })
            }
            _ => None,
        };
        if let Some((_, target)) = &self.handoff
            && (!matches!(scope, Scope::Session(id) if id == target) || matches!(place, Place::Server(_)))
        {
            self.handoff = None;
        }
    }

    pub(in crate::workspace) fn matches(&self, project: &str, code: &CodeStore) -> bool {
        let (data, scope) = code.store_source();
        self.active
            .as_ref()
            .is_some_and(|checkout| project == checkout.project && data == checkout.data && scope == checkout.scope)
    }

    pub(super) fn park(&mut self, files: FilesState) {
        if let Some(checkout) = &self.active {
            self.parked.insert(checkout.clone(), files);
        }
    }

    pub(super) fn restore(&mut self) -> Option<FilesState> {
        self.parked.remove(self.active.as_ref()?)
    }
}

impl SidePane {
    pub(in crate::workspace) fn prepare_project_ide_handoff(&mut self, project: &str, session: &str) {
        if self.ide.is_some()
            && let Some(checkout) = &self.project_editor.active
            && checkout.project == project
        {
            self.project_editor.handoff = Some((checkout.clone(), session.to_owned()));
        }
    }

    pub(super) fn take_project_files_for_session(&mut self, key: &Key) -> Option<FilesState> {
        let (checkout, session) = self.project_editor.handoff.take()?;
        if key.session != session
            || key.folder != checkout.folder
            || !matches!(&key.source, Source::Local { data, scope }
                if *data == checkout.data && *scope == checkout.scope)
        {
            return None;
        }
        self.ide_terminal
            .carry_project(&checkout.project, session.clone(), &checkout.folder);
        self.bottom.carry_project(&checkout.project, session, &checkout.folder);
        self.project_editor.parked.remove(&checkout)
    }
}
