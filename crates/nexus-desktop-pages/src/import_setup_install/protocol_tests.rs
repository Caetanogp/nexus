use super::*;
use serde_json::json;
use std::cell::RefCell;
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
enum Call {
    Get(String),
    Post(String, Value, String),
}

type Answer = nexus_client::Result<Value>;

struct Fake {
    answers: RefCell<VecDeque<Answer>>,
    calls: RefCell<Vec<Call>>,
}

impl Fake {
    fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self {
            answers: RefCell::new(answers.into_iter().collect()),
            calls: RefCell::default(),
        }
    }

    fn send(&self, call: Call) -> DetailedRequest {
        self.calls.borrow_mut().push(call);
        let answer = self.answers.borrow_mut().pop_front().expect("unexpected request");
        Box::pin(async move { answer })
    }
}

impl Catalog for Fake {
    fn get(&self, path: String) -> DetailedRequest {
        self.send(Call::Get(path))
    }

    fn post(&self, path: String, body: Value, key: String) -> DetailedRequest {
        self.send(Call::Post(path, body, key))
    }
}

fn link() -> InstallLink {
    nexus_desktop_core::install_link::read("nexus://install/maya/kit?ref=sam").expect("link")
}

const FIRST: &str = "r1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const NEXT: &str = "r1:abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

fn item(revision: Option<&str>) -> Value {
    let mut value = json!({
        "handle":"maya", "slug":"kit", "kind":"mcp", "title":"Kit", "trust":"verified",
        "version":3, "contentHash":"hash", "approval":"permissions",
        "manifest":{"server":{"name":"docs","command":"example","env":["KEY"]}}
    });
    if let Some(revision) = revision {
        value["revision"] = json!(revision);
    }
    value
}

fn receipt(revision: Option<&str>, first: bool) -> Value {
    let mut value = item(revision);
    value["first"] = json!(first);
    value
}

fn refused(status: u16, code: &str) -> Answer {
    Err(nexus_client::error::core_error(
        status,
        &json!({
            "error":{"code":code,"current":{"revision":"r1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}
        }),
    )
    .into())
}

#[tokio::test]
async fn stale_or_required_starts_a_new_review_without_reusing_credentials() {
    for refusal in [
        refused(409, "catalog_revision_stale"),
        refused(428, "catalog_revision_required"),
    ] {
        let gateway = Fake::new([
            Ok(item(Some(FIRST))),
            refusal,
            Ok(item(Some(NEXT))),
            Ok(receipt(Some(NEXT), false)),
        ]);
        let link = link();
        let first = preview(&gateway, &link, Preview::Open).await.expect("first preview");
        assert_eq!(confirm(&gateway, &link, &first, "old input").await, Err(Refusal::Renew));
        let second = preview(&gateway, &link, Preview::Renew).await.expect("new preview");
        assert_eq!(gateway.calls.borrow().len(), 3, "no automatic second POST");
        assert_eq!(
            confirm(&gateway, &link, &second, "fresh input").await,
            Ok("fresh input")
        );
        let calls = gateway.calls.borrow();
        let [
            Call::Get(read),
            Call::Post(write, first_body, first_key),
            Call::Get(refresh),
            Call::Post(retry, next_body, next_key),
        ] = calls.as_slice()
        else {
            panic!("expected two independent approvals")
        };
        let path = catalog_install("maya", "kit");
        assert!([read, write, refresh, retry].iter().all(|value| **value == path));
        assert_eq!(first_body, &json!({"ref":"sam","revision":FIRST}));
        assert_eq!(next_body, &json!({"ref":"sam","revision":NEXT}));
        assert!(!first_key.is_empty() && !next_key.is_empty());
        assert_ne!(first_key, next_key);
    }
}

#[tokio::test]
async fn only_the_explicit_unsupported_preview_allows_a_legacy_install() {
    let mut link = link();
    link.referrer = None;
    let mut public = item(None);
    public.as_object_mut().expect("public item").extend(
        json!({
            "summary":"Demo server", "installs":null, "updatedAt":"2026-01-01T00:00:00Z",
            "owner":{"handle":"maya","kind":"person","name":"Maya"},
            "visibility":"public","publishedAt":"2026-01-01T00:00:00Z"
        })
        .as_object()
        .expect("metadata")
        .clone(),
    );
    let gateway = Fake::new([
        refused(405, "method_not_allowed"),
        Ok(public),
        Ok(receipt(None, true)),
        Ok(item(Some(FIRST))),
    ]);
    let legacy = preview(&gateway, &link, Preview::Open).await.expect("legacy");
    assert_eq!(legacy.by, "Maya");
    assert_eq!(legacy.summary, "Demo server");
    assert_eq!(confirm(&gateway, &link, &legacy, ()).await, Ok(()));
    let reopened = preview(&gateway, &link, Preview::Open).await.expect("new open");
    assert!(matches!(reopened.pin, Pin::Revision(_)));
    let calls = gateway.calls.borrow();
    assert_eq!(calls[0], Call::Get(catalog_install("maya", "kit")));
    assert_eq!(calls[1], Call::Get(catalog_item("maya", "kit")));
    assert!(
        matches!(&calls[2], Call::Post(path, body, _) if path == &catalog_install("maya","kit") && body == &json!({}))
    );
    assert_eq!(calls[3], calls[0]);
}

#[tokio::test]
async fn malformed_revisions_stop_before_consent() {
    for revision in [
        Value::Null,
        json!(1),
        json!("opaque"),
        json!(FIRST.replace("r1:", "r2:")),
        json!(&FIRST[..FIRST.len() - 1]),
        json!(format!("{FIRST}0")),
        json!(FIRST.replace('a', "A")),
        json!(FIRST.replace('f', "g")),
        json!(format!(" {FIRST}")),
        json!(format!("{FIRST}\n")),
    ] {
        let mut answer = item(None);
        answer["revision"] = revision;
        let gateway = Fake::new([Ok(answer)]);
        assert!(preview(&gateway, &link(), Preview::Open).await.is_err());
        assert_eq!(gateway.calls.borrow().len(), 1);
    }
}

#[tokio::test]
async fn failures_cannot_downgrade_a_preview() {
    let link = link();
    let mut unknown = item(Some(FIRST));
    unknown["kind"] = json!("unknown");
    for answer in [
        Ok(unknown),
        refused(403, "forbidden"),
        refused(404, "not_found"),
        refused(405, "other"),
        refused(400, "method_not_allowed"),
        Err(nexus_client::Transport::Timeout.into()),
        Ok(item(None)),
        Ok(item(Some(""))),
        Ok(item(Some("  "))),
    ] {
        let gateway = Fake::new([answer]);
        assert!(preview(&gateway, &link, Preview::Open).await.is_err());
    }
    let gateway = Fake::new([refused(405, "method_not_allowed")]);
    assert!(preview(&gateway, &link, Preview::Renew).await.is_err());
}

#[tokio::test]
async fn post_refusals_never_release_local_work_or_retry_without_a_revision() {
    let link = link();
    for error in [
        refused(400, "bad_request"),
        refused(405, "method_not_allowed"),
        refused(403, "forbidden"),
        refused(404, "not_found"),
        refused(428, "other"),
        Err(nexus_client::error::core_error(428, &json!({})).into()),
        refused(428, "catalog_revision_stale"),
        refused(409, "catalog_revision_required"),
        refused(409, "other"),
        Err(nexus_client::error::core_error(409, &json!({})).into()),
        Err(nexus_client::Transport::Timeout.into()),
    ] {
        let gateway = Fake::new([Ok(item(Some(FIRST))), error]);
        let reviewed = preview(&gateway, &link, Preview::Open).await.expect("preview");
        assert!(matches!(
            confirm(&gateway, &link, &reviewed, ()).await,
            Err(Refusal::Stop(_))
        ));
        assert_eq!(gateway.calls.borrow().len(), 2);
    }
}

#[tokio::test]
async fn changed_or_incomplete_receipts_never_release_the_selection() {
    let link = link();
    for revision in [None, Some(FIRST)] {
        for (key, value) in [
            ("handle", json!("other")),
            ("slug", json!("other")),
            ("trust", json!("community")),
            ("kind", json!("setup")),
            ("contentHash", json!("different")),
            ("manifest", json!({})),
            ("approval", Value::Null),
            ("first", Value::Null),
            ("version", Value::Null),
            ("title", json!("Renamed kit")),
            ("version", json!(4)),
        ] {
            let mut changed = receipt(revision, true);
            changed[key] = value;
            let mut replies = vec![Ok(item(revision)), Ok(changed)];
            if revision.is_none() {
                replies.insert(0, refused(405, "method_not_allowed"));
            }
            let gateway = Fake::new(replies);
            let reviewed = preview(&gateway, &link, Preview::Open).await.expect("preview");
            assert!(
                matches!(confirm(&gateway, &link, &reviewed, ()).await, Err(Refusal::Stop(_))),
                "{key}"
            );
        }
    }
    for changed in [receipt(None, true), receipt(None, false), receipt(Some(NEXT), true)] {
        let gateway = Fake::new([Ok(item(Some(FIRST))), Ok(changed)]);
        let reviewed = preview(&gateway, &link, Preview::Open).await.expect("preview");
        assert!(confirm(&gateway, &link, &reviewed, ()).await.is_err());
    }
}

#[tokio::test]
async fn a_setup_requires_approval_for_the_manifest_in_the_preview() {
    let link = link();
    let mut setup = item(Some(FIRST));
    setup["kind"] = json!("setup");
    setup["manifest"] = json!({"mcpServers":[{"name":"docs","command":"example"}]});
    let mut receipt = setup.clone();
    receipt["first"] = json!(true);
    let gateway = Fake::new([Ok(setup.clone()), Ok(receipt)]);
    let approved = preview(&gateway, &link, Preview::Open)
        .await
        .expect("setup with permissions");
    assert!(confirm(&gateway, &link, &approved, ()).await.is_ok());
    setup["approval"] = json!("review");
    let gateway = Fake::new([Ok(setup)]);
    assert!(preview(&gateway, &link, Preview::Open).await.is_err());
}

#[tokio::test]
async fn legacy_replay_without_revision_still_requires_the_reviewed_snapshot() {
    for matches in [true, false] {
        let mut replay = receipt(None, false);
        if !matches {
            replay["title"] = json!("Changed");
        }
        let gateway = Fake::new([refused(405, "method_not_allowed"), Ok(item(None)), Ok(replay)]);
        let reviewed = preview(&gateway, &link(), Preview::Open).await.expect("legacy preview");
        assert_eq!(confirm(&gateway, &link(), &reviewed, ()).await.is_ok(), matches);
    }
}

#[tokio::test]
async fn a_legacy_revision_refusal_requires_a_pinned_preview() {
    let link = link();
    let gateway = Fake::new([
        refused(405, "method_not_allowed"),
        Ok(item(None)),
        refused(428, "catalog_revision_required"),
        refused(405, "method_not_allowed"),
    ]);
    let reviewed = preview(&gateway, &link, Preview::Open).await.expect("legacy preview");
    assert_eq!(confirm(&gateway, &link, &reviewed, ()).await, Err(Refusal::Renew));
    assert!(preview(&gateway, &link, Preview::Renew).await.is_err());
    assert_eq!(gateway.calls.borrow().len(), 4);
}
