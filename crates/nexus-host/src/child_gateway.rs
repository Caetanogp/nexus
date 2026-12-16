use std::sync::Arc;

use futures::future::BoxFuture;
use nexus_workbench::linked::cloud::{CloudRefusal, CloudSession, CloudSessions, CloudStart};
use nexus_workbench::linked::local_child::{
    Delivered, GatewayLocalChildren, LocalChildren as LocalRoutes, Queued, Turn,
};
use serde_json::Value;

use crate::secrets::{UNAVAILABLE, Unavailable, UploadSecrets};

fn unavailable(_: Unavailable) -> CloudRefusal {
    CloudRefusal {
        status: 0,
        code: None,
        message: UNAVAILABLE.into(),
    }
}

/// A cloud child's routes, with its prompts, titles and messages redacted before they leave the machine.
pub(crate) struct CloudChildren(pub Arc<dyn CloudSessions>, pub UploadSecrets);

impl CloudSessions for CloudChildren {
    fn start(&self, mut start: CloudStart) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let (gateway, secrets) = (self.0.clone(), self.1.clone());
        Box::pin(async move {
            start.check_agent()?;
            let redactor = secrets.snapshot().await.map_err(unavailable)?;
            redactor.content(&mut start.prompt).map_err(unavailable)?;
            redactor.content(&mut start.title).map_err(unavailable)?;
            gateway.start(start).await
        })
    }

    fn read(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.0.read(id)
    }

    fn message(&self, id: String, mut text: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let (gateway, secrets) = (self.0.clone(), self.1.clone());
        Box::pin(async move {
            secrets
                .snapshot()
                .await
                .map_err(unavailable)?
                .content(&mut text)
                .map_err(unavailable)?;
            gateway.message(id, text).await
        })
    }

    fn stop(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.0.stop(id)
    }

    fn history(&self, machine: String, thread: String) -> BoxFuture<'static, Result<Value, CloudRefusal>> {
        self.0.history(machine, thread)
    }
}

pub(crate) struct LocalChildren(pub Arc<GatewayLocalChildren>, pub UploadSecrets);

impl LocalRoutes for LocalChildren {
    fn queue(&self, computer: String) -> BoxFuture<'static, Result<Vec<Queued>, CloudRefusal>> {
        self.0.queue(computer)
    }

    fn take(&self, session: String, computer: String) -> BoxFuture<'static, Result<i64, CloudRefusal>> {
        self.0.take(session, computer)
    }

    fn delivered(&self, session: String, mut delivered: Delivered) -> BoxFuture<'static, Result<(), CloudRefusal>> {
        let (gateway, secrets) = (self.0.clone(), self.1.clone());
        Box::pin(async move {
            let redactor = secrets.snapshot().await.map_err(unavailable)?;
            match &mut delivered.error {
                Some(error) => redactor.content(error),
                None => redactor.require_available(),
            }
            .map_err(unavailable)?;
            gateway.delivered(session, delivered).await
        })
    }

    fn turn(&self, session: String, mut turn: Turn) -> BoxFuture<'static, Result<(), CloudRefusal>> {
        let (gateway, secrets) = (self.0.clone(), self.1.clone());
        Box::pin(async move {
            secrets
                .snapshot()
                .await
                .map_err(unavailable)?
                .content(&mut turn.text)
                .map_err(unavailable)?;
            gateway.turn(session, turn).await
        })
    }
}
