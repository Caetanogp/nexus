use super::{Tree, Workbench};
use crate::{Live, Shutdown};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

impl Workbench {
    pub(crate) fn shutting_down(&self) -> bool {
        self.inner.shutdown.load(Ordering::SeqCst) != Shutdown::None as u8
    }

    pub(crate) fn arm_live_result_resume(&self, id: &str, live: &Live) {
        let result = (|| {
            let trees = self.trees();
            let record = self.record(id)?;
            let root = self.root_of(&record)?;
            self.arm_result_resume_in(&trees, &root, id, live)
        })();
        if let Err(error) = result {
            eprintln!("nexus-workbench: {id}: {error}");
        }
    }

    pub(super) fn arm_result_resume_in(
        &self,
        trees: &HashMap<String, Tree>,
        root: &str,
        id: &str,
        live: &Live,
    ) -> crate::Result<()> {
        if !self.paused_in(trees, root) {
            // Serialize with a stop or interrupt. The tree lock also serializes with a crew pause.
            let state = live.state();
            if state.spawned && !state.done && state.stop.is_none() {
                self.store().arm_result_resume(id)?;
            }
        }
        Ok(())
    }

    pub(super) fn arm_tree_result_resumes(&self, root: &str) {
        if let Some(live) = self.live(root) {
            self.arm_live_result_resume(root, &live);
        }
        match self.descendants(root) {
            Ok(below) => self.arm_live_result_resumes(below.iter().map(|record| record.summary.id.as_str())),
            Err(error) => eprintln!("nexus-workbench: {root}: {error}"),
        }
    }

    pub(super) fn arm_live_result_resumes<'a>(&self, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            if let Some(live) = self.live(id) {
                self.arm_live_result_resume(id, &live);
            }
        }
    }

    pub(super) fn clear_tree_result_resumes(&self, root: &str) {
        if let Err(error) = self.store().disarm_tree_result_resumes(root) {
            eprintln!("nexus-workbench: {root}: {error}");
        }
    }

    /// Persists a pause after a counted turn was accepted, and shows it on the tree's sessions.
    pub(super) fn show_result_resume_pause(&self, root: &str) {
        {
            let trees = self.trees();
            if !self.paused_in(&trees, root) {
                return;
            }
            self.clear_tree_result_resumes(root);
        }
        self.emit_tree(root);
    }

    pub(crate) fn clear_result_resume(&self, id: &str) {
        if let Err(error) = self.store().disarm_result_resume(id) {
            eprintln!("nexus-workbench: {id}: {error}");
        }
    }

    /// A launch that failed before the session was ever armed: hold it, so no startup arms it.
    pub(crate) fn hold_unarmed_result_resume(&self, id: &str) {
        if let Err(error) = self.store().hold_unarmed_result_resume(id) {
            eprintln!("nexus-workbench: {id}: {error}");
        }
    }

    /// At startup: a parent whose agent ended while Nexus was closed or crashed, with a subsession, and nothing holding
    /// it, resumes for its children's results.
    pub(crate) fn arm_parents_left_with_crew(&self) -> crate::Result<()> {
        self.store().arm_parents_left_with_crew().map(|_| ())
    }
}
