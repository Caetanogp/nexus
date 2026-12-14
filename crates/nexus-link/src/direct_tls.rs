//! The direct listener's TLS (LINK.md 10.9). Android release builds refuse cleartext `ws://`, so the direct listener
//! also speaks TLS on the same port, and the phone dials it with this computer's certificate pinned. TLS adds no trust:
//! the Noise handshake and `auth` inside still authenticate both ends.
//!
//! One self-signed certificate per computer: ECDSA P-256 with SHA-256, subject CN `Nexus direct link`, no names, valid
//! from 2026-01-01 to 2126-01-01. It is made on first use and kept in the computer's link folder as `direct-tls.key`
//! (PKCS#8 DER, mode 0600) and `direct-tls.crt` (DER). A pair that is missing, unreadable, or whose key does not match
//! the certificate is replaced by a new one. The pin `hello.directTls` carries is
//! `base64url(SHA-256(certificate DER))`, without padding.

use std::io::{self, Write as _};
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;
use tokio_rustls::TlsAcceptor;

/// The private key's file in the link folder: PKCS#8 DER, mode 0600.
pub const KEY_FILE: &str = "direct-tls.key";
/// The certificate's file in the link folder: DER.
pub const CERT_FILE: &str = "direct-tls.crt";
/// The certificate's subject common name.
pub const COMMON_NAME: &str = "Nexus direct link";
/// The one application protocol: the WebSocket upgrade is HTTP/1.1.
pub const ALPN: &[u8] = b"http/1.1";

/// The pin of a certificate: `base64url(SHA-256(der))`, no padding.
pub fn pin(der: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, der);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest.as_ref())
}

/// This computer's TLS for the direct listener: its server config and its certificate's pin.
#[derive(Clone)]
pub struct Tls {
    config: Arc<ServerConfig>,
    pin: String,
}

impl std::fmt::Debug for Tls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tls").field("pin", &self.pin).finish_non_exhaustive()
    }
}

impl Tls {
    /// The pair kept in `dir`, or a new one written there when it is missing, unreadable or mismatched.
    pub fn load_or_create(dir: &Path) -> io::Result<Tls> {
        if let Some(tls) = Self::load(dir) {
            return Ok(tls);
        }
        let (cert, key) = generate()?;
        std::fs::create_dir_all(dir)?;
        // The key goes first: a crash between the two leaves a mismatched pair, which the next start replaces.
        write_file(&dir.join(KEY_FILE), &key, 0o600)?;
        write_file(&dir.join(CERT_FILE), &cert, 0o644)?;
        Self::from_der(cert, key).map_err(io::Error::other)
    }

    /// The pair kept in `dir` when both files read and the key is the certificate's.
    fn load(dir: &Path) -> Option<Tls> {
        let key = std::fs::read(dir.join(KEY_FILE)).ok()?;
        let cert = std::fs::read(dir.join(CERT_FILE)).ok()?;
        Self::from_der(cert, key).ok()
    }

    /// A server config for this certificate and key: TLS 1.2 and 1.3, ALPN `http/1.1`, aws-lc-rs.
    pub fn from_der(cert: Vec<u8>, key: Vec<u8>) -> Result<Tls, rustls::Error> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let pin = pin(&cert);
        let cert = CertificateDer::from(cert);
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key));
        // `from_der` lets a pair whose match it cannot tell through; a pair kept here must match for certain.
        CertifiedKey::from_der(vec![cert.clone()], key.clone_key(), &provider)?.keys_match()?;
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])?
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)?;
        config.alpn_protocols = vec![ALPN.to_vec()];
        Ok(Tls {
            config: Arc::new(config),
            pin,
        })
    }

    /// `base64url(SHA-256(certificate DER))`, no padding.
    pub fn pin(&self) -> &str {
        &self.pin
    }

    pub(crate) fn acceptor(&self) -> TlsAcceptor {
        TlsAcceptor::from(self.config.clone())
    }
}

/// A new certificate and its PKCS#8 key, both DER.
fn generate() -> io::Result<(Vec<u8>, Vec<u8>)> {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(io::Error::other)?;
    let mut params = rcgen::CertificateParams::default();
    let mut name = rcgen::DistinguishedName::new();
    name.push(rcgen::DnType::CommonName, COMMON_NAME);
    params.distinguished_name = name;
    params.subject_alt_names = Vec::new();
    params.not_before = time::macros::datetime!(2026-01-01 0:00 UTC);
    params.not_after = time::macros::datetime!(2126-01-01 0:00 UTC);
    let cert = params.self_signed(&key).map_err(io::Error::other)?;
    Ok((cert.der().to_vec(), key.serialize_der()))
}

/// Writes `bytes` to `path` through a new file beside it, created with `mode`, then renamed over the old one.
fn write_file(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".new");
    let temp = std::path::PathBuf::from(temp);
    let _ = std::fs::remove_file(&temp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let written = options.open(&temp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    match written.and_then(|()| std::fs::rename(&temp, path)) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("nxl-tls-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|window| window == needle)
    }

    #[test]
    fn the_pin_is_unpadded_base64url_of_the_sha256() {
        // SHA-256 of "abc" is ba7816bf…; its base64url has no padding.
        assert_eq!(pin(b"abc"), "ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0");
    }

    #[test]
    fn the_pair_is_made_once_and_kept() {
        let dir = dir("kept");
        let first = Tls::load_or_create(&dir).expect("made");
        let cert = std::fs::read(dir.join(CERT_FILE)).expect("cert");
        let key = std::fs::read(dir.join(KEY_FILE)).expect("key");
        assert_eq!(first.pin(), pin(&cert));
        assert_eq!(first.pin().len(), 43, "32 bytes, unpadded");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(KEY_FILE))
                .expect("meta")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "the key is the owner's only");
        }
        // The certificate: its subject, no names, and its dates (UTCTime before 2050, GeneralizedTime after).
        assert!(contains(&cert, COMMON_NAME.as_bytes()));
        assert!(!contains(&cert, &[0x06, 0x03, 0x55, 0x1d, 0x11]), "no subjectAltName");
        assert!(contains(&cert, b"260101000000Z"));
        assert!(contains(&cert, b"21260101000000Z"));
        // P-256 and ECDSA with SHA-256.
        assert!(contains(
            &cert,
            &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]
        ));
        assert!(contains(
            &cert,
            &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02]
        ));

        let again = Tls::load_or_create(&dir).expect("kept");
        assert_eq!(again.pin(), first.pin(), "the same certificate");
        assert_eq!(std::fs::read(dir.join(KEY_FILE)).expect("key"), key, "the same key");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_pair_is_replaced() {
        let dir = dir("broken");
        let first = Tls::load_or_create(&dir).expect("made");

        // A corrupt certificate.
        std::fs::write(dir.join(CERT_FILE), b"not a certificate").expect("corrupt");
        let second = Tls::load_or_create(&dir).expect("replaced");
        assert_ne!(second.pin(), first.pin());
        assert_eq!(pin(&std::fs::read(dir.join(CERT_FILE)).expect("cert")), second.pin());

        // A key that is not the certificate's.
        let other = dir.join("other");
        let _ = Tls::load_or_create(&other).expect("another pair");
        std::fs::copy(other.join(KEY_FILE), dir.join(KEY_FILE)).expect("swap the key");
        let third = Tls::load_or_create(&dir).expect("replaced");
        assert_ne!(third.pin(), second.pin());
        assert_eq!(Tls::load_or_create(&dir).expect("kept").pin(), third.pin());

        // A missing key.
        std::fs::remove_file(dir.join(KEY_FILE)).expect("remove");
        let fourth = Tls::load_or_create(&dir).expect("replaced");
        assert_ne!(fourth.pin(), third.pin());

        // A corrupt key.
        std::fs::write(dir.join(KEY_FILE), b"not a key").expect("corrupt");
        let fifth = Tls::load_or_create(&dir).expect("replaced");
        assert_ne!(fifth.pin(), fourth.pin());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
