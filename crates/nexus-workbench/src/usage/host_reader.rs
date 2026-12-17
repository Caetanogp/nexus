use std::sync::OnceLock;

use futures::future::BoxFuture;

use crate::Result;
use crate::plans::PlanUsage;

/// Reads the current plan limits. Call it off the app thread.
pub type PlanReader = fn() -> Result<Vec<PlanUsage>>;

#[derive(Default)]
struct ServiceReader(OnceLock<PlanReader>);

static SERVICE_READER: ServiceReader = ServiceReader(OnceLock::new());

/// Set the Desktop service's usage reader once, before it starts accepting sessions.
pub fn install_service_usage_reader(read: PlanReader) {
    if SERVICE_READER.0.set(read).is_err() {
        eprintln!("The service's usage reader was already set.");
    }
}

/// Run a blocking plan reader on the host's blocking pool.
pub fn run_plan_reader(read: PlanReader) -> BoxFuture<'static, Vec<PlanUsage>> {
    Box::pin(async move {
        tokio::task::spawn_blocking(read)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    })
}

pub(super) fn read_usage_plans(
    host_reader: impl FnOnce() -> BoxFuture<'static, Vec<PlanUsage>>,
) -> BoxFuture<'static, Vec<PlanUsage>> {
    SERVICE_READER.read(host_reader)
}

impl ServiceReader {
    fn read(
        &self,
        host_reader: impl FnOnce() -> BoxFuture<'static, Vec<PlanUsage>>,
    ) -> BoxFuture<'static, Vec<PlanUsage>> {
        self.0.get().copied().map_or_else(host_reader, run_plan_reader)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::SessionAgent;

    #[tokio::test]
    async fn the_service_reads_usage_without_calling_the_hosts_rotation_probe() {
        let reader = ServiceReader(OnceLock::from(
            (|| Ok(vec![PlanUsage::signed_out(SessionAgent::Codex, None)])) as PlanReader,
        ));
        let plans = reader.read(|| panic!("the service must use its usage reader")).await;
        assert_eq!(plans[0].agent, SessionAgent::Codex);
    }

    #[tokio::test]
    async fn other_hosts_use_their_own_usage_reader() {
        let reader = ServiceReader::default();
        let plans = reader
            .read(|| Box::pin(async { vec![PlanUsage::signed_out(SessionAgent::Claude, None)] }))
            .await;
        assert_eq!(plans[0].agent, SessionAgent::Claude);
    }
}
