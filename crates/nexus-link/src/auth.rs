//! What each side binds and signs: the Noise prologue, the identity step's message over the handshake hash, and the
//! proof headers on Gateway's WebSocket routes. The device's Ed25519 key signs; this module only says the bytes and
//! verifies.

use base64::Engine as _;
use ring::signature::{ED25519, UnparsedPublicKey};

/// Which identity signs an `auth` message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Phone,
    Computer,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Phone => "phone",
            Side::Computer => "computer",
        }
    }
}

/// Who the link is for: the same strings on both sides, or the handshake fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// The Gateway origin, scheme and host only (`https://gw.example`).
    pub gateway_origin: String,
    pub tenant_id: String,
    pub person_id: String,
    pub computer_id: String,
}

impl Binding {
    /// `"nexus-link-v1\n" + gatewayOrigin + "\n" + tenantId + "\n" + personId + "\n" + computerId`.
    pub fn prologue(&self) -> Vec<u8> {
        format!(
            "nexus-link-v1\n{}\n{}\n{}\n{}",
            self.gateway_origin, self.tenant_id, self.person_id, self.computer_id
        )
        .into_bytes()
    }
}

/// The origin of a Gateway base URL, as a browser writes it (LINK.md, section 4): lowercase scheme and host, no
/// userinfo, no path, and no port when it is the scheme's default (`https://GW.example:443/api` is
/// `https://gw.example`; `http://127.0.0.1:8080` stays).
pub fn origin(base: &str) -> String {
    let base = base.trim();
    let Some((scheme, rest)) = base.split_once("://") else {
        return base.trim_end_matches('/').to_ascii_lowercase();
    };
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Userinfo ends at the last `@` of the authority.
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let (host, port) = match host_port.strip_prefix('[') {
        // An IPv6 literal: `[::1]` or `[::1]:8080`.
        Some(inner) => match inner.split_once(']') {
            Some((address, after)) => (format!("[{address}]"), after.strip_prefix(':').unwrap_or_default()),
            None => (host_port.to_string(), ""),
        },
        None => match host_port.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), port),
            None => (host_port.to_string(), ""),
        },
    };
    let host = host.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "https" | "wss" => Some("443"),
        "http" | "ws" => Some("80"),
        _ => None,
    };
    let port = port.trim_start_matches('0');
    if port.is_empty() || Some(port) == default {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

/// The bytes `side` signs in its `auth`: `"nexus-link-auth-v1\n" + side + "\n"`, then the 32 raw bytes of `h`.
pub fn auth_message(side: Side, hash: &[u8; 32]) -> Vec<u8> {
    let mut message = format!("nexus-link-auth-v1\n{}\n", side.as_str()).into_bytes();
    message.extend_from_slice(hash);
    message
}

/// Standard base64 with padding, as the link's signatures are written.
pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Reads standard base64 with padding.
pub fn unb64(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

/// Whether `signature` (standard base64) is `key`'s Ed25519 signature over `message`.
pub fn verify(key: &[u8; 32], message: &[u8], signature: &str) -> bool {
    unb64(signature)
        .filter(|signature| signature.len() == 64)
        .is_some_and(|signature| {
            UnparsedPublicKey::new(&ED25519, key)
                .verify(message, &signature)
                .is_ok()
        })
}

/// The role a leg takes on Gateway's routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    Host,
    Connect,
}

/// The text a device signs for `x-nexus-link-proof`: `"nexus-link-gateway-v1\n" + role + "\n" + gatewayOrigin + "\n" +
/// computerId + "\n" + deviceId + "\n" + issuedAt`.
pub fn gateway_proof(leg: Leg, gateway_origin: &str, computer_id: &str, device_id: &str, issued_at: &str) -> String {
    let role = match leg {
        Leg::Host => "host",
        Leg::Connect => "connect",
    };
    format!("nexus-link-gateway-v1\n{role}\n{gateway_origin}\n{computer_id}\n{device_id}\n{issued_at}")
}

/// The text a device signs for `x-nexus-link-proof` on the session server's sockets: `"nexus-session-server-v1\n" +
/// role + "\n" + gatewayOrigin + "\n" + computerId + "\n" + deviceId + "\n" + issuedAt`. Its own first line, so a device
/// link proof cannot stand in for it. `role` is `serve` for a computer.
pub fn session_server_proof(
    role: &str,
    gateway_origin: &str,
    computer_id: &str,
    device_id: &str,
    issued_at: &str,
) -> String {
    format!("nexus-session-server-v1\n{role}\n{gateway_origin}\n{computer_id}\n{device_id}\n{issued_at}")
}

/// The text both devices sign for `PUT /v1/computers/{computerId}/machine-devices/{deviceId}`: the computer's runner
/// device says that `device_id` is on the same machine, and `device_id` says the same. The lines are
/// `nexus-computer-same-machine-v1`, the Gateway origin, the tenant, the person, the computer, the runner device, the
/// device and `issuedAt`, joined by `\n`, with no newline at the end.
pub fn same_machine_proof(
    gateway_origin: &str,
    tenant_id: &str,
    person_id: &str,
    computer_id: &str,
    runner_device_id: &str,
    device_id: &str,
    issued_at: &str,
) -> String {
    format!(
        "nexus-computer-same-machine-v1\n{gateway_origin}\n{tenant_id}\n{person_id}\n{computer_id}\n{runner_device_id}\n{device_id}\n{issued_at}"
    )
}

/// Unix milliseconds as RFC 3339 in UTC, with milliseconds.
pub fn rfc3339(ms: i64) -> String {
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let format =
        time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");
    at.format(&format).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_keep_scheme_and_host_only() {
        assert_eq!(origin("https://GW.example/"), "https://gw.example");
        assert_eq!(origin("https://gw.example/v1/x?y"), "https://gw.example");
        assert_eq!(origin("http://127.0.0.1:8080"), "http://127.0.0.1:8080");
    }

    #[test]
    fn the_signed_texts_are_the_contracts() {
        let binding = Binding {
            gateway_origin: "https://gw.example".into(),
            tenant_id: "t".into(),
            person_id: "p".into(),
            computer_id: "c".into(),
        };
        assert_eq!(binding.prologue(), b"nexus-link-v1\nhttps://gw.example\nt\np\nc");
        let message = auth_message(Side::Computer, &[7; 32]);
        assert!(message.starts_with(b"nexus-link-auth-v1\ncomputer\n"));
        assert_eq!(message.len(), "nexus-link-auth-v1\ncomputer\n".len() + 32);
        assert_eq!(
            gateway_proof(Leg::Host, "https://gw.example", "c", "d", "2026-12-04T10:00:00.000Z"),
            "nexus-link-gateway-v1\nhost\nhttps://gw.example\nc\nd\n2026-12-04T10:00:00.000Z"
        );
        assert_eq!(
            same_machine_proof(
                "https://gw.example",
                "t",
                "p",
                "c",
                "dev_desk",
                "dev_cli",
                "2026-12-04T10:00:00.000Z"
            ),
            "nexus-computer-same-machine-v1\nhttps://gw.example\nt\np\nc\ndev_desk\ndev_cli\n2026-12-04T10:00:00.000Z"
        );
        assert_eq!(rfc3339(1_764_842_400_123), "2025-12-04T10:00:00.123Z");
    }
}
