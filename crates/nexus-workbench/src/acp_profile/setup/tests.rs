use super::*;
use serde_json::{Value, json};

pub(super) fn request() -> Value {
    let command = if cfg!(windows) {
        r"C:\bin\example.exe"
    } else {
        "/example"
    };
    json!({"version": 1, "name": "Example", "protocol": "acp", "command": command})
}

fn owner(scope: LocalScope) -> OwnerEpoch {
    OwnerEpoch::new(scope, Uuid::new_v4())
}

fn scope() -> LocalScope {
    LocalScope {
        installation: Uuid::new_v4(),
        user: Uuid::new_v4(),
    }
}

fn active(owner: OwnerEpoch) -> Proposals {
    let proposals = Proposals::default();
    proposals.set_owner(Some(owner));
    proposals
}

#[test]
fn rejects_supplied_local_authority_and_values_without_echoing_input() {
    let marker = "sensitiveFixture";
    for (key, input) in [
        (marker, json!(true)),
        ("approval", json!(true)),
        ("installation", json!(marker)),
        ("user", json!(marker)),
        ("id", json!(marker)),
        ("handle", json!(marker)),
        ("env", json!({"EXAMPLE_KEY": marker})),
        ("env", json!([format!("EXAMPLE_KEY={marker}")])),
        (
            "nexusTools",
            json!({"enabled": true, "groups": ["app"], (marker): true}),
        ),
        ("nexusTools", json!({"enabled": true, "groups": [marker]})),
        ("args", json!([format!("$(echo {marker})")])),
    ] {
        let mut value = request();
        value[key] = input;
        let error = validate(&value.to_string()).err().expect("reject untrusted field");
        assert!(!error.contains(marker));
    }
}

#[test]
fn rejects_a_request_when_defaults_expand_it_past_the_limit() {
    let mut value = request();
    value["args"] = json!([""]);
    let overhead = value.to_string().len();
    value["args"] = json!(["x".repeat(super::super::MAX_PROFILE_JSON - overhead)]);
    let json = value.to_string();
    assert!(Profile::parse(&json).is_ok());
    let error = validate(&json).err().expect("normalized request exceeds the limit");
    assert!(error.contains("normalized profile JSON"));
}

#[test]
fn deduplicates_normalized_requests_and_remembers_declines_without_resolution() {
    let value = request();
    let same = |json: &str| validate(json).expect("valid proposal");
    let original = value.to_string();
    let normalized = Profile::parse(&original).expect("portable profile").portable_json();
    let explicit: Value = serde_json::from_str(&normalized).expect("normalized fixture JSON");
    let pretty = serde_json::to_string_pretty(&explicit).expect("pretty fixture");
    let mut different = value;
    different["name"] = json!("Another");
    let owner = owner(scope());
    let proposals = active(owner);
    proposals.submit(owner, same(&original), ()).expect("submit");
    assert_eq!(proposals.submit(owner, same(&pretty), ()), Err(SubmitError::Duplicate));
    assert_eq!(
        proposals.submit(owner, same(&different.to_string()), ()),
        Err(SubmitError::Conflict)
    );
    let review = proposals
        .review(owner, proposals.pending(owner).expect("pending").0)
        .expect("open review");
    proposals.decline(owner, &review).expect("decline");
    assert_eq!(proposals.submit(owner, same(&pretty), ()), Err(SubmitError::Declined));
    assert!(proposals.pending(owner).is_none());
    proposals
        .submit(owner, same(&different.to_string()), ())
        .expect("submit another");
}

#[test]
fn rejects_stale_decisions_and_submissions_after_account_roundtrip() {
    let account = scope();
    let original = owner(account);
    let other = owner(LocalScope {
        user: Uuid::new_v4(),
        ..account
    });
    let returning = owner(account);
    let proposal = || validate(&request().to_string()).expect("valid proposal");
    let proposals = active(original);
    proposals.submit(original, proposal(), ()).expect("submit");
    let stale_decline = proposals
        .review(original, proposals.pending(original).expect("pending").0)
        .expect("second review");
    proposals.set_owner(None);
    proposals.set_owner(Some(other));
    assert!(proposals.pending(other).is_none());
    assert!(proposals.pending(original).is_none());
    proposals.set_owner(Some(returning));
    assert_eq!(
        proposals.submit(original, proposal(), ()),
        Err(SubmitError::Unavailable)
    );
    proposals.submit(returning, proposal(), ()).expect("new request");
    assert!(proposals.discard_pending(original, stale_decline.ticket()).is_none());
    assert!(proposals.decline(returning, &stale_decline).is_err());
    let current = proposals
        .review(returning, proposals.pending(returning).expect("pending").0)
        .expect("current proposal remains");
    proposals.decline(returning, &current).expect("current decision works");
}

#[test]
fn reopening_the_same_proposal_invalidates_the_previous_decision() {
    let owner = owner(scope());
    let proposals = active(owner);
    proposals
        .submit(owner, validate(&request().to_string()).expect("valid proposal"), ())
        .expect("submit");
    let first = proposals
        .review(owner, proposals.pending(owner).expect("pending").0)
        .expect("first review");
    let current = proposals
        .review(owner, proposals.pending(owner).expect("pending").0)
        .expect("second review");
    assert!(proposals.decline(owner, &first).is_err());
    proposals.decline(owner, &current).expect("current decision works");
}

#[cfg(unix)]
mod local;
