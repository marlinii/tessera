//! One-time invites: how two hubs meet (spec §9.3, "pairing, not accounts").
//!
//! An invite carries where the inviting hub is, who it is (its public key),
//! and a secret that works once and not for long. It travels out of band —
//! a QR code, a message — and whoever redeems it first is pinned as a peer.
//! The inviting hub keeps only a hash of the secret, so neither a copy of its
//! database nor a copy of its audit log can be used to pair.
//!
//! The text form is upper-case base32 so that a QR code can carry it in the
//! compact alphanumeric mode, and so that it survives being read aloud.

use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

use crate::ShareError;

/// What every invite's text starts with.
const PREFIX: &str = "TESSERA1";

/// A decoded invite.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Invite {
    /// The inviting hub: its key, and where it was when it invited.
    pub addr: EndpointAddr,
    /// The one-time secret.
    pub secret: [u8; 16],
    /// What the inviting hub calls itself.
    pub name: String,
    /// The certificate of the relay the inviting hub is reachable through,
    /// vouched for by the invite itself — so the first connection can go
    /// through that relay, encrypted, before anything else has been said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_tls: Option<tessera_relay::tls::Pin>,
}

impl Invite {
    /// A fresh invite from `addr`, with a new random secret.
    pub fn new(addr: EndpointAddr, name: &str) -> Result<Self, ShareError> {
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).map_err(|e| ShareError::Invalid(e.to_string()))?;
        Ok(Invite {
            addr,
            secret,
            name: name.to_string(),
            relay_tls: None,
        })
    }

    /// The text to hand over.
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("an invite serialises");
        format!("{PREFIX}{}", data_encoding::BASE32_NOPAD.encode(&json))
    }

    /// Read an invite back, forgiving the whitespace and case that copying
    /// one by hand introduces.
    pub fn decode(text: &str) -> Result<Self, ShareError> {
        let cleaned: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        let body = cleaned
            .strip_prefix(PREFIX)
            .ok_or_else(|| ShareError::Invalid("that is not a Tessera invite".into()))?;
        let json = data_encoding::BASE32_NOPAD
            .decode(body.as_bytes())
            .map_err(|_| ShareError::Invalid("the invite is damaged".into()))?;
        serde_json::from_slice(&json)
            .map_err(|_| ShareError::Invalid("the invite is damaged".into()))
    }
}

/// The form a secret is stored and compared in.
pub fn secret_hash(secret: &[u8]) -> String {
    blake3::hash(secret).to_hex().to_string()
}

/// Hex, for the wire.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Back from hex; `None` for anything that is not.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invite_survives_being_copied_by_hand() {
        let key = iroh::SecretKey::generate();
        let invite = Invite::new(EndpointAddr::new(key.public()), "Marlin's hub").unwrap();
        let text = invite.encode();
        assert!(text.starts_with(PREFIX));
        assert!(text
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
        // Broken across lines and lower-cased on the way.
        let mangled = format!("{}\n  {}", &text[..20].to_lowercase(), &text[20..]);
        assert_eq!(Invite::decode(&mangled).unwrap(), invite);
        assert!(Invite::decode("hello").is_err());
        assert!(Invite::decode(&format!("{PREFIX}AAAA")).is_err());
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(
            unhex(&hex(&[0, 1, 254, 255])).unwrap(),
            vec![0, 1, 254, 255]
        );
        assert!(unhex("abc").is_none());
        assert!(unhex("zz").is_none());
    }
}
