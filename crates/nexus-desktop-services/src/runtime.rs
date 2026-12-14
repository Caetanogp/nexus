//! The one Tokio runtime the Code sessions, the workbench and the OS hooks share (`will_sleep.rs`).

use std::sync::OnceLock;

/// The runtime the workbench and its agents run on, for as long as the process: tasks hold the workbench, and a
/// runtime dropped on its own worker thread would panic.
pub fn runtime() -> tokio::runtime::Handle {
    static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("nexus-code")
                .enable_all()
                .build()
                .expect("the Code sessions runtime starts");
            Box::leak(Box::new(runtime)).handle().clone()
        })
        .clone()
}
