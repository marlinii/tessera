//! The one-time invite that pairs a phone: shown by the library as a QR
//! code, scanned by the phone.
//!
//! It carries what a hub's invite does — where the library is, its key, a
//! secret that works once and not for long, the relay it can be reached
//! through — under a prefix of its own, so a phone invite cannot be taken
//! for a peer's, nor a peer's for a phone's. The library keeps only a hash
//! of the secret.

use std::net::SocketAddr;

use iroh::{EndpointAddr, TransportAddr};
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
    /// compact alphanumeric mode, of a few bytes laid end to end (see
    /// [`PhoneInvite::bytes`]): a code small enough for any phone's camera
    /// to read off a screen.
    pub fn encode(&self) -> String {
        format!(
            "{PREFIX}{}",
            data_encoding::BASE32_NOPAD.encode(&self.bytes())
        )
    }

    /// The invite as bytes: the hub's key (32), the secret (16), the name;
    /// each address — `4` and an IPv4 address and port, `6` and an IPv6 one,
    /// `R` and a relay's URL; then, if there is one, the relay's pin.
    /// Strings are a length byte and UTF-8.
    fn bytes(&self) -> Vec<u8> {
        fn string(out: &mut Vec<u8>, s: &str) {
            let mut end = s.len().min(255);
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            out.push(end as u8);
            out.extend_from_slice(&s.as_bytes()[..end]);
        }
        let mut out = Vec::with_capacity(160);
        out.extend_from_slice(self.addr.id.as_bytes());
        out.extend_from_slice(&self.secret);
        string(&mut out, &self.name);
        // Addresses of kinds this does not know are left out.
        let addrs: Vec<Vec<u8>> = self
            .addr
            .addrs
            .iter()
            .filter_map(|a| {
                let mut one = Vec::with_capacity(19);
                match a {
                    TransportAddr::Ip(SocketAddr::V4(v4)) => {
                        one.push(b'4');
                        one.extend_from_slice(&v4.ip().octets());
                        one.extend_from_slice(&v4.port().to_be_bytes());
                    }
                    TransportAddr::Ip(SocketAddr::V6(v6)) => {
                        one.push(b'6');
                        one.extend_from_slice(&v6.ip().octets());
                        one.extend_from_slice(&v6.port().to_be_bytes());
                    }
                    TransportAddr::Relay(url) => {
                        one.push(b'R');
                        string(&mut one, url.as_str());
                    }
                    _ => return None,
                }
                Some(one)
            })
            .take(255)
            .collect();
        out.push(addrs.len() as u8);
        for one in addrs {
            out.extend_from_slice(&one);
        }
        if let Some(pin) = &self.relay_tls {
            string(&mut out, &pin.host);
            string(&mut out, &pin.tls);
        }
        out
    }

    /// [`PhoneInvite::bytes`] read back.
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        struct Reader<'a>(&'a [u8]);
        impl<'a> Reader<'a> {
            fn take(&mut self, n: usize) -> Option<&'a [u8]> {
                if self.0.len() < n {
                    return None;
                }
                let (head, rest) = self.0.split_at(n);
                self.0 = rest;
                Some(head)
            }
            fn byte(&mut self) -> Option<u8> {
                self.take(1).map(|b| b[0])
            }
            fn string(&mut self) -> Option<String> {
                let n = self.byte()? as usize;
                String::from_utf8(self.take(n)?.to_vec()).ok()
            }
            fn port(&mut self) -> Option<u16> {
                Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
            }
        }
        let mut r = Reader(bytes);
        let id = iroh::PublicKey::from_bytes(r.take(32)?.try_into().ok()?).ok()?;
        let secret: [u8; 16] = r.take(16)?.try_into().ok()?;
        let name = r.string()?;
        let mut addrs = Vec::new();
        for _ in 0..r.byte()? {
            addrs.push(match r.byte()? {
                b'4' => {
                    let ip: [u8; 4] = r.take(4)?.try_into().ok()?;
                    TransportAddr::Ip(SocketAddr::from((ip, r.port()?)))
                }
                b'6' => {
                    let ip: [u8; 16] = r.take(16)?.try_into().ok()?;
                    TransportAddr::Ip(SocketAddr::from((ip, r.port()?)))
                }
                b'R' => TransportAddr::Relay(r.string()?.parse().ok()?),
                _ => return None,
            });
        }
        let relay_tls = if r.0.is_empty() {
            None
        } else {
            Some(tessera_relay::tls::Pin {
                host: r.string()?,
                tls: r.string()?,
            })
        };
        if !r.0.is_empty() {
            return None;
        }
        Some(PhoneInvite {
            addr: EndpointAddr::from_parts(id, addrs),
            secret,
            name,
            relay_tls,
        })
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
        data_encoding::BASE32_NOPAD
            .decode(body.as_bytes())
            .ok()
            .and_then(|bytes| PhoneInvite::from_bytes(&bytes))
            .ok_or_else(|| SyncError::Invalid("the invite is damaged".into()))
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
    fn every_kind_of_address_and_a_pin_survive() {
        let full = EndpointAddr::from_parts(
            addr().id,
            [
                TransportAddr::Ip("192.168.1.20:36449".parse().unwrap()),
                TransportAddr::Ip("[fd00::1:2]:41061".parse().unwrap()),
                TransportAddr::Relay("https://relay.example.org./".parse().unwrap()),
            ],
        );
        let pin = tessera_relay::tls::Pin {
            host: "relay.example.org".into(),
            tls: "ab".repeat(32),
        };
        let invite = PhoneInvite::new(full, "Kitchen Mac — Ünïcode", Some(pin)).unwrap();
        let text = invite.encode();
        assert_eq!(PhoneInvite::decode(&text).unwrap(), invite);
        // Cut short, or with something added: damaged, not misread.
        assert!(PhoneInvite::decode(&text[..text.len() - 8]).is_err());
        assert!(PhoneInvite::decode(&format!("{text}AAAAAAAA")).is_err());
    }

    #[test]
    fn a_computer_with_many_addresses_still_makes_a_small_code() {
        // Wi-Fi, Ethernet, a VPN, container and VM bridges: a dozen.
        let many = EndpointAddr::from_parts(
            addr().id,
            (1..=12).map(|i| TransportAddr::Ip(format!("192.168.{i}.20:36449").parse().unwrap())),
        );
        let invite = PhoneInvite::new(many, "Test Library", None).unwrap();
        let text = invite.encode();
        assert_eq!(PhoneInvite::decode(&text).unwrap(), invite);
        // Small enough for any phone to scan off a screen; the first, JSON,
        // form of the same invite took 831 characters.
        assert!(text.len() < 260, "{} characters", text.len());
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
