//! A Workbench whose replies wait until a test sends them, and a side chat's summary, for this crate's tests and the
//! app's (feature `test-support`).
use futures::channel::oneshot;
use nexus_desktop_sessions::runs::Runs;
use nexus_workbench::event::ThreadSummary;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// One deferred Workbench call: its name, its arguments and where its answer goes.
pub struct Request {
    pub name: &'static str,
    pub args: Value,
    pub answer: oneshot::Sender<Result<Value, String>>,
}
#[derive(Clone, Default)]
pub struct Rpc {
    pending: Arc<Mutex<Vec<Request>>>,
    issued: Arc<Mutex<Vec<&'static str>>>,
}
impl Rpc {
    pub fn runs(&self, source: &str) -> Runs {
        self.runs_at(nexus_desktop_sessions::runs::Source::Machine(source.into()))
    }
    pub fn runs_at(&self, source: nexus_desktop_sessions::runs::Source) -> Runs {
        let rpc = self.clone();
        Runs::deferred_source(
            source,
            Arc::new(move |name, args| {
                let (answer, read) = oneshot::channel();
                rpc.issued.lock().unwrap().push(name);
                rpc.pending.lock().unwrap().push(Request { name, args, answer });
                read
            }),
        )
    }
    pub fn take(&self, name: &str) -> Request {
        let mut pending = self.pending.lock().unwrap();
        let at = pending
            .iter()
            .position(|request| request.name == name)
            .unwrap_or_else(|| panic!("missing deferred {name}"));
        pending.remove(at)
    }
    pub fn count(&self, name: &str) -> usize {
        self.issued
            .lock()
            .unwrap()
            .iter()
            .filter(|issued| **issued == name)
            .count()
    }
    pub fn poll(&self, id: &str, parent: &str) {
        self.take("wb_thread_events").answer.send(Ok(json!([]))).unwrap();
        self.take("wb_overview")
            .answer
            .send(Ok(json!({"threads":[summary(id,parent)]})))
            .unwrap();
    }
}
pub fn summary(id: &str, parent: &str) -> ThreadSummary {
    serde_json::from_value(
        json!({"id":id,"projectId":"p","title":"Side question","agent":"codex","model":null,
        "permissionMode":"default","via":"nexus","status":"idle","costUsd":0.,"nexusSessions":[],
        "createdAt":100,"updatedAt":100,"archived":false,"sideChat":true,"sourceThreadId":parent}),
    )
    .unwrap()
}

/// An attached file of `size` bytes.
pub fn attachment(id: u64, size: usize) -> nexus_desktop_services::attachments::Attachment {
    nexus_desktop_services::attachments::Attachment {
        artifact: None,
        id,
        name: format!("file-{id}.bin"),
        bytes: Arc::new(vec![7; size]),
        media_type: None,
        thumbnail: None,
    }
}
