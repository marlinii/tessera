//! The live relay's TLS: real encryption on the hop between a hub and a
//! relay, with no domain name and no certificate authority.
//!
//! A relay makes a certificate of its own, once, and keeps it beside its key.
//! What vouches for it is not a CA but its **fingerprint**, carried only over
//! channels something else already authenticates:
//!
//! - a hub asks its own relay over the mailbox protocol, which is iroh QUIC
//!   to the relay's key — the key the owner gave it — so the answer is the
//!   relay's own;
//! - an invite carries the inviting hub's relay fingerprint, the invite being
//!   the out-of-band channel pairing already trusts with a secret;
//! - a hub asks each peer's relay the same way it asks its own, by the key
//!   the peer named it by when they paired.
//!
//! Every endpoint checks relay certificates through [`PinnedVerifier`]: a
//! relay host with vouched-for fingerprints must present one of them, or the
//! connection is refused; a host with none — a relay the owner named, with a
//! certificate from a public CA — is checked the ordinary way. So the hop is
//! encrypted against anyone watching the network, and nobody can stand in
//! for a relay without its private key.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, RwLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

/// A certificate's fingerprint: BLAKE3 of its DER, hex.
pub fn fingerprint(der: &[u8]) -> String {
    blake3::hash(der).to_hex().to_string()
}

/// Relay hosts, and the fingerprints vouched for at each — one table per
/// endpoint, holding only what that endpoint was itself told.
#[derive(Clone, Debug, Default)]
pub struct Pins {
    by_host: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    /// Fingerprints the owner gave this hub themselves — its own relay's,
    /// in the address they pasted — trusted wherever that relay is found.
    anywhere: Arc<RwLock<HashSet<String>>>,
}

/// The host a relay URL names, as TLS sees it: brackets off an IPv6 literal.
pub fn host_of(url: &iroh::RelayUrl) -> Option<String> {
    url.host_str()
        .map(|h| h.trim_start_matches('[').trim_end_matches(']').to_string())
}

/// A relay certificate vouched for: the relay's host and the fingerprint
/// it serves. Carried in invites and pairing, so a hub can reach another
/// through its relay before anything else has been said.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Pin {
    /// The relay's host, as its URL names it.
    pub host: String,
    /// Its certificate's fingerprint (see [`fingerprint`]).
    pub tls: String,
}

impl Pin {
    /// Vouch for it in `pins` — only when `addr`, the address of whoever
    /// gave it, names a relay at that host: a hub vouches for its own relay,
    /// and for no one else's.
    pub fn vouch_for(&self, addr: &iroh::EndpointAddr, pins: &Pins) {
        let names_it = addr
            .relay_urls()
            .any(|url| host_of(url).as_deref() == Some(self.host.as_str()));
        if names_it {
            pins.pin(&self.host, &self.tls);
        }
    }
}

impl Pins {
    /// Vouch for `fingerprint` at relay `host`.
    pub fn pin(&self, host: &str, fingerprint: &str) {
        let fingerprint = fingerprint.trim().to_ascii_lowercase();
        if host.is_empty() || fingerprint.len() != 64 {
            return;
        }
        self.by_host
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entry(host.to_string())
            .or_default()
            .insert(fingerprint);
    }

    /// Whether `fingerprint` is vouched for at `host`.
    pub fn pinned(&self, host: &str, fingerprint: &str) -> bool {
        self.by_host
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(host)
            .is_some_and(|set| set.contains(fingerprint))
    }

    /// The pin for a relay URL, when its fingerprint is vouched for here.
    pub fn pin_of(&self, url: &iroh::RelayUrl) -> Option<Pin> {
        let host = host_of(url)?;
        let pins = self.by_host.read().unwrap_or_else(|e| e.into_inner());
        let tls = pins.get(&host)?.iter().next()?.clone();
        Some(Pin { host, tls })
    }

    /// Trust `fingerprint` at whatever host it is met: only for what the
    /// owner gave this hub themselves.
    pub fn trust_anywhere(&self, fingerprint: &str) {
        let fingerprint = fingerprint.trim().to_ascii_lowercase();
        if fingerprint.len() == 64 {
            self.anywhere
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(fingerprint);
        }
    }

    fn trusted_anywhere(&self, fingerprint: &str) -> bool {
        self.anywhere
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(fingerprint)
    }

    fn vouched(&self, host: &str) -> Option<HashSet<String>> {
        self.by_host
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(host)
            .cloned()
    }

    /// How an endpoint checks relay certificates: [`PinnedVerifier`] over
    /// these pins.
    pub fn ca_tls_config(&self) -> iroh_relay::tls::CaTlsConfig {
        let pins = self.clone();
        iroh_relay::tls::CaTlsConfig::custom_server_cert_verifier(Arc::new(move |provider| {
            Ok(Arc::new(PinnedVerifier::new(provider, pins.clone())?)
                as Arc<dyn ServerCertVerifier>)
        }))
    }
}

/// Checks relay certificates (see the module docs).
#[derive(Debug)]
pub struct PinnedVerifier {
    webpki: Arc<rustls::client::WebPkiServerVerifier>,
    provider: Arc<CryptoProvider>,
    pins: Pins,
}

impl PinnedVerifier {
    fn new(provider: Arc<CryptoProvider>, pins: Pins) -> std::io::Result<Self> {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let webpki = rustls::client::WebPkiServerVerifier::builder_with_provider(
            Arc::new(roots),
            provider.clone(),
        )
        .build()
        .map_err(std::io::Error::other)?;
        Ok(PinnedVerifier {
            webpki,
            provider,
            pins,
        })
    }
}

impl ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let host = match server_name {
            ServerName::DnsName(name) => name.as_ref().to_string(),
            ServerName::IpAddress(ip) => std::net::IpAddr::from(*ip).to_string(),
            _ => String::new(),
        };
        let print = fingerprint(end_entity.as_ref());
        if self.pins.trusted_anywhere(&print) {
            return Ok(ServerCertVerified::assertion());
        }
        match self.pins.vouched(&host) {
            Some(set) => {
                if set.contains(&print) {
                    Ok(ServerCertVerified::assertion())
                } else {
                    Err(rustls::Error::General(format!(
                        "the relay at {host} presented a certificate nobody vouched for"
                    )))
                }
            }
            None => self.webpki.verify_server_cert(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                now,
            ),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// The live relay's certificate and key, made the first time and kept in
/// `dir` (the key readable only by this user), and its fingerprint.
pub fn relay_certificate(
    dir: &Path,
) -> std::io::Result<(CertificateDer<'static>, PrivateKeyDer<'static>, String)> {
    let (cert_path, key_path) = (dir.join("live-cert.der"), dir.join("live-key.der"));
    let (cert, key) = match (std::fs::read(&cert_path), std::fs::read(&key_path)) {
        (Ok(cert), Ok(key)) => (cert, key),
        _ => {
            let made = rcgen::generate_simple_self_signed(vec!["tessera-relay".to_string()])
                .map_err(std::io::Error::other)?;
            let cert = made.cert.der().to_vec();
            let key = made.signing_key.serialize_der();
            write_private(&key_path, &key)?;
            std::fs::write(&cert_path, &cert)?;
            (cert, key)
        }
    };
    let print = fingerprint(&cert);
    Ok((
        CertificateDer::from(cert),
        PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key)),
        print,
    ))
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// The cryptography the relay's TLS runs on: *ring*, as iroh's does for
/// every connection. rustls 0.23.48 deprecated it for having no post-quantum
/// key exchange; moving this one hop to aws-lc-rs, while iroh's own
/// connections stay on *ring*, would add a C library to the phone's core and
/// protect nothing more. It moves when iroh does.
#[allow(deprecated)]
pub(crate) fn crypto() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The TLS the live relay serves with.
pub fn server_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) -> std::io::Result<rustls::ServerConfig> {
    rustls::ServerConfig::builder_with_provider(Arc::new(crypto()))
        .with_safe_default_protocol_versions()
        .map_err(std::io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_certificate_is_kept_and_only_its_fingerprint_passes() {
        let dir = tempfile::tempdir().unwrap();
        let (cert, _, print) = relay_certificate(dir.path()).unwrap();
        let (again, _, same) = relay_certificate(dir.path()).unwrap();
        assert_eq!(
            (cert.as_ref(), &print),
            (again.as_ref(), &same),
            "kept, not remade"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("live-key.der"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let provider = Arc::new(crypto());
        let pins = Pins::default();
        let verifier = PinnedVerifier::new(provider, pins.clone()).unwrap();
        let name = ServerName::try_from("203.0.113.9").unwrap();
        let check = || verifier.verify_server_cert(&cert, &[], &name, &[], UnixTime::now());
        // Unvouched and self-signed: refused by the ordinary check.
        assert!(check().is_err());
        // Another certificate vouched for at that host: still refused.
        pins.pin("203.0.113.9", &"ab".repeat(32));
        assert!(check().is_err());
        // Its own fingerprint vouched for: accepted.
        pins.pin("203.0.113.9", &print);
        assert!(check().is_ok());
        assert!(pins.pinned("203.0.113.9", &print));
        // Another endpoint's table is its own.
        assert!(!Pins::default().pinned("203.0.113.9", &print));
    }
}
