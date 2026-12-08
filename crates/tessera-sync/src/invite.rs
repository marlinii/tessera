//! The one-time invite that pairs a phone: shown by the library as a QR
//! code, scanned by the phone.
//!
//! It carries what a hub's invite does — where the library is, its key, a
//! secret that works once and not for long, the relay it can be reached
//! through — under a prefix of its own, so a phone invite cannot be taken
//! for a peer's, nor a peer's for a phone's. The library keeps only a hash
//! of the secret.

use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

use crate::SyncError;

/// What every phone invite's text starts with.
const PREFIX: &str = "TESSERAPHONE1";

/// A decoded phone invite.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PhoneInvite {
    /// The library's hub: its key, and where it was when it invited.
    pub addr: EndpointAddr,
    /// The one-time secret.
    pub secret: [u8; 16],
    /// What the library's hub calls itself.
    pub name: String,
    /// The certificate of the relay the hub is reachable through, vouched
    /// for by the invite itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_tls: Option<tessera_relay::tls::Pin>,
}

impl PhoneInvite {
    /// A fresh invite from `addr`, with a new random secret.
    pub fn new(
        addr: EndpointAddr,
        name: &str,
        relay_tls: Option<tessera_relay::tls::Pin>,
    ) -> Result<Self, SyncError> {
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).map_err(|e| SyncError::Invalid(e.to_string()))?;
        Ok(PhoneInvite {
            addr,
            secret,
            name: name.to_string(),
            relay_tls,
        })
    }

    /// The text to show. Upper-case base32, so a QR code carries it in the
    /// compact alphanumeric mode.
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("an invite serialises");
        format!("{PREFIX}{}", data_encoding::BASE32_NOPAD.encode(&json))
    }

    /// Read an invite back, forgiving whitespace and case.
    pub fn decode(text: &str) -> Result<Self, SyncError> {
        let cleaned: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        let Some(body) = cleaned.strip_prefix(PREFIX) else {
            return Err(SyncError::Invalid(
                if cleaned.starts_with("TESSERA1") {
                    "that is an invite for another person's library, not for a phone"
                } else {
                    "that is not a Tessera phone invite"
                }
                .into(),
            ));
        };
        let json = data_encoding::BASE32_NOPAD
            .decode(body.as_bytes())
            .map_err(|_| SyncError::Invalid("the invite is damaged".into()))?;
        serde_json::from_slice(&json)
            .map_err(|_| SyncError::Invalid("the invite is damaged".into()))
    }

    /// The secret, as the library stores it.
    pub fn secret_hash(&self) -> String {
        secret_hash(&hex(&self.secret))
    }
}

/// The form a secret, sent as hex, is kept and compared in.
pub fn secret_hash(secret_hex: &str) -> String {
    blake3::hash(secret_hex.to_ascii_lowercase().as_bytes())
        .to_hex()
        .to_string()
}

/// Hex, for the wire.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr() -> EndpointAddr {
        EndpointAddr::new(iroh::SecretKey::from_bytes(&[7u8; 32]).public())
    }

    #[test]
    fn an_invite_survives_being_shown_and_scanned() {
        let invite = PhoneInvite::new(addr(), "Home library", None).unwrap();
        let text = invite.encode();
        assert!(text.starts_with("TESSERAPHONE1"));
        assert!(text
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
        let read = PhoneInvite::decode(&format!(" {}\n", text.to_lowercase())).unwrap();
        assert_eq!(read, invite);
        assert_eq!(read.secret_hash(), invite.secret_hash());
    }

    #[test]
    fn a_peers_invite_is_not_a_phones() {
        let err = PhoneInvite::decode("TESSERA1ABCDEF").unwrap_err();
        assert!(
            err.to_string().contains("another person's library"),
            "{err}"
        );
        assert!(PhoneInvite::decode("hello").is_err());
        assert!(PhoneInvite::decode("TESSERAPHONE1!!!").is_err());
    }
}
