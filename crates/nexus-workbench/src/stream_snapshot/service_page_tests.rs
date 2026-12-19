use std::{path::PathBuf, sync::Arc, time::Duration};

use futures::{FutureExt as _, future::BoxFuture};
use serde_json::json;

use super::{Owner, fixture, stream_word_reply};
use crate::api::{AgentInfo, Answer, Api, Machine, Request};
use crate::event::SessionAgent;
use crate::reply_stream::ReplyStreaming;
use crate::{Emit, Live, Result, Workbench};

struct NoMachineCalls;

impl Machine for NoMachineCalls {
    fn tool_path(&self) -> String {
        panic!("a transcript page does not read PATH")
    }

    fn home(&self) -> Result<PathBuf> {
        panic!("a transcript page does not read the home directory")
    }

    fn agent(&self, _: SessionAgent) -> AgentInfo {
        panic!("a transcript page does not inspect agents")
    }

    fn subscriptions_allowed(&self) -> BoxFuture<'static, bool> {
        panic!("a transcript page does not check subscriptions")
    }
}

#[tokio::test]
async fn a_service_latest_page_rearms_the_full_draft_timer() {
    let (wb, owner, live) = fixture();
    publish_word(&wb, &live, &owner);

    let api = Api::new(wb, Arc::new(NoMachineCalls));
    let older = api
        .answer(Request {
            id: 1,
            call: "wb_thread_page".into(),
            args: json!({ "threadId": "side", "beforeSeq": 2, "limit": 1 }),
        })
        .await;
    assert!(matches!(older.answer, Answer::Ok(_)), "{older:?}");
    assert!(!live.state().reply_timer);
    assert!(owner.emitted.lock().expect("fixture emissions").is_empty());

    let reply = api
        .answer(Request {
            id: 2,
            call: "wb_thread_page".into(),
            args: json!({ "threadId": "side", "limit": 1 }),
        })
        .await;
    assert!(matches!(reply.answer, Answer::Ok(_)), "{reply:?}");

    expect_full_replay(&owner).await;
}

#[tokio::test]
async fn a_direct_replay_requires_the_producers_scope() {
    let (wb, owner, live) = fixture();
    publish_word(&wb, &live, &owner);

    wb.set_scope("scope-b");
    wb.request_reply_replay("side");
    assert!(!live.state().reply_timer);
    assert!(owner.emitted.lock().expect("fixture emissions").is_empty());

    wb.set_scope("scope-a");
    wb.request_reply_replay("side");
    expect_full_replay(&owner).await;
}

fn publish_word(wb: &Workbench, live: &Live, owner: &Owner) {
    wb.set_reply_streaming(ReplyStreaming::Word);
    stream_word_reply(wb, live, "Before reconnect");
    assert!(!live.state().reply_timer, "the initial word has no pending timer");
    assert!(
        owner
            .emitted
            .lock()
            .expect("fixture emissions")
            .drain(..)
            .any(|emit| matches!(
                emit,
                Emit::Delta(delta) if delta.text == "Before reconnect" && delta.offset.is_none()
            ))
    );
    assert!(owner.delta_published.notified().now_or_never().is_some());
}

async fn expect_full_replay(owner: &Owner) {
    tokio::time::timeout(Duration::from_secs(5), owner.delta_published.notified())
        .await
        .expect("the timer republishes the draft without another producer event");
    assert!(owner.emitted.lock().expect("fixture emissions").iter().any(|emit| matches!(
        emit,
        Emit::Delta(delta) if delta.thread_id == "side" && delta.text == "Before reconnect" && delta.offset.is_none()
    )));
}
