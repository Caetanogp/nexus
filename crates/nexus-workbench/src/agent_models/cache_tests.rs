use std::collections::VecDeque;
use std::path::PathBuf;

use futures::future::BoxFuture;

use super::*;
use crate::agent_models::Model;

struct Lists {
    answers: Mutex<VecDeque<Option<Vec<Model>>>>,
    delay: Duration,
}

fn probe_answers<const N: usize>(answers: [Option<Vec<Model>>; N]) -> Lists {
    Lists {
        answers: Mutex::new(answers.into()),
        delay: Duration::ZERO,
    }
}

impl Machine for Lists {
    fn tool_path(&self) -> String {
        String::new()
    }

    fn home(&self) -> Result<PathBuf> {
        Err("No home directory.".into())
    }

    fn agent(&self, agent: SessionAgent) -> AgentInfo {
        AgentInfo {
            agent,
            path: None,
            version: Some("1.5.23".into()),
            models: None,
            problem: None,
        }
    }

    fn subscriptions_allowed(&self) -> BoxFuture<'static, bool> {
        Box::pin(async { false })
    }

    fn discover_models(&self, info: &AgentInfo, _: &str) -> BoxFuture<'static, Option<Vec<Model>>> {
        if info.agent != SessionAgent::Antigravity {
            return Box::pin(async { None });
        }
        let models = self
            .answers
            .lock()
            .expect("catalog answers")
            .pop_front()
            .expect("expected catalog probe");
        let delay = self.delay;
        Box::pin(async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            models
        })
    }
}

fn list(id: &str) -> Vec<Model> {
    vec![Model {
        id: id.into(),
        name: id.into(),
        efforts: vec![],
        synthetic_default: false,
        resolved_id: None,
        fast: false,
    }]
}

#[tokio::test]
async fn custom_acp_model_discovery_is_refused() {
    let cache = Arc::new(Cache::new(Arc::new(probe_answers([]))));
    assert!(
        cache
            .get(SessionAgent::Acp)
            .await
            .is_err_and(|error| error.contains("Model discovery"))
    );
    assert_eq!(
        cache
            .get(SessionAgent::Nexus)
            .await
            .expect("Nexus machine information")
            .info
            .agent,
        SessionAgent::Nexus
    );
}

#[tokio::test]
async fn a_cold_miss_retries_discovery_immediately() {
    let machine = Arc::new(probe_answers([None, Some(list("neon"))]));
    let cache = Arc::new(Cache::new(machine));
    let agent = SessionAgent::Antigravity;
    assert!(cache.get(agent).await.expect("first probe").info.models.is_none());
    assert_eq!(
        cache.get(agent).await.expect("next probe").info.models,
        Some(list("neon"))
    );
}

#[tokio::test]
async fn failed_discovery_backs_off_without_extending_an_old_catalog() {
    let machine = Arc::new(probe_answers([Some(list("neon")), None, Some(list("carbon"))]));
    let cache = Arc::new(Cache::new(machine.clone()));
    let agent = SessionAgent::Antigravity;
    assert_eq!(
        cache.get(agent).await.expect("first probe").info.models,
        Some(list("neon"))
    );
    let stale = Instant::now() - UNKNOWN_MODEL_TTL;
    cache
        .entries
        .lock()
        .expect("entries")
        .get_mut(&agent)
        .expect("cached list")
        .at = stale;
    let old = cache.get(agent).await.expect("cached list");
    let failed = cache
        .refresh_unknown(agent, &old)
        .await
        .expect("old list after a failed refresh");
    assert_eq!(failed.at, stale);
    assert_eq!(failed.info.models, Some(list("neon")));
    assert_eq!(
        cache
            .refresh_unknown(agent, &old)
            .await
            .expect("back-off after refresh failure")
            .at,
        stale
    );
    assert_eq!(machine.answers.lock().expect("catalog answers").len(), 1);
    expire_probe(&cache, agent).await;
    assert_eq!(
        cache
            .refresh_unknown(agent, &old)
            .await
            .expect("retry after failure")
            .info
            .models,
        Some(list("carbon"))
    );
}

async fn expire_probe(cache: &Cache, agent: SessionAgent) {
    *cache.probes[&agent].lock().await.as_mut().expect("failed probe") -= UNKNOWN_MODEL_TTL;
}

#[tokio::test]
async fn unknown_model_refresh_reuses_the_catalog_a_concurrent_caller_refreshed() {
    let machine = Arc::new(probe_answers([Some(list("neon")), Some(list("carbon"))]));
    let cache = Arc::new(Cache::new(machine));
    let agent = SessionAgent::Antigravity;
    let fresh = cache.get(agent).await.expect("cached list");
    assert!(cache.refresh_unknown(agent, &fresh).await.is_none());
    cache
        .entries
        .lock()
        .expect("entries")
        .get_mut(&agent)
        .expect("cached list")
        .at = Instant::now() - UNKNOWN_MODEL_TTL;
    let old = cache.get(agent).await.expect("list within the normal TTL");
    let (one, two) = tokio::join!(cache.refresh_unknown(agent, &old), cache.refresh_unknown(agent, &old));
    assert_eq!(one.expect("first refresh").info.models, Some(list("carbon")));
    assert_eq!(two.expect("shared refresh").info.models, Some(list("carbon")));
}

#[tokio::test(start_paused = true)]
async fn the_picker_can_finish_a_discovery_past_the_tool_deadline() {
    let mut machine = probe_answers([Some(list("neon"))]);
    machine.delay = TOOL_DISCOVERY_TIMEOUT + Duration::from_secs(1);
    let cache = Arc::new(Cache::new(Arc::new(machine)));
    let agent = SessionAgent::Antigravity;
    let (tool, picker) = tokio::join!(cache.get(agent), cache.each(|_| {}));
    assert!(tool.is_err());
    let picker = picker.expect("picker catalog");
    let info = picker
        .iter()
        .find(|info| info.agent == agent)
        .expect("Antigravity catalog");
    assert_eq!(info.models, Some(list("neon")));
}
