//! Bot runs on the person's plan: what the app says when it asks, and the account each run's machine gets.

use super::super::plan_accounts::tests::{Rig, first, work_token};
use super::*;

impl Rig {
    /// Each claim the app made, the latest last.
    fn claims(&self) -> Vec<Value> {
        let calls = self.gateway.calls().into_iter();
        calls
            .filter(|call| call.path == "/bots/plan/claim")
            .map(|call| call.body)
            .collect()
    }

    /// The sign-in each machine's setup brings, by the account kept for the machine.
    async fn sign_ins(&self) -> Vec<(Option<String>, String)> {
        let inner = &self.cloud.inner;
        let owner = inner.owner().expect("signed in");
        let mut all = Vec::new();
        for machine in inner.cloud_machines() {
            let setup = inner.provision_for(owner, &machine.id).await.expect("a setup");
            let account = machine.cloud.expect("a cloud machine").claude_primary;
            all.push((account, setup.agent_env.unwrap_or_default()));
        }
        all.sort();
        all
    }
}

fn env(token: &str) -> String {
    format!("CLAUDE_CODE_OAUTH_TOKEN={token}\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_bots_run_gets_the_account_picked_for_it() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    rig.cloud.set_bot_account("bot_picked", &work).expect("picked");
    rig.gateway.wait_for_plan(&["bot_picked", "bot_other"]);

    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(2));

    assert_eq!(
        rig.sign_ins().await,
        [(None, env(&first())), (Some(work.clone()), env(&work_token()))]
    );
    let sent = format!("{:?}", rig.claims());
    assert!(!sent.contains(&first()) && !sent.contains(&work_token()), "{sent}");

    // Removed: the bot is back on the account every machine gets, and so is its machine.
    rig.cloud.claude_account_remove(&work).expect("removed");
    assert_eq!(rig.cloud.bot_account("bot_picked"), "");
    let sign_ins = rig.sign_ins().await;
    assert!(sign_ins.iter().all(|(_, sent)| *sent == env(&first())), "{sign_ins:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_says_which_agents_have_a_plan_and_when_it_is_used_up() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    rig.gateway.wait_for_plan(&["bot_1"]);
    let later = now_ms() + 60_000;
    rig.cloud.set_used_up(HashMap::from([(String::new(), later)]));
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(0));
    // The account picked for a bot has some left.
    rig.cloud.set_bot_account("bot_1", &work).expect("picked");
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(1));

    rig.cloud.claude_clear().expect("cleared");
    rig.cloud.claude_account_remove(&work).expect("removed");
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(0));

    let claims = rig.claims();
    let said: Vec<(&Value, &Value)> = claims
        .iter()
        .map(|claim| (&claim["agents"], &claim["usedUpUntilMs"]))
        .collect();
    let (claude, none) = (json!([CLAUDE]), json!([]));
    assert_eq!(said.first(), Some(&(&claude, &json!(later))));
    assert_eq!(said.get(1), Some(&(&claude, &Value::Null)));
    assert_eq!(said.last(), Some(&(&none, &Value::Null)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gateway_without_the_route_is_not_asked_again() {
    let rig = Rig::start().await;
    for _ in 0..2 {
        assert_eq!(rig.cloud.claim_bot_runs().await, Ok(0));
    }
    assert_eq!(rig.claims().len(), 1);
}
