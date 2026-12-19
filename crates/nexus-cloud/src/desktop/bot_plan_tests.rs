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

    /// Login `a_2` approved for Cloud, as its Set up does: answers its cloud account.
    fn approve_work(&self) -> String {
        let account = self
            .cloud
            .claude_approve(Some("a_2"), "Work", &work_token())
            .expect("approved");
        account.claude_accounts.last().expect("listed").id.clone()
    }
}

fn env(token: &str) -> String {
    format!("CLAUDE_CODE_OAUTH_TOKEN={token}\n")
}

/// This computer's two logins: the agent's own and `a_2`, with what each has left and until when it is used up.
fn logins(active: &str, switching: bool, own: (f64, Option<i64>), work: (f64, Option<i64>)) -> PlanLogins {
    let login = |login: &str, (left, used_up_until): (f64, Option<i64>)| PlanLogin {
        login: login.into(),
        left: Some(left),
        used_up_until,
    };
    PlanLogins {
        active: active.into(),
        switching,
        logins: vec![login("", own), login("a_2", work)],
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_bots_run_gets_the_login_pinned_for_it() {
    let rig = Rig::start().await;
    let work = rig.approve_work();
    rig.cloud.set_plan_logins(logins("a_2", true, (90., None), (10., None)));
    rig.cloud.set_bot_login("bot_picked", Some("a_2")).expect("pinned");
    rig.gateway.wait_for_plan(&["bot_picked", "bot_other"]);

    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(2));

    assert_eq!(
        rig.sign_ins().await,
        [(None, env(&first())), (Some(work.clone()), env(&work_token()))]
    );
    let sent = format!("{:?}", rig.claims());
    assert!(!sent.contains(&first()) && !sent.contains(&work_token()), "{sent}");

    // Its approval removed: the login has none here, so the bot is back on the token every machine gets.
    rig.cloud.claude_account_remove(&work).expect("removed");
    assert_eq!(rig.cloud.bot_account("bot_picked"), "");
    assert_eq!(
        rig.cloud.bot_accounts("bot_picked").pinned.as_deref(),
        Some("a_2"),
        "the pin stays"
    );
    let sign_ins = rig.sign_ins().await;
    assert!(sign_ins.iter().all(|(_, sent)| *sent == env(&first())), "{sign_ins:?}");
}

/// A bot with no pin follows the login new sessions start on; with switching on, it takes the ready login with the
/// most left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_follows_new_sessions_and_switches_with_them() {
    let rig = Rig::start().await;
    let work = rig.approve_work();
    assert_eq!(
        rig.cloud.bot_account("bot_1"),
        "",
        "nothing read yet: the agent's own login"
    );
    rig.cloud
        .set_plan_logins(logins("a_2", false, (90., None), (10., None)));
    assert_eq!(rig.cloud.bot_account("bot_1"), work, "the login new sessions start on");
    assert_eq!(rig.cloud.bot_accounts("bot_1").pinned, None);

    rig.cloud.set_plan_logins(logins("a_2", true, (90., None), (10., None)));
    assert_eq!(rig.cloud.bot_account("bot_1"), "", "switching: the most left");
    let later = now_ms() + 60_000;
    rig.cloud
        .set_plan_logins(logins("", true, (90., Some(later)), (10., None)));
    assert_eq!(rig.cloud.bot_account("bot_1"), work, "never a used-up one");
}

/// A pin saved before logins were kept is a cloud account's id: it reads as the login that account was approved from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_pin_reads_as_its_login() {
    let rig = Rig::start().await;
    let work = rig.approve_work();
    let old = rig.add("Pasted", &work_token());
    rig.cloud
        .set_bot_login("bot_old", Some(&work))
        .expect("saved as before");
    rig.cloud
        .set_bot_login("bot_pasted", Some(&old))
        .expect("saved as before");
    assert_eq!(rig.cloud.bot_accounts("bot_old").pinned.as_deref(), Some("a_2"));
    assert_eq!(rig.cloud.bot_account("bot_old"), work);
    assert_eq!(
        rig.cloud.bot_accounts("bot_pasted").pinned,
        None,
        "an account from no login here: the bot follows new sessions"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_says_which_agents_have_a_plan_and_when_it_is_used_up() {
    let rig = Rig::start().await;
    let work = rig.approve_work();
    rig.gateway.wait_for_plan(&["bot_1"]);
    let later = now_ms() + 60_000;
    rig.cloud
        .set_plan_logins(logins("", false, (0., Some(later)), (50., None)));
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(0));
    // The login pinned for a bot has some left.
    rig.cloud.set_bot_login("bot_1", Some("a_2")).expect("pinned");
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

/// With switching off, a bot with no pin runs on the login new sessions start on: the claim waits while that one is
/// used up, whatever the agent's own login has left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_switching_the_claim_counts_the_login_new_sessions_start_on() {
    let rig = Rig::start().await;
    let work = rig.approve_work();
    rig.gateway.wait_for_plan(&["bot_1"]);
    let later = now_ms() + 60_000;
    rig.cloud
        .set_plan_logins(logins("a_2", false, (90., None), (0., Some(later))));
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(0), "a_2 is used up");
    rig.cloud
        .set_plan_logins(logins("a_2", false, (0., Some(later)), (40., None)));
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(1), "a_2 has some left");
    let said: Vec<Value> = rig
        .claims()
        .iter()
        .map(|claim| claim["usedUpUntilMs"].clone())
        .collect();
    // The second ask claims one run, then asks again with the same body and finds none.
    assert_eq!(said, [json!(later), Value::Null, Value::Null]);
    let sign_ins = rig.sign_ins().await;
    assert_eq!(
        sign_ins,
        [(Some(work), env(&work_token()))],
        "the login new sessions start on"
    );
}

/// With switching on, a run can take any ready login: the claim waits only while every one is used up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_switching_the_claim_counts_every_ready_login() {
    let rig = Rig::start().await;
    let work = rig.approve_work();
    rig.gateway.wait_for_plan(&["bot_1"]);
    let (sooner, later) = (now_ms() + 30_000, now_ms() + 60_000);
    rig.cloud
        .set_plan_logins(logins("", true, (0., Some(later)), (0., Some(sooner))));
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(0));
    rig.cloud
        .set_plan_logins(logins("", true, (0., Some(later)), (40., None)));
    assert_eq!(rig.cloud.claim_bot_runs().await, Ok(1));
    let said: Vec<Value> = rig
        .claims()
        .iter()
        .map(|claim| claim["usedUpUntilMs"].clone())
        .collect();
    // The second ask claims one run, then asks again with the same body and finds none.
    assert_eq!(said, [json!(sooner), Value::Null, Value::Null]);
    let sign_ins = rig.sign_ins().await;
    assert_eq!(sign_ins, [(Some(work), env(&work_token()))], "the login with some left");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gateway_without_the_route_is_not_asked_again() {
    let rig = Rig::start().await;
    for _ in 0..2 {
        assert_eq!(rig.cloud.claim_bot_runs().await, Ok(0));
    }
    assert_eq!(rig.claims().len(), 1);
}
