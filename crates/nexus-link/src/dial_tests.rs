use super::*;
use futures::{SinkExt, StreamExt};
use std::sync::Mutex;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as Frame;

#[test]
fn https_becomes_wss_and_clear_text_is_for_loopback_only() {
    assert_eq!(
        ws_url("https://gw.example/", "/v1/x").expect("ok"),
        "wss://gw.example/v1/x"
    );
    assert_eq!(
        ws_url("http://127.0.0.1:8080", "/v1/x").expect("ok"),
        "ws://127.0.0.1:8080/v1/x"
    );
    assert!(ws_url("http://gw.example", "/v1/x").is_err());
    assert!(ws_url("http://localhost@evil.example", "/v1/x").is_err());
    assert!(ws_url("gw.example", "/v1/x").is_err());
}

#[test]
fn the_environment_names_the_proxy_and_its_exceptions() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    let both = env(&[
        ("https_proxy", "http://me:secret@proxy.corp:3128"),
        ("HTTP_PROXY", "proxy.corp:8080"),
        ("no_proxy", "localhost, .internal.example,10.0.0.5:443"),
    ]);
    let proxy = proxy_for("gw.example", true, &both).expect("a proxy");
    assert_eq!((proxy.host.as_str(), proxy.port), ("proxy.corp", 3128));
    assert_eq!(proxy.basic.as_deref(), Some("bWU6c2VjcmV0"), "base64 of me:secret");
    assert_eq!(proxy_for("gw.example", false, &both).map(|p| p.port), Some(8080));
    assert_eq!(proxy_for("gw.internal.example", true, &both), None);
    assert_eq!(proxy_for("internal.example", true, &both), None);
    assert_eq!(proxy_for("10.0.0.5", true, &both), None);
    assert!(proxy_for("notinternal.example", true, &both).is_some());
    assert_eq!(
        proxy_for("gw.example", true, &env(&[("NO_PROXY", "*"), ("HTTPS_PROXY", "p:1")])),
        None
    );
    assert_eq!(proxy_for("gw.example", true, &env(&[])), None);
    let fallback = env(&[("http_proxy", "http://p.example")]);
    assert_eq!(proxy_for("gw.example", true, &fallback).map(|p| p.port), Some(80));
    assert_eq!(Proxy::parse("socks5://p:1"), None, "only HTTP proxies");
}

/// A WebSocket server that answers one text frame with the same frame.
async fn echo_server() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    nexus_task::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            nexus_task::spawn(async move {
                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                if let Some(Ok(frame)) = socket.next().await {
                    let _ = socket.send(frame).await;
                }
            });
        }
    });
    address
}

/// An HTTP CONNECT proxy that wants `basic` and keeps each request's head.
async fn connect_proxy(basic: &'static str, seen: std::sync::Arc<Mutex<Vec<String>>>) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    nexus_task::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let seen = seen.clone();
            nexus_task::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if client.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_string();
                seen.lock().expect("seen").push(head.clone());
                if !head.contains(&format!("Proxy-Authorization: Basic {basic}")) {
                    let _ = client
                        .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                        .await;
                    return;
                }
                let target = head.split_whitespace().nth(1).unwrap_or_default().to_string();
                let Ok(mut upstream) = TcpStream::connect(target).await else {
                    return;
                };
                let _ = client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await;
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            });
        }
    });
    address
}

#[tokio::test]
async fn a_dial_goes_through_a_connect_proxy_with_basic_auth() {
    let server = echo_server().await;
    let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
    let proxy_address = connect_proxy("bWU6c2VjcmV0", seen.clone()).await;
    let proxy = Proxy::parse(&format!("http://me:secret@{proxy_address}")).expect("proxy");
    let url = format!("ws://{server}/v1/computers/c/link/host");
    let mut socket = dial_via(&url, &[], Some(&proxy)).await.expect("through the proxy");
    socket.send(Frame::text("hi")).await.expect("send");
    assert_eq!(socket.next().await.and_then(Result::ok), Some(Frame::text("hi")));
    let heads = seen.lock().expect("seen").clone();
    assert!(
        heads[0].starts_with(&format!("CONNECT {server} HTTP/1.1\r\n")),
        "{heads:?}"
    );

    let wrong = Proxy::parse(&format!("http://me:wrong@{proxy_address}")).expect("proxy");
    let refused = dial_via(&url, &[], Some(&wrong)).await.err().expect("refused");
    assert!(refused.proxy, "{refused:?}");
}

#[tokio::test]
async fn a_busy_gateway_says_when_to_come_back() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    nexus_task::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer).await;
            let _ = stream
                .write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });
    let error = dial_via(&format!("ws://{address}/x"), &[], None)
        .await
        .err()
        .expect("refused");
    assert_eq!(error.status, Some(429));
    assert_eq!(error.retry_after, Some(Duration::from_secs(7)));
    assert!(!error.proxy);
}
