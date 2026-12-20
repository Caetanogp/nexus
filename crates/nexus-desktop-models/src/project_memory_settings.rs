//! A project's shared memory settings on its General tab, behind `NEXUS_UI_PROJECT_MEMORY`: whether memory is on,
//! whether members write, and Purge. A project admin changes them; Gateway checks each write against the state's
//! version (`If-Match`, added by the client). The read and the writes keep their own line, as the other parts do.
//! For a project admin the section also lists the bots' grants on the notes (`project_memory_grants.rs`).

use gpui_kit::{Context, Task};
use nexus_client::project_memory::{MemoryState, SetMemoryRequest, read_state};
use serde_json::Value;

use super::project_create::new_key;
use super::project_parts::Part;
use super::project_store::offline;
use super::projects_mode::ProjectsMode;
use nexus_desktop_services::gateway_call::Verb;

/// The memory part: None when this Gateway keeps no project memory (the route answers 404 or 405).
pub type MemoryPart = Part<Option<MemoryState>>;

/// The memory section's write: busy while one is on its way, and why the last one did not save.
#[derive(Default)]
pub struct MemoryWrites {
    pub line: Option<String>,
    task: Option<Task<()>>,
}

impl MemoryWrites {
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
}

/// A project's memory state from its read. A Gateway without the route answers as for a path it has no route for.
pub(super) fn memory_of(answer: nexus_client::Result<Value>) -> nexus_client::Result<Option<MemoryState>> {
    match answer {
        Ok(value) => Ok(Some(read_state(&value))),
        Err(nexus_client::Error::Core(core)) if core.status == 404 || core.status == 405 => Ok(None),
        Err(error) => Err(error),
    }
}

/// Why a memory switch or purge did not save. Any 403 on these admin routes is "not allowed", whatever its code: a
/// machine token answers `machine_token_scope`, a member `project_admin_required`.
pub fn memory_refusal(error: &nexus_client::Error) -> String {
    if offline(error) {
        return "Nexus Gateway didn't answer.".into();
    }
    match error {
        nexus_client::Error::Core(core) if core.status == 403 => {
            "You're not allowed to change this project's memory.".into()
        }
        nexus_client::Error::Core(core) if core.code.as_deref() == Some("project_archived") => {
            "This project is archived. Unarchive it to turn on project memory.".into()
        }
        nexus_client::Error::Core(core) if core.status == 412 || core.status == 428 => {
            "Project memory changed meanwhile. Look again, then try again.".into()
        }
        _ => "Try again.".into(),
    }
}

impl ProjectsMode {
    /// Turn project `id`'s memory on or off, or change whether members write. The state is read again after.
    pub fn set_memory(&mut self, id: &str, enabled: bool, member_write: Option<bool>, cx: &mut Context<Self>) {
        let body = serde_json::to_value(SetMemoryRequest { enabled, member_write }).ok();
        let path = nexus_client::project_memory::memory(id);
        self.memory_write(id, Verb::Put, path, body, None, "Project memory wasn't changed.", cx);
    }

    /// Delete every note of project `id`, as of `version`, the memory version the confirmation showed. If another
    /// admin changed it since, Gateway answers 412 and deletes nothing. A purge starts a new generation: each computer
    /// drops its copy.
    pub fn purge_memory(&mut self, id: &str, version: i64, cx: &mut Context<Self>) {
        let path = nexus_client::project_memory::memory(id);
        let tag = Some(nexus_client::project_memory::if_match(version));
        self.memory_write(id, Verb::Delete, path, None, tag, "The notes weren't deleted.", cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn memory_write(
        &mut self,
        id: &str,
        verb: Verb,
        path: String,
        body: Option<Value>,
        if_match: Option<String>,
        failed: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.page_mut(id).memory_writes.busy() {
            return;
        }
        let project_id = id.to_string();
        let task = self.send_with(verb, path, body, new_key(), if_match, cx, move |this, answer, cx| {
            let page = this.page_mut(&project_id);
            page.memory_writes.task = None;
            let refused = matches!(&answer, Err(nexus_client::Error::Core(core)) if core.status == 403);
            page.memory_writes.line = answer.err().map(|error| format!("{failed} {}", memory_refusal(&error)));
            // A 403 says the person is no project admin any more: the bot grants go with it.
            if refused {
                this.demote_memory(&project_id);
            }
            this.load_part(&project_id, super::project_parts::Which::Memory, cx);
        });
        if let Some(task) = task {
            let writes = &mut self.page_mut(id).memory_writes;
            writes.line = None;
            writes.task = Some(task);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{memory_of, memory_refusal};
    use nexus_client::Error;
    use nexus_client::error::CoreError;

    fn refused(status: u16, code: &str) -> Error {
        Error::Core(Box::new(CoreError {
            status,
            message: String::new(),
            code: Some(code.into()),
            interval: None,
            details: None,
        }))
    }

    #[test]
    fn every_403_on_the_settings_is_not_allowed_and_an_archived_project_says_so() {
        for code in ["machine_token_scope", "project_admin_required", "anything"] {
            assert!(memory_refusal(&refused(403, code)).contains("not allowed"), "{code}");
        }
        assert!(memory_refusal(&refused(409, "project_archived")).contains("archived"));
        assert_eq!(memory_refusal(&refused(409, "project_memory_off")), "Try again.");
        // A purge confirmed on a version another admin moved deletes nothing, and the line asks to look again.
        assert!(memory_refusal(&refused(412, "version_mismatch")).contains("changed meanwhile"));
    }

    #[test]
    fn a_gateway_without_project_memory_reads_as_none_and_a_failure_stays_one() {
        assert_eq!(memory_of(Err(refused(404, "not_found"))).unwrap(), None);
        assert_eq!(memory_of(Err(refused(405, ""))).unwrap(), None);
        assert!(memory_of(Err(refused(500, "boom"))).is_err());
        let on = memory_of(Ok(serde_json::json!({"enabled": true, "access": {"admin": true}}))).unwrap();
        assert!(on.is_some_and(|state| state.enabled && state.access.admin));
    }
}
