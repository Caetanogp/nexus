//! One WebSocket to Gateway, as `nexus-host` dials its relay and the runner its jobs: TLS with aws-lc-rs and the
//! system's roots, HTTP/1.1. Plain `ws://` only for a loopback Gateway.
//!
//! The dial follows `HTTPS_PROXY` / `https_proxy` (`HTTP_PROXY` / `http_proxy` for `ws://`, and as a fallback) and
//! `NO_PROXY` / `no_proxy` through an HTTP CONNECT tunnel, with basic auth from the proxy URL's `user:pass@`. The
//! direct LAN path never dials through here, so it never uses a proxy.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};

/// A dial that has not answered in this long has failed.
const DIAL_TIMEOUT: Duration = Duration::from_secs(20);
/// The longest answer a proxy may give to CONNECT.
const PROXY_ANSWER: usize = 8 * 1024;
/// The longest `Retry-After` followed.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(10 * 60);

pub trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Duplex for T {}

/// A WebSocket to Gateway.
pub type Socket = WebSocketStream<Box<dyn Duplex>>;

/// Why a dial failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialError {
    /// The HTTP status when Gateway answered the upgrade with one.
    pub status: Option<u16>,
    pub message: String,
    /// The proxy refused or could not be reached.
    pub proxy: bool,
    /// Gateway's `Retry-After` on a 429 or 503.
    pub retry_after: Option<Duration>,
    /// The error code in Gateway's answer (`code`, or `error.code`), when it sent one.
    pub code: Option<String>,
}

impl DialError {
    pub(crate) fn network(error: impl std::fmt::Display) -> DialError {
        DialError {
            status: None,
            message: error.to_string(),
            proxy: false,
            retry_after: None,
            code: None,
        }
    }

    fn proxy(error: impl std::fmt::Display) -> DialError {
        DialError {
            proxy: true,
            ..DialError::network(format!("proxy: {error}"))
        }
    }
}

impl std::fmt::Display for DialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            Some(status) => write!(f, "Gateway answered {status}"),
            None => f.write_str(&self.message),
        }
    }
}

/// `https://gw/` and `/v1/…` as `wss://gw/v1/…`. Plain `http` or `ws` is accepted for a loopback host only, so a
/// wrong address never sends a token in clear text.
pub fn ws_url(gateway: &str, path: &str) -> Result<String, String> {
    let base = gateway.trim().trim_end_matches('/');
    let (scheme, rest, plain) = if let Some(rest) = base.strip_prefix("https://") {
        ("wss://", rest, false)
    } else if let Some(rest) = base.strip_prefix("http://") {
        ("ws://", rest, true)
    } else if let Some(rest) = base.strip_prefix("wss://") {
        ("wss://", rest, false)
    } else if let Some(rest) = base.strip_prefix("ws://") {
        ("ws://", rest, true)
    } else {
        return Err(format!("{gateway:?} is not a Nexus address."));
    };
    if plain && !is_loopback(rest) {
        return Err(format!(
            "{gateway:?} is not a secure Nexus address (https is required)."
        ));
    }
    Ok(format!("{scheme}{rest}{path}"))
}

fn is_loopback(authority: &str) -> bool {
    let authority = authority.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.rsplit_once(':').map_or(authority, |(host, _)| host),
    };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// An HTTP proxy to tunnel through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    pub host: String,
    pub port: u16,
    /// `Proxy-Authorization: Basic …`'s value, from the URL's `user:pass@`.
    pub basic: Option<String>,
}

impl Proxy {
    /// Reads a proxy URL: `http://[user:pass@]host[:port]`. A bare `host:port` is read as http.
    pub fn parse(url: &str) -> Option<Proxy> {
        let url = url.trim();
        let rest = match url.split_once("://") {
            Some(("http" | "HTTP", rest)) => rest,
            Some(_) => return None,
            None => url,
        };
        let authority = rest.split(['/', '?', '#']).next()?;
        let (userinfo, hostport) = match authority.rsplit_once('@') {
            Some((userinfo, hostport)) => (Some(userinfo), hostport),
            None => (None, authority),
        };
        let (host, port) = match hostport.strip_prefix('[') {
            Some(v6) => {
                let (host, after) = v6.split_once(']')?;
                (
                    host.to_string(),
                    after.strip_prefix(':').map(str::parse).transpose().ok()?,
                )
            }
            None => match hostport.rsplit_once(':') {
                Some((host, port)) => (host.to_string(), Some(port.parse().ok()?)),
                None => (hostport.to_string(), None),
            },
        };
        if host.is_empty() {
            return None;
        }
        Some(Proxy {
            host,
            port: port.unwrap_or(80),
            basic: userinfo.map(|userinfo| base64::engine::general_purpose::STANDARD.encode(userinfo)),
        })
    }
}

/// Whether `host` is in a `NO_PROXY` list: `*`, an exact name or address, or a domain suffix (`example.com` and
/// `.example.com` both cover `gw.example.com`). Ports in the list are ignored.
fn no_proxy(list: &str, host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    list.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            if entry == "*" {
                return true;
            }
            let entry = entry.trim_start_matches('[');
            let entry = match entry.split_once(']') {
                Some((v6, _)) => v6,
                None if entry.matches(':').count() == 1 => entry.split(':').next().unwrap_or(entry),
                None => entry,
            };
            let entry = entry.trim_start_matches('.').to_ascii_lowercase();
            host == entry || host.ends_with(&format!(".{entry}"))
        })
}

/// The proxy for a dial to `host`, from `env`: `HTTPS_PROXY`/`https_proxy` for a secure dial (`HTTP_PROXY`/`http_proxy`
/// otherwise, and as a fallback), unless `NO_PROXY`/`no_proxy` names the host.
pub fn proxy_for(host: &str, secure: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<Proxy> {
    let read = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| env(name).filter(|value| !value.trim().is_empty()))
    };
    if read(&["NO_PROXY", "no_proxy"]).is_some_and(|list| no_proxy(&list, host)) {
        return None;
    }
    let url = if secure {
        read(&["HTTPS_PROXY", "https_proxy"]).or_else(|| read(&["HTTP_PROXY", "http_proxy"]))
    } else {
        read(&["HTTP_PROXY", "http_proxy"])
    }?;
    Proxy::parse(&url)
}

/// A TCP stream to `host:port` through `proxy`'s CONNECT tunnel.
async fn tunnel(proxy: &Proxy, host: &str, port: u16) -> Result<TcpStream, DialError> {
    let mut stream = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(DialError::proxy)?;
    let _ = stream.set_nodelay(true);
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(basic) = &proxy.basic {
        request.push_str(&format!("Proxy-Authorization: Basic {basic}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.map_err(DialError::proxy)?;
    let mut answer = Vec::new();
    let mut byte = [0u8; 1];
    while !answer.ends_with(b"\r\n\r\n") {
        if answer.len() >= PROXY_ANSWER {
            return Err(DialError::proxy("the answer to CONNECT is too long"));
        }
        let read = stream.read(&mut byte).await.map_err(DialError::proxy)?;
        if read == 0 {
            return Err(DialError::proxy("the proxy closed the connection"));
        }
        answer.push(byte[0]);
    }
    let status = String::from_utf8_lossy(&answer)
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1).map(String::from))
        .unwrap_or_default();
    if status != "200" {
        return Err(DialError::proxy(format!("CONNECT answered {status}")));
    }
    Ok(stream)
}

fn tls() -> Result<Arc<rustls::ClientConfig>, String> {
    static CONFIG: OnceLock<Result<Arc<rustls::ClientConfig>, String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            use rustls_platform_verifier::BuilderVerifierExt as _;
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let mut config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_platform_verifier()
                .map_err(|e| e.to_string())?
                .with_no_client_auth();
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Ok(Arc::new(config))
        })
        .clone()
}

/// `Retry-After` in seconds, as Gateway sends it.
fn retry_after(response: &tungstenite::http::Response<Option<Vec<u8>>>) -> Option<Duration> {
    let seconds: u64 = response
        .headers()
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(seconds).min(MAX_RETRY_AFTER))
}

/// The code of Gateway's JSON error answer: `{"code": …}` or `{"error": {"code": …}}`.
pub(crate) fn error_code(body: &[u8]) -> Option<String> {
    let answer: serde_json::Value = serde_json::from_slice(body).ok()?;
    let code = answer
        .get("code")
        .or_else(|| answer.get("error").and_then(|error| error.get("code")))?;
    code.as_str().map(String::from)
}

/// One WebSocket to `url` with `headers`, through the proxy the environment names, if any.
pub async fn dial(url: &str, headers: &[(String, String)]) -> Result<Socket, DialError> {
    let env = |name: &str| std::env::var(name).ok();
    let uri: tungstenite::http::Uri = url.parse().map_err(DialError::network)?;
    let host = uri.host().unwrap_or_default().to_string();
    let proxy = proxy_for(&host, uri.scheme_str() == Some("wss"), &env);
    dial_via(url, headers, proxy.as_ref()).await
}

/// One WebSocket to `url` with `headers`, through `proxy` when given.
pub async fn dial_via(url: &str, headers: &[(String, String)], proxy: Option<&Proxy>) -> Result<Socket, DialError> {
    let dialing = async {
        let mut request = url.into_client_request().map_err(DialError::network)?;
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(DialError::network)?;
            let mut value = HeaderValue::from_str(value).map_err(DialError::network)?;
            if name == tungstenite::http::header::AUTHORIZATION {
                value.set_sensitive(true);
            }
            request.headers_mut().insert(name, value);
        }
        let uri = request.uri().clone();
        let secure = uri.scheme_str() == Some("wss");
        let host = uri
            .host()
            .map(|host| host.trim_start_matches('[').trim_end_matches(']').to_string())
            .ok_or_else(|| DialError::network("the address has no host"))?;
        let port = uri.port_u16().unwrap_or(if secure { 443 } else { 80 });
        let tcp = match proxy {
            Some(proxy) => tunnel(proxy, &host, port).await?,
            None => TcpStream::connect((host.as_str(), port))
                .await
                .map_err(DialError::network)?,
        };
        let _ = tcp.set_nodelay(true);
        let stream: Box<dyn Duplex> = if secure {
            let connector = tokio_rustls::TlsConnector::from(tls().map_err(DialError::network)?);
            let name = rustls::pki_types::ServerName::try_from(host).map_err(DialError::network)?;
            Box::new(connector.connect(name, tcp).await.map_err(DialError::network)?)
        } else {
            Box::new(tcp)
        };
        match tokio_tungstenite::client_async(request, stream).await {
            Ok((socket, _)) => Ok(socket),
            Err(tungstenite::Error::Http(response)) => Err(DialError {
                status: Some(response.status().as_u16()),
                retry_after: retry_after(&response),
                code: response.body().as_deref().and_then(error_code),
                ..DialError::network("")
            }),
            Err(error) => Err(DialError::network(error)),
        }
    };
    tokio::time::timeout(DIAL_TIMEOUT, dialing)
        .await
        .unwrap_or_else(|_| Err(DialError::network("Gateway did not answer in time")))
}

#[cfg(test)]
#[path = "dial_tests.rs"]
mod tests;
