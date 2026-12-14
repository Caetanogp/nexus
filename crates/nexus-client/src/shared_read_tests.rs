use super::*;

use std::sync::atomic::AtomicUsize;

use bytes::Bytes;

const SETTINGS: &str = crate::team::ORG_SETTINGS;

fn answer(status: u16, body: &str) -> Exchange {
    Exchange {
        status,
        headers: Vec::new(),
        body: Bytes::from(body.to_string()),
    }
}

/// A read that counts how often it is sent and answers `status`.
async fn counted(sent: &AtomicUsize, status: u16) -> Result<Exchange, ()> {
    sent.fetch_add(1, Ordering::SeqCst);
    tokio::task::yield_now().await;
    Ok(answer(status, r#"{"sessionContent":"user"}"#))
}

#[tokio::test]
async fn callers_of_one_credential_share_one_settings_read() {
    let sent = AtomicUsize::new(0);
    let shared = SharedReads::of("http://shared.test:1", Some("nx_one"), &[]);
    for _ in 0..20 {
        let read = shared.read(SETTINGS, || counted(&sent, 200)).await;
        assert_eq!(read.expect("shared path").expect("answer").status, 200);
    }
    // Another client of the same credential, such as another window, shares it too.
    let other = SharedReads::of("http://shared.test:1", Some("nx_one"), &[]);
    other.read(SETTINGS, || counted(&sent, 200)).await;
    assert_eq!(sent.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn callers_that_ask_at_once_wait_for_the_one_read_out() {
    let sent = AtomicUsize::new(0);
    let shared = SharedReads::of("http://shared.test:2", Some("nx_one"), &[]);
    let reads = (0..8).map(|_| shared.read(SETTINGS, || counted(&sent, 200)));
    futures::future::join_all(reads).await;
    assert_eq!(sent.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_failed_read_is_not_kept_and_a_write_drops_the_answer() {
    let sent = AtomicUsize::new(0);
    let shared = SharedReads::of("http://shared.test:3", Some("nx_one"), &[]);
    shared.read(SETTINGS, || counted(&sent, 503)).await;
    shared.read(SETTINGS, || counted(&sent, 200)).await;
    assert_eq!(sent.load(Ordering::SeqCst), 2, "a 503 is read again");
    shared.wrote(SETTINGS, 409);
    shared.read(SETTINGS, || counted(&sent, 200)).await;
    assert_eq!(sent.load(Ordering::SeqCst), 2, "a refused write changes nothing");
    shared.wrote(SETTINGS, 200);
    shared.read(SETTINGS, || counted(&sent, 200)).await;
    assert_eq!(sent.load(Ordering::SeqCst), 3, "a saved change is read fresh");
}

#[tokio::test]
async fn other_paths_and_other_credentials_are_not_shared() {
    let sent = AtomicUsize::new(0);
    let shared = SharedReads::of("http://shared.test:4", Some("nx_one"), &[]);
    assert!(shared.read("/v1/devices", || counted(&sent, 200)).await.is_none());
    assert!(
        shared
            .read("/v1/orgs/settings?fresh=1", || counted(&sent, 200))
            .await
            .is_none()
    );
    shared.read(SETTINGS, || counted(&sent, 200)).await;
    SharedReads::of("http://shared.test:4", Some("nx_two"), &[])
        .read(SETTINGS, || counted(&sent, 200))
        .await;
    SharedReads::of("http://shared.test:4", None, &[])
        .read(SETTINGS, || counted(&sent, 200))
        .await;
    assert_eq!(sent.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn clients_that_send_other_headers_do_not_share() {
    let sent = AtomicUsize::new(0);
    let org = |id: &str| vec![("X-Org".to_string(), id.to_string())];
    let base = "http://shared.test:5";
    SharedReads::of(base, Some("nx_one"), &org("a"))
        .read(SETTINGS, || counted(&sent, 200))
        .await;
    SharedReads::of(base, Some("nx_one"), &[("x-org".to_string(), "a".to_string())])
        .read(SETTINGS, || counted(&sent, 200))
        .await;
    assert_eq!(sent.load(Ordering::SeqCst), 1, "the same headers, in any case");
    SharedReads::of(base, Some("nx_one"), &org("b"))
        .read(SETTINGS, || counted(&sent, 200))
        .await;
    assert_eq!(sent.load(Ordering::SeqCst), 2, "a header can change the answer");
}

#[test]
fn the_shared_settings_stand_at_most_half_a_minute() {
    assert!(stands(SETTINGS).is_some_and(|time| time <= Duration::from_secs(30)));
}
