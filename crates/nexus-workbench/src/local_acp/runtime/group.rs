use std::{
    future::{Future as _, poll_fn},
    pin::pin,
    process::ExitStatus,
    sync::{Arc, Mutex},
    task::Poll,
};

use tokio::process::Child;

use crate::process;

#[derive(Clone)]
pub(super) struct Group(Arc<Mutex<Option<u32>>>);

impl Group {
    pub(super) fn new(child: &Child) -> Self {
        Self(Arc::new(Mutex::new(child.id())))
    }

    pub(super) fn terminate(&self) {
        process::terminate(*self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    }

    pub(super) fn kill(&self) {
        process::kill(*self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    }

    pub(super) async fn wait(&self, child: &mut Child) -> std::io::Result<ExitStatus> {
        let mut wait = pin!(child.wait());
        poll_fn(|cx| {
            // Retire the group in the poll that reaps the child, before a concurrent shutdown can signal it.
            let mut pid = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let result = wait.as_mut().poll(cx);
            if matches!(result, Poll::Ready(Ok(_))) {
                process::end_leftovers(pid.take());
            }
            result
        })
        .await
    }
}
