//! Where a subsession runs: the agent's `location` is a request the person confirms on the start card, or settles with
//! a saved place ("Where new sessions run").
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;

use super::*;
use nexus_workbench::linked::cloud::{CloudRefusal, CloudSession, CloudSessions, CloudStart, Location};
use nexus_workbench::session_choice::{Preference, StartPlace};

/// A Gateway that keeps each cloud start and answers it as `cs_<n>`. Its clones share the starts.
#[derive(Default, Clone)]
struct FakeCloud {
    starts: Arc<Mutex<Vec<CloudStart>>>,
    /// Gateway's code for refusing every start, when set.
    refuse: Arc<Mutex<Option<String>>>,
}

impl FakeCloud {
    fn started(&self) -> usize {
        self.starts.lock().expect("starts").len()
    }
}

impl CloudSessions for FakeCloud {
    fn start(&self, start: CloudStart) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        let this = self.clone();
        Box::pin(async move {
            if let Some(code) = this.refuse.lock().expect("refuse").clone() {
                return Err(CloudRefusal {
                    status: 403,
                    code: Some(code),
                    message: "No cloud machine can start for this project.".into(),
                });
            }
            let mut starts = this.starts.lock().expect("starts");
            starts.push(start);
            Ok(CloudSession {
                id: format!("cs_{}", starts.len()),
                ..CloudSession::default()
            })
        })
    }
    fn read(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        Box::pin(async move {
            Ok(CloudSession {
                id,
                ..CloudSession::default()
            })
        })
    }
    fn message(&self, id: String, _: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.read(id)
    }
    fn stop(&self, id: String) -> BoxFuture<'static, Result<CloudSession, CloudRefusal>> {
        self.read(id)
    }
    fn history(&self, _: String, _: String) -> BoxFuture<'static, Result<Value, CloudRefusal>> {
        Box::pin(async { Ok(json!({"enabled": true, "events": []})) })
    }
}

/// A lead whose project is on GitHub, asking first unless `preference` says otherwise, with a cloud host when `cloud`.
async fn placed_lead(name: &str, preference: Preference, cloud: bool) -> (Lead, FakeCloud) {
    let s = setup_timed(name, timing());
    git(
        &s.root.join("repo"),
        &["remote", "add", "origin", "https://github.com/acme/site.git"],
    );
    s.workbench
        .set_session_start_preference(&s.project, preference)
        .expect("saved choice");
    let fake = FakeCloud::default();
    if cloud {
        *s.host.cloud.lock().expect("cloud") = Some(Arc::new(fake.clone()));
    }
    (lead_from(s, "Plan the release").await, fake)
}

fn start_at(key: &str, location: &str) -> Value {
    let mut call = start_call(key);
    call["params"]["arguments"]["location"] = json!(location);
    call
}

#[tokio::test]
async fn an_agents_cloud_request_asks_on_the_card_and_starts_in_the_cloud() {
    let (lead, fake) = placed_lead("place-cloud-card", Preference::Ask, true).await;
    let mut stream = open_call(&lead.at, &start_at("cloud-card", "cloud")).await;
    let card = pending_choice(&lead).await;
    assert_eq!(card.location, Some(Location::Cloud));
    assert!(card.cloud);
    assert_eq!(fake.started(), 0, "nothing starts before the person answers");
    lead.s
        .workbench
        .answer_session_start(&lead.id, &card.id, Preference::New, false)
        .expect("start it");
    let answer = result_data(&read_answer(&mut stream).await);
    assert_eq!(answer["location"], "cloud");
    assert!(answer["session_id"].as_str().expect("id").starts_with("cs_"));
    assert_eq!(fake.started(), 1);
    done(lead).await;
}

#[tokio::test]
async fn the_card_moves_a_cloud_request_to_this_computer() {
    let (lead, fake) = placed_lead("place-card-local", Preference::Ask, true).await;
    let mut stream = open_call(&lead.at, &start_at("card-local", "cloud")).await;
    let card = pending_choice(&lead).await;
    lead.s
        .workbench
        .answer_session_start_at(&lead.id, &card.id, Preference::New, false, Some(Location::Local), None)
        .expect("start it here");
    let answer = result_data(&read_answer(&mut stream).await);
    assert_eq!(answer["location"], "local");
    assert_eq!(fake.started(), 0);
    done(lead).await;
}

#[tokio::test]
async fn a_refused_cloud_start_names_the_place_the_card_picked() {
    let (lead, fake) = placed_lead("place-refused", Preference::Ask, true).await;
    *fake.refuse.lock().expect("refuse") = Some("machines_unavailable".into());
    // The agent asks for this computer; the person picks Cloud on the card.
    let mut stream = open_call(&lead.at, &start_at("refused", "local")).await;
    let card = pending_choice(&lead).await;
    lead.s
        .workbench
        .answer_session_start_at(&lead.id, &card.id, Preference::New, false, Some(Location::Cloud), None)
        .expect("start it in the cloud");
    let rpc = stream_result(&read_answer(&mut stream).await);
    assert_eq!(rpc["result"]["isError"], true, "{rpc}");
    let refusal: Value =
        serde_json::from_str(rpc["result"]["content"][0]["text"].as_str().expect("text")).expect("refusal json");
    assert_eq!(refusal["location"], "cloud", "{refusal}");
    assert_eq!(refusal["code"], "machines_unavailable");
    done(lead).await;
}

#[tokio::test]
async fn a_saved_cloud_place_starts_in_the_cloud_without_a_card() {
    let (lead, fake) = placed_lead("place-saved-cloud", Preference::New, true).await;
    let wb = &lead.s.workbench;
    wb.set_session_start_place(&lead.s.project, StartPlace::Cloud)
        .expect("saved place");
    // The agent asks for nothing: the saved place wins over auto.
    let answer = result_data(&post(&lead.at, &start_call("saved-cloud")).await);
    assert_eq!(answer["location"], "cloud");
    assert_eq!(fake.started(), 1);

    // A saved "this computer" wins over the agent's cloud request.
    wb.set_session_start_place(&lead.s.project, StartPlace::Local)
        .expect("saved place");
    let answer = result_data(&post(&lead.at, &start_at("saved-local", "cloud")).await);
    assert_eq!(answer["location"], "local");
    assert_eq!(fake.started(), 1);
    done(lead).await;
}

#[tokio::test]
async fn with_no_cloud_here_the_card_offers_only_this_computer() {
    let (lead, _) = placed_lead("place-no-cloud", Preference::Ask, false).await;
    let mut stream = open_call(&lead.at, &start_at("no-cloud", "cloud")).await;
    let card = pending_choice(&lead).await;
    assert_eq!(card.location, Some(Location::Local));
    assert!(!card.cloud);
    let wb = &lead.s.workbench;
    assert_eq!(
        wb.answer_session_start_at(&lead.id, &card.id, Preference::New, false, Some(Location::Cloud), None),
        Err("Cloud isn't available here. Pick This computer.".into())
    );
    wb.answer_session_start(&lead.id, &card.id, Preference::Here, false)
        .expect("continue here");
    assert_eq!(result_data(&read_answer(&mut stream).await)["choice"], "here");
    done(lead).await;
}

#[tokio::test]
async fn dont_ask_again_saves_where_with_whether() {
    let (lead, fake) = placed_lead("place-remember", Preference::Ask, true).await;
    let wb = &lead.s.workbench;
    let project = lead.s.project.clone();
    assert_eq!(
        wb.session_start_place(&project),
        Ok(StartPlace::Agent),
        "Settings' default"
    );
    let mut stream = open_call(&lead.at, &start_at("remember", "cloud")).await;
    let card = pending_choice(&lead).await;
    assert_eq!(
        wb.answer_session_start_at(
            &lead.id,
            &card.id,
            Preference::New,
            false,
            None,
            Some(StartPlace::Cloud)
        ),
        Err("A place is saved only with Don't ask again.".into())
    );
    wb.answer_session_start_at(&lead.id, &card.id, Preference::New, true, None, Some(StartPlace::Cloud))
        .expect("always start it in the cloud");
    assert_eq!(result_data(&read_answer(&mut stream).await)["location"], "cloud");
    assert_eq!(wb.session_start_preference(&project), Ok(Preference::New));
    assert_eq!(wb.session_start_place(&project), Ok(StartPlace::Cloud));
    assert_eq!(fake.started(), 1);

    // "Use this for all projects" clears the place too.
    assert_eq!(wb.session_start_overrides(true), Ok(0));
    assert_eq!(wb.session_start_place(&project), Ok(StartPlace::Agent));
    done(lead).await;
}
