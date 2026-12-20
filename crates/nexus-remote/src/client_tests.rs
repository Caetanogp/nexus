use futures::{SinkExt, StreamExt};
use nexus_workbench::api::{PROTOCOL, Request};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::open;
use crate::CallError;

/// A host that says hello, refuses `wb_refused`, and drops the connection on any other call without answering.
async fn host(server: tokio::io::DuplexStream) {
    let mut socket = tokio_tungstenite::accept_async(server).await.expect("upgrade");
    let _hello = socket.next().await.expect("hello").expect("hello frame");
    let hello = json!({"hello": {
        "version": "fixture", "protocol": PROTOCOL, "machine": "fixture", "org": null, "features": []
    }});
    socket.send(Message::text(hello.to_string())).await.expect("host hello");
    while let Some(Ok(frame)) = socket.next().await {
        let Ok(text) = frame.to_text() else { continue };
        let Ok(request) = serde_json::from_str::<Request>(text) else {
            continue;
        };
        if request.call != "wb_refused" {
            return;
        }
        let refusal = json!({"id": request.id, "error": "No such session."});
        socket.send(Message::text(refusal.to_string())).await.expect("refusal");
    }
}

/// A caller decides whether to send a call again by its kind alone: a refusal and a call that never left are safe to
/// send again, a call whose answer was lost may have been done.
#[tokio::test]
async fn a_call_fails_as_refused_lost_or_never_sent() {
    let (client, server) = tokio::io::duplex(16 * 1024);
    let host = nexus_task::spawn(host(server));
    let (connection, _, _pushes) = open(Box::new(client), "token", None).await.expect("hello");

    let refused = connection.call("wb_refused", Value::Null).await;
    assert_eq!(refused, Err(CallError::Refused("No such session.".into())));
    let lost = connection.call("wb_send", Value::Null).await;
    assert!(matches!(lost, Err(CallError::MaybeApplied(_))), "{lost:?}");

    host.await.expect("host");
    connection.abort();
    while connection.is_open() {
        tokio::task::yield_now().await;
    }
    let unsent = connection.call("wb_send", Value::Null).await;
    assert!(matches!(unsent, Err(CallError::NotSent(_))), "{unsent:?}");
}
