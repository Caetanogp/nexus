//! A session `nexus devices serve` started under the desktop app's computer stays the desktop's: the service's own
//! computer does not own it while the service keeps the desktop's computer.

use std::sync::Arc;

use nexus_link::local::Offer;

use super::super::host::Computer;
use super::super::routing_tests::{Bare, NoAgents, identity};
use super::super::run::Answering;
use crate::api::Api;
use crate::store::Store;
use crate::{Config, Workbench};

fn offer(computer_id: &str) -> Offer {
    Offer {
        computer_id: computer_id.into(),
        runner_device_id: "dev_desk".into(),
        name: "Mac".into(),
        generation: 1,
    }
}

#[tokio::test]
async fn the_own_computer_does_not_own_a_session_it_started_for_the_desktop() {
    let dir = tempfile::tempdir().expect("dir");
    let wb = Workbench::new(
        Store::open(&dir.path().join("workbench.sqlite3")).expect("store"),
        Arc::new(NoAgents),
        Config {
            scope: "gw|org".into(),
            ..Config::default()
        },
    )
    .expect("workbench");
    let store = wb.store();
    store
        .insert_thread(&crate::store::test_record("local-a", "gw|org"))
        .expect("thread");
    store.sync_register("local-a", &identity()).expect("bound");
    let sync_id = store.sync_target("local-a").expect("target").expect("bound").sync_id;
    drop(store);
    let own = Answering(Api::new(wb.clone(), Arc::new(Bare)));
    assert_eq!(
        own.owns(&identity(), &sync_id),
        Some("local-a".into()),
        "its own session"
    );

    wb.store().mark_desktop_session("local-a", "c_desk").expect("marked");
    assert_eq!(
        own.owns(&identity(), &sync_id),
        Some("local-a".into()),
        "the service keeps no desktop computer: the session is its own"
    );

    let kept = |computer: &str| {
        let json = serde_json::to_string(&offer(computer)).expect("json");
        wb.store()
            .set_link_setting("desktop_computer", &super::super::serve::tagged(&identity(), &json))
            .expect("kept");
    };
    kept("c_other");
    assert_eq!(
        own.owns(&identity(), &sync_id),
        Some("local-a".into()),
        "another desktop computer: the session is its own"
    );
    kept("c_desk");
    assert_eq!(
        own.owns(&identity(), &sync_id),
        None,
        "the desktop's computer's session"
    );
}
