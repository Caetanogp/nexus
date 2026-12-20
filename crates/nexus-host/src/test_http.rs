use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

type Requests = Vec<(String, Vec<u8>)>;

/// Captures complete request bodies and sends one JSON response per connection.
pub(crate) async fn gateway(
    count: usize,
    response: impl Fn(&str, &str) -> Value + Send + 'static,
) -> (String, JoinHandle<Requests>) {
    gateway_replies(count, move |route, url| (200, response(route, url))).await
}

/// Like [`gateway`], but with each request's first line and headers beside its body: a test reads the caller's
/// `Authorization` with [`authorization`].
pub(crate) async fn gateway_heads(
    count: usize,
    response: impl Fn(&str, &str) -> Value + Send + 'static,
) -> (String, JoinHandle<Vec<(String, Vec<u8>)>>) {
    gateway_replies_heads(count, move |route, url| (200, response(route, url))).await
}

/// Like [`gateway`], with the status the stand-in answers too.
pub(crate) async fn gateway_replies(
    count: usize,
    response: impl Fn(&str, &str) -> (u16, Value) + Send + 'static,
) -> (String, JoinHandle<Requests>) {
    let (url, heads) = gateway_replies_heads(count, response).await;
    let requests = nexus_task::spawn(async move {
        heads
            .await
            .expect("the stand-in Gateway's requests")
            .into_iter()
            .map(|(head, body)| (route_of(&head), body))
            .collect()
    });
    (url, requests)
}

/// [`gateway_heads`] with the status and body each request is answered with.
pub(crate) async fn gateway_replies_heads(
    count: usize,
    response: impl Fn(&str, &str) -> (u16, Value) + Send + 'static,
) -> (String, JoinHandle<Vec<(String, Vec<u8>)>>) {
    nexus_client::install_tls();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let base = url.clone();
    let task = nexus_task::spawn(async move {
        let mut seen = Vec::new();
        for _ in 0..count {
            let (stream, _) = listener.accept().await.expect("request");
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.expect("request line");
            let mut head = line.clone();
            let route = route_of(&head);
            let mut length = 0;
            loop {
                line.clear();
                let read = stream.read_line(&mut line).await.expect("header");
                assert_ne!(read, 0, "missing end of headers");
                if line == "\r\n" {
                    break;
                }
                head.push_str(&line);
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().expect("content length");
                }
            }
            let mut body = vec![0; length];
            stream.read_exact(&mut body).await.expect("request body");
            let (status, payload) = response(&route, &base);
            let response = payload.to_string();
            let reply = format!(
                "HTTP/1.1 {status} Answer\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{response}",
                response.len()
            );
            stream.get_mut().write_all(reply.as_bytes()).await.expect("reply");
            seen.push((head, body));
        }
        seen
    });
    (url, task)
}

/// The route of a request whose head [`gateway_heads`] captured.
pub(crate) fn route_of(head: &str) -> String {
    head.lines()
        .next()
        .and_then(|line| line.rsplit_once(' ').map(|(route, _)| route.to_string()))
        .unwrap_or_default()
}

/// The `Authorization` header of a request whose head [`gateway_heads`] captured; empty when it has none.
pub(crate) fn authorization(head: &str) -> String {
    head.lines()
        .skip(1)
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_string())
        })
        .unwrap_or_default()
}
