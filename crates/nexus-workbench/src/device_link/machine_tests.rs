//! The vouch's two halves, and the computer a vouched run keeps.

use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use nexus_client::e2e::DeviceKey;

use super::*;
use crate::Result;
use crate::computer::Info;
use crate::session_sync::{Batch, ContentKey, ContentPolicy, LinkAccess, Policy};

struct Key;

impl ContentKey for Key {
    fn epoch(&self) -> u64 {
        0
    }
    fn seal(&self, _: &str, _: u64, plaintext: &[u8]) -> Result<Vec<u8>> {
        Ok(plaintext.to_vec())
    }
}

/// One device of a person: it signs with its own key, and keeps the vouch it was asked to send.
struct Device {
    identity: Identity,
    access: LinkAccess,
    id: String,
    key: DeviceKey,
    sent: Mutex<Option<(String, String, MachineProof)>>,
    gateway_says: std::result::Result<(), String>,
}

fn device(person: &str, id: &str) -> Device {
    Device {
        identity: Identity {
            scope: "gw|org".into(),
            user: person.into(),
        },
        access: LinkAccess {
            gateway: "https://gw.example/".into(),
            tenant_id: "org".into(),
            person_id: person.into(),
            token: "token".into(),
            client: "test".into(),
        },
        id: id.into(),
        key: DeviceKey::generate(),
        sent: Mutex::new(None),
        gateway_says: Ok(()),
    }
}

impl Backend for Device {
    fn identity(&self) -> &Identity {
        &self.identity
    }
    fn allow_local_cache(&self) -> bool {
        true
    }
    fn policy(&self) -> BoxFuture<'_, Result<Policy>> {
        Box::pin(async {
            Ok(Policy {
                content: ContentPolicy::UserOnly,
            })
        })
    }
    fn head(&self, _: &str) -> BoxFuture<'_, Result<Option<u64>>> {
        Box::pin(async { Ok(None) })
    }
    fn key(&self, _: &str, _: Option<u64>, _: ContentPolicy) -> BoxFuture<'_, Result<Arc<dyn ContentKey>>> {
        Box::pin(async { Ok(Arc::new(Key) as Arc<dyn ContentKey>) })
    }
    fn append(&self, _: Batch) -> BoxFuture<'_, Result<u64>> {
        Box::pin(async { Ok(0) })
    }
    fn delete(&self, _: &str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }
    fn link_access(&self) -> Option<LinkAccess> {
        Some(self.access.clone())
    }
    fn link_device(&self) -> BoxFuture<'_, Result<String>> {
        let id = self.id.clone();
        Box::pin(async move { Ok(id) })
    }
    fn link_sign(&self, message: &[u8]) -> Option<[u8; 64]> {
        Some(self.key.sign(std::str::from_utf8(message).ok()?))
    }
    fn vouch_machine_device<'a>(
        &'a self,
        computer_id: &'a str,
        device_id: &'a str,
        proof: &'a MachineProof,
    ) -> BoxFuture<'a, Result<()>> {
        *self.sent.lock().expect("sent") = Some((computer_id.into(), device_id.into(), proof.clone()));
        let answer = self.gateway_says.clone();
        Box::pin(async move { answer })
    }
}

fn offer() -> Offer {
    Offer {
        computer_id: "c_desk".into(),
        runner_device_id: "dev_desk".into(),
        name: "Mac".into(),
        generation: 2,
    }
}

/// The desktop host's state: its runner device `desktop`, on computer `c_desk`.
fn desktop_state(desktop: Arc<Device>) -> State {
    State {
        access: desktop.access.clone(),
        device: desktop.id.clone(),
        info: Info {
            available: true,
            computer_id: "c_desk".into(),
            name: "Mac".into(),
            enabled: true,
            scope: None,
            runner_device_id: Some(desktop.id.clone()),
            generation: 2,
        },
        backend: desktop,
        switch: true,
        enabled: true,
        untrusted: false,
    }
}

async fn run_half(run: &Device) -> Vouch {
    match proof(run, &offer()).await {
        Some(Answer::Proof(vouch)) => vouch,
        other => panic!("the run's half: {other:?}"),
    }
}

/// The run signs with its device and the desktop with the runner's: Gateway can check each half against its own device,
/// over the same text.
#[tokio::test]
async fn the_desktop_sends_both_halves_and_gateway_can_check_each() {
    let run = device("person-a", "dev_cli");
    let desktop = Arc::new(device("person-a", "dev_desk"));
    let half = run_half(&run).await;
    assert_eq!(half.device_id, "dev_cli");
    vouch(&desktop_state(desktop.clone()), &half)
        .await
        .expect("Gateway took it");
    let (computer, vouched, body) = desktop.sent.lock().expect("sent").clone().expect("a PUT");
    assert_eq!((computer.as_str(), vouched.as_str()), ("c_desk", "dev_cli"));
    assert_eq!(body.issued_at, half.issued_at);
    let text = nexus_link::auth::same_machine_proof(
        "https://gw.example",
        "org",
        "person-a",
        "c_desk",
        "dev_desk",
        "dev_cli",
        &body.issued_at,
    );
    assert!(
        nexus_link::auth::verify(&desktop.key.signing_key(), text.as_bytes(), &body.runner_signature),
        "the runner's half"
    );
    assert!(
        nexus_link::auth::verify(&run.key.signing_key(), text.as_bytes(), &body.device_signature),
        "the run's half"
    );
}

/// Another person's run signs for its own person: its half never checks against this desktop's account.
#[tokio::test]
async fn a_strangers_half_does_not_check_against_the_desktops_account() {
    let stranger = device("person-b", "dev_cli");
    let desktop = Arc::new(device("person-a", "dev_desk"));
    let half = run_half(&stranger).await;
    vouch(&desktop_state(desktop.clone()), &half).await.expect("sent");
    let (_, _, body) = desktop.sent.lock().expect("sent").clone().expect("a PUT");
    let text = nexus_link::auth::same_machine_proof(
        "https://gw.example",
        "org",
        "person-a",
        "c_desk",
        "dev_desk",
        "dev_cli",
        &body.issued_at,
    );
    assert!(!nexus_link::auth::verify(
        &stranger.key.signing_key(),
        text.as_bytes(),
        &body.device_signature
    ));
}

#[tokio::test]
async fn gateways_refusal_comes_back_and_the_runner_needs_no_vouch() {
    let run = device("person-a", "dev_cli");
    let mut desktop = device("person-a", "dev_desk");
    desktop.gateway_says = Err("device_not_trusted".into());
    let half = run_half(&run).await;
    assert_eq!(
        vouch(&desktop_state(Arc::new(desktop)), &half).await,
        Err("device_not_trusted".into())
    );
    let same = device("person-a", "dev_desk");
    assert_eq!(proof(&same, &offer()).await, Some(Answer::Runner));
}

#[test]
fn a_kept_computer_reads_back_only_for_its_account_until_forgotten() {
    let root = std::env::temp_dir().join(format!("nexus-machine-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("folder");
    let store = root.join("computer.sqlite3");
    let (a, b) = (
        device("person-a", "dev_cli").identity,
        device("person-b", "dev_cli").identity,
    );
    assert_eq!(kept(&store, &a), None);
    keep(&store, &a, &offer());
    assert_eq!(kept(&store, &a), Some(offer()));
    assert_eq!(kept(&store, &b), None, "another account's");
    forget(&store, &a, "c_other");
    assert_eq!(kept(&store, &a), Some(offer()), "another computer's refusal");
    forget(&store, &b, "c_desk");
    assert_eq!(kept(&store, &a), Some(offer()), "another account's refusal");
    forget(&store, &a, "c_desk");
    assert_eq!(kept(&store, &a), None);
    assert_eq!(parse(&a, "gw|org\nperson-a\nnot json"), None);
    let json = |computer: &str| {
        format!(
            r#"gw|org{0}person-a{0}{{"computerId":"{computer}","runnerDeviceId":"d","name":"","generation":0}}"#,
            '\n'
        )
    };
    assert!(parse(&a, &json("c_1")).is_some());
    assert_eq!(parse(&a, &json("../x")), None, "an id that cannot go in a path");
    let _ = std::fs::remove_dir_all(&root);
}
