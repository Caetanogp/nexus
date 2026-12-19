//! More Claude accounts: saved for one sign-in, sent only to the machine a pick names, and removed from it after.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use nexus_client::{Client, ClientOptions};
use nexus_desktop_core::settings::Settings;
use nexus_remote::client::Pushed;
use nexus_remote::install::{Fetch, Source};
use nexus_remote::machine::Sink;
use serde_json::{Value, json};

use super::*;
use crate::fake::{Config, FakeBoat};
use crate::fake_gateway::{FakeGateway, GatewayConfig};

const SIGN_IN: &str = "first-sign-in";
const SIGN_IN_OTHER: &str = "second-sign-in";

/// A made-up setup token for account `name`. Its prefix is put together here, so no line of this file looks like a
/// real one.
fn setup_token(name: &str) -> String {
    format!(
        "{}-{}-fake-{name}-account-for-this-test",
        ["sk", "ant"].join("-"),
        "oat01"
    )
}

pub(in crate::desktop) fn first() -> String {
    setup_token("first")
}

pub(in crate::desktop) fn work_token() -> String {
    setup_token("work")
}

fn spare_token() -> String {
    setup_token("spare")
}

struct TestEnv {
    settings: Mutex<Settings>,
    vault: Vault,
    client: Mutex<Client>,
    data: PathBuf,
}

struct NoSink;

impl Sink for NoSink {
    fn retire_draft(&self, _thread: &str, _target: nexus_workbench::draft_boundary::DraftTarget<'_>) {}

    fn push(&self, _push: &Pushed) {}
    fn status(&self, _status: &Status) {}
}

impl CloudEnv for TestEnv {
    fn settings(&self) -> Settings {
        self.settings.lock().expect("settings").clone()
    }

    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        change(&mut self.settings.lock().expect("settings"));
        Ok(())
    }

    fn vault(&self) -> Vault {
        self.vault.clone()
    }

    fn gateway(&self) -> Option<Client> {
        Some(self.client.lock().expect("client").clone())
    }

    fn emit(&self, _event: &str, _payload: Value) {}

    fn sink(&self, _machine: &str) -> Arc<dyn Sink> {
        Arc::new(NoSink)
    }

    /// A release build's host: it is reached through Gateway.
    fn source(&self) -> Source {
        Source::release("http://127.0.0.1:1", "1.0.0+test", None)
    }

    fn fetch(&self) -> Option<Fetch> {
        None
    }

    fn data_dir(&self) -> PathBuf {
        self.data.clone()
    }
}

pub(in crate::desktop) struct Rig {
    env: Arc<TestEnv>,
    pub(in crate::desktop) cloud: Cloud,
    pub(in crate::desktop) gateway: FakeGateway,
    _boat: FakeBoat,
}

fn client(gateway: &FakeGateway, token: &str) -> Client {
    let mut options = ClientOptions::new(&gateway.url());
    options.api_key = Some(token.into());
    Client::new(options)
}

impl Rig {
    pub(in crate::desktop) async fn start() -> Rig {
        let boat = FakeBoat::start(Config::default()).await.expect("the fake boat");
        let gateway = FakeGateway::start(GatewayConfig {
            tokens: vec![SIGN_IN.into(), SIGN_IN_OTHER.into()],
            boat_url: boat.url(),
            boat_key: "boat_fake".into(),
            capacity: None,
        })
        .await
        .expect("the fake Gateway");
        let env = Arc::new(TestEnv {
            settings: Mutex::new(Settings::default()),
            vault: Vault::Memory(Default::default()),
            client: Mutex::new(client(&gateway, SIGN_IN)),
            data: std::env::temp_dir().join(format!("nexus-plan-accounts-{}", uuid::Uuid::new_v4().simple())),
        });
        let cloud = Cloud::new(env.clone(), Options::default());
        cloud.set_host_online_wait(Duration::from_millis(1500));
        cloud.claude_set(&first()).expect("the first account");
        Rig {
            env,
            cloud,
            gateway,
            _boat: boat,
        }
    }

    /// A machine whose host is online at Gateway.
    async fn machine(&self) -> String {
        let body = json!({ "repo": "acme/web", "agent": "claude", "prompt": "Fix the login" });
        let client = self.env.gateway().expect("signed in");
        let session = client.post("/v1/sessions", body).await.expect("a session");
        let id = session["machine"]["id"].as_str().expect("its machine").to_string();
        let owner = self.cloud.inner.owner().expect("signed in");
        let provider = self.cloud.inner.provider(owner).expect("Gateway");
        wait_ready(&*provider, &id, WAKE_DEADLINE, |_| {}).await.expect("ready");
        self.gateway.host_online(&id);
        self.cloud.sync().await.expect("the machine list");
        id
    }

    /// Saves an account and returns its id.
    pub(in crate::desktop) fn add(&self, label: &str, token: &str) -> String {
        let account = self.cloud.claude_account_add(label, token).expect("saved");
        account.claude_accounts.last().expect("listed").id.clone()
    }

    /// Every setup machine `id`'s host took, the latest last.
    fn setups(&self, id: &str) -> Vec<Value> {
        let calls = self.gateway.host_calls(id).into_iter();
        calls.filter(|(call, _)| call == CALL).map(|(_, args)| args).collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.cloud.shutdown();
        let _ = std::fs::remove_dir_all(&self.env.data);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_picked_account_goes_and_only_to_the_machine_it_was_picked_on() {
    let rig = Rig::start().await;
    let (work, spare) = (rig.add("Work", &work_token()), rig.add("Spare", &spare_token()));
    let (picked, other) = (rig.machine().await, rig.machine().await);
    rig.gateway
        .set_host_answer(json!({ PLAN_ACCOUNTS_REPORT: { work.clone(): "written" } }));

    rig.cloud
        .use_claude_account(&picked, &work)
        .await
        .expect("the host took it");

    let last = rig.setups(&picked).pop().expect("a setup");
    assert_eq!(
        last["planAccounts"],
        json!([{ "agent": "claude", "id": work, "token": work_token() }])
    );
    assert_eq!(
        last["agentEnv"],
        format!("{}={}\n", "CLAUDE_CODE_OAUTH_TOKEN", first()),
        "the rest of the setup goes with it, so the machine keeps it"
    );
    let sent = format!(
        "{:?}{:?}",
        rig.gateway.host_calls(&picked),
        rig.gateway.host_calls(&other)
    );
    assert!(
        !sent.contains(&spare_token()) && !sent.contains(&spare),
        "an account not picked"
    );
    let elsewhere = format!("{:?}", rig.gateway.host_calls(&other));
    assert!(!elsewhere.contains(&work_token()), "another machine");
    // Nothing on this computer but the keychain holds a token.
    let settings = serde_json::to_string(&rig.env.settings()).expect("json");
    assert!(!settings.contains(&work_token()) && !settings.contains(&spare_token()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removed_account_is_removed_from_the_machine_that_had_it() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    let machine = rig.machine().await;
    rig.gateway
        .set_host_answer(json!({ PLAN_ACCOUNTS_REPORT: { work.clone(): "written" } }));
    rig.cloud.use_claude_account(&machine, &work).await.expect("taken");

    let after = rig.cloud.claude_account_remove(&work).expect("removed");
    assert!(after.claude_accounts.is_empty());
    assert_eq!(rig.env.vault.get(&entry(&work)), None);

    let owner = rig.cloud.inner.owner().expect("signed in");
    let next = rig.cloud.inner.provision_for(owner, &machine).await.expect("a setup");
    assert_eq!(
        next.plan_accounts,
        [PlanAccount {
            agent: SessionAgent::Claude,
            id: work.clone(),
            token: None,
        }]
    );
    let refused = rig.cloud.use_claude_account(&machine, &work).await;
    assert_eq!(refused, Err(NOT_SAVED.to_string()));
}

/// A host older than this app answers the setup and says nothing of the account: the pick fails with the way on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_that_does_not_know_accounts_refuses_the_pick() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    let machine = rig.machine().await;
    let refused = rig.cloud.use_claude_account(&machine, &work).await;
    assert_eq!(refused, Err(OLD_HOST.to_string()));
    // The account every machine gets needs nothing sent.
    let before = rig.setups(&machine).len();
    assert_eq!(rig.cloud.use_claude_account(&machine, "").await, Ok(()));
    assert_eq!(rig.setups(&machine).len(), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_own_server_gets_no_account() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    let machine = rig.machine().await;
    rig.cloud
        .inner
        .update_cloud(&machine, |cloud| cloud.provider = "own".into());
    let before = rig.gateway.host_calls(&machine).len();
    let refused = rig.cloud.use_claude_account(&machine, &work).await;
    assert_eq!(refused, Err(OWN_SERVER.to_string()));
    assert_eq!(rig.gateway.host_calls(&machine).len(), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_sign_in_forgets_every_account() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    assert!(rig.cloud.claude_account_add("  ", &spare_token()).is_err(), "no name");
    assert!(
        rig.cloud.claude_account_add("Spare", "not-a-setup-token").is_err(),
        "no setup token"
    );
    assert_eq!(rig.env.vault.get(&entry(&work)), Some(work_token()));

    *rig.env.client.lock().expect("client") = client(&rig.gateway, SIGN_IN_OTHER);
    rig.cloud.session_changed();

    assert_eq!(rig.env.vault.get(&entry(&work)), None);
    assert!(rig.cloud.account_now().claude_accounts.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_starts_its_machine_on_the_account_it_names_and_gateway_is_not_told() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    let start = |key: &str, account: Option<String>| sessions::SessionStart {
        target: sessions::Target::Repo("acme/web".into()),
        agent: "claude".into(),
        model: None,
        permission_mode: "default".into(),
        effort: None,
        prompt: "Fix the login".into(),
        title: "Fix the login".into(),
        key: key.into(),
        payer: "plan",
        app_creation_id: None,
        account,
    };
    let env = |token: &str| Some(format!("CLAUDE_CODE_OAUTH_TOKEN={token}\n"));
    let owner = rig.cloud.inner.owner().expect("signed in");
    let mut machines = Vec::new();
    for (key, account, token) in [("req-1", Some(work.clone()), work_token()), ("req-2", None, first())] {
        let started = rig
            .cloud
            .start_session(&start(key, account.clone()))
            .await
            .expect("started");
        let machine = started.machine.expect("its machine").machine.id;
        assert_eq!(rig.cloud.machine_account(&machine), Some(account.unwrap_or_default()));
        let setup = rig.cloud.inner.provision_for(owner, &machine).await.expect("a setup");
        assert_eq!(setup.agent_env, env(&token));
        machines.push(machine);
    }
    let sent = format!("{:?}", rig.gateway.calls());
    assert!(!sent.contains(&work) && !sent.contains(&work_token()), "{sent}");

    // A session there can move to the main account, under an id of its own on that machine.
    let inner = &rig.cloud.inner;
    inner.update_cloud(&machines[0], |cloud| cloud.claude_accounts.push(MAIN.into()));
    let sent = |inner: &Inner| inner.plan_accounts(owner, &machines[0]).expect("accounts");
    assert_eq!(sent(inner)[0].token, Some(first()));
    rig.cloud.claude_clear().expect("cleared");
    assert_eq!(sent(inner)[0].token, None, "removed there too");
}

/// Gateway may name a start's machine only later: the list brings it, with the session it is for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_the_list_brings_later_gets_its_sessions_account() {
    let rig = Rig::start().await;
    let work = rig.add("Work", &work_token());
    let body = json!({ "repo": "acme/web", "agent": "claude", "prompt": "Fix the login" });
    let session = rig
        .env
        .gateway()
        .expect("signed in")
        .post("/v1/sessions", body)
        .await
        .expect("a session");
    let id = session["id"].as_str().expect("its id");
    rig.cloud.inner.bot_runs.keep_account(id, &work);
    rig.cloud.sync().await.expect("the machine list");
    let machine = session["machine"]["id"].as_str().expect("its machine");
    assert_eq!(rig.cloud.machine_account(machine), Some(work));
}
