//! The downloads of a server's Nexus host (the manifest, and a host the server could not fetch): public files on
//! downloads.nexus.inc, fetched without a credential.

use std::time::Duration;

/// A download of a URL on this computer, refusing a body above the given size: what nexus-remote's installer takes
/// (its `install::Fetch`).
pub type Fetch = std::sync::Arc<
    dyn Fn(String, u64) -> std::pin::Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send>> + Send + Sync,
>;

/// Downloads for a server's Nexus host. No redirects; ten minutes at most. The body is read as it arrives and stops at
/// the size the installer gives, so a body that never ends cannot fill this computer's memory.
pub fn host_fetch() -> Fetch {
    crate::http::install_tls();
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10 * 60))
        .build()
        .map_err(|_| "Could not create the download client.".to_string());
    std::sync::Arc::new(move |url: String, max: u64| {
        let http = http.clone();
        Box::pin(async move {
            let http = http?;
            let parsed = reqwest::Url::parse(&url).map_err(|_| "Invalid download URL.".to_string())?;
            let request = http.get(parsed);
            let failed = |e: reqwest::Error| format!("Could not download {url}: {e}");
            let too_large = || format!("{url} is larger than the {max} bytes it may hold.");
            let mut response = request
                .send()
                .await
                .and_then(|response| response.error_for_status())
                .map_err(failed)?;
            // error_for_status lets a redirect through, and its body is not the file.
            if response.status().is_redirection() {
                return Err(format!("Could not download {url}: the server sent a redirect."));
            }
            if response.content_length().is_some_and(|size| size > max) {
                return Err(too_large());
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(failed)? {
                if bytes.len() as u64 + chunk.len() as u64 > max {
                    return Err(too_large());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(bytes)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server on this computer that sends `head`, then `chunk` until the client hangs up.
    async fn serve(head: &'static str, chunk: &'static [u8], chunks: usize) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let address = listener.local_addr().expect("its address");
        nexus_task::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("the client");
            let mut request = [0; 1024];
            let _ = socket.read(&mut request).await;
            let _ = socket.write_all(head.as_bytes()).await;
            for _ in 0..chunks {
                if socket.write_all(chunk).await.is_err() {
                    return;
                }
            }
        });
        format!("http://{address}/file")
    }

    async fn download(url: &str, max: u64) -> Result<Vec<u8>, String> {
        let fetch = host_fetch();
        fetch(url.to_string(), max).await
    }

    const NO_SIZE: &str = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
    const TOO_BIG: &str = "HTTP/1.1 200 OK\r\nContent-Length: 1048577\r\n\r\n";
    const ONE_KB: &[u8] = &[b'x'; 1024];
    /// Past any limit here, and it never comes: the client must stop first.
    const ENDLESS: usize = usize::MAX;

    #[tokio::test]
    async fn a_body_with_no_size_that_never_ends_stops_at_the_limit() {
        let url = serve(NO_SIZE, ONE_KB, ENDLESS).await;
        let refused = download(&url, 64 * 1024).await;
        assert!(refused.is_err_and(|e| e.contains("larger")));
    }

    #[tokio::test]
    async fn an_announced_size_above_the_limit_reads_nothing() {
        let url = serve(TOO_BIG, ONE_KB, 0).await;
        let refused = download(&url, 1024 * 1024).await;
        assert!(refused.is_err_and(|e| e.contains("larger")));
    }

    #[tokio::test]
    async fn a_body_at_the_limit_comes_back_whole() {
        let url = serve(NO_SIZE, ONE_KB, 4).await;
        let bytes = download(&url, 4096).await.expect("the body");
        assert_eq!(bytes.len(), 4096);
    }

    #[tokio::test]
    async fn a_redirect_is_refused_and_never_followed() {
        const REDIRECT: &str =
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/elsewhere\r\nContent-Length: 0\r\n\r\n";
        let url = serve(REDIRECT, ONE_KB, 0).await;
        let refused = download(&url, 1024).await;
        assert!(refused.is_err_and(|e| e.contains("redirect")));
    }
}
