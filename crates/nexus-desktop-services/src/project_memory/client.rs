//! [`Gateway`] over the signed-in account's client.

use bytes::Bytes;
use futures::FutureExt;
use futures::future::BoxFuture;
use nexus_client::{Client, Method};
use serde_json::Value;

use super::{Call, Gateway, Reply, Verb};

impl Gateway for Client {
    fn call(&self, call: Call) -> BoxFuture<'_, Result<Reply, String>> {
        async move {
            let method = match call.verb {
                Verb::Get => Method::GET,
                Verb::Post => Method::POST,
                Verb::Put => Method::PUT,
                Verb::Delete => Method::DELETE,
            };
            // A GET with no extra header may be answered from the client's shared read cache: a sync read must reach
            // Gateway, so every call names what it accepts.
            let mut headers = call.headers;
            headers.push(("accept".into(), "application/json".into()));
            let exchange = self
                .exchange(method, &call.path, &headers, call.body.map(Bytes::from))
                .await
                .map_err(|error| error.to_string())?;
            Ok(Reply {
                status: exchange.status,
                body: serde_json::from_slice(&exchange.body).unwrap_or(Value::Null),
                headers: exchange.headers,
            })
        }
        .boxed()
    }
}
