//! Pairing codes: four words read aloud instead of a long invite (spec §9.3,
//! "a short-lived pairing string exchanged out-of-band").
//!
//! `harbor-violin-tunnel-ozone`: the first two words say where to look, the
//! four together are a password.
//!
//! - **Where.** The inviting hub leaves where it is in the BitTorrent
//!   Mainline DHT — millions of nodes, run by no one — under a key made from
//!   the first two words (BEP 44). Anyone told those two words can read it,
//!   or write over it; neither gets them anywhere. A hub reachable through a
//!   relay leaves only that relay, and the certificate it serves — what the
//!   hub already publishes under its own key, and the one thing the other
//!   hub cannot reach it without; a hub with no relay has nothing to give
//!   but its own IP addresses, and leaves those. Once the code is used, runs
//!   out of tries or runs out of time, the hub writes over the record with
//!   nothing. A code given just before the hub stops stays in the DHT until
//!   its nodes drop it, after about two hours.
//! - **Who.** The two hubs then run SPAKE2 with all four words. Each ends
//!   with the same key only if both used the same words; someone who does
//!   not know them gets one guess per try and no way to test guesses on their
//!   own — and the inviting hub allows [`TRIES`] tries a code. Under that key
//!   the inviting hub hands over an ordinary invite, and pairing goes on as
//!   from a pasted one: the invite is what is checked, once, as ever.
//!
//! The words are BIP 39's English list: 2,048, each told apart by its first
//! four letters. Four words are 44 bits. The 22 that say where are no secret
//! from the DHT's nodes; the password itself is never in the DHT, so a node
//! holding the record cannot try guesses against it — which is why the
//! record is not sealed with the code: a seal would be exactly that test.

use std::time::Duration;

use iroh::EndpointAddr;
use n0_mainline::{Dht, MutableItem, SigningKey};
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use tessera_relay::tls::Pin;

use crate::seal::CollectionKey;
use crate::ShareError;

/// Words in a code.
pub const WORDS: usize = 4;
/// Of them, the ones that say where in the DHT to look.
const WHERE: usize = 2;
/// Tries a code allows before the inviting hub forgets it.
pub const TRIES: u8 = 3;
/// What every key and record here is made for, so none can stand in for
/// another protocol's.
const CONTEXT: &str = "tessera pairing code v1";
/// The most a DHT record may hold.
const RECORD_MAX: usize = 1000;
/// How long to look in the DHT before saying nobody is there.
const LOOK_FOR: Duration = Duration::from_secs(30);

fn list() -> &'static [&'static str; 2048] {
    bip39::Language::English.word_list()
}

/// A pairing code.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Code(Vec<&'static str>);

impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.join("-"))
    }
}

impl Code {
    /// A new code, at random.
    pub fn generate() -> Result<Code, ShareError> {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).map_err(|e| ShareError::Invalid(e.to_string()))?;
        let mut n = u64::from_le_bytes(bytes);
        let mut words = Vec::with_capacity(WORDS);
        for _ in 0..WORDS {
            words.push(list()[(n & 0x7ff) as usize]);
            n >>= 11;
        }
        Ok(Code(words))
    }

    /// The code in `text`, as someone typed what they heard: words split by
    /// spaces, dashes or anything else, any case, each word whole or its
    /// first four letters or more, as long as only one word starts so.
    pub fn parse(text: &str) -> Option<Code> {
        let words: Vec<&'static str> = text
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|w| !w.is_empty())
            .map(|w| {
                let w = w.to_ascii_lowercase();
                if let Some(i) = bip39::Language::English.find_word(&w) {
                    return Some(list()[i as usize]);
                }
                if w.len() < 4 {
                    return None;
                }
                match bip39::Language::English.words_by_prefix(&w) {
                    [one] => Some(*one),
                    _ => None,
                }
            })
            .collect::<Option<_>>()?;
        (words.len() == WORDS).then_some(Code(words))
    }

    /// The words that say where to look.
    pub fn place(&self) -> String {
        self.0[..WHERE].join("-")
    }

    /// The key the DHT record is kept under: anyone told the first two words
    /// can make it.
    fn signing_key(&self) -> SigningKey {
        SigningKey::from_bytes(&blake3::derive_key(CONTEXT, self.place().as_bytes()))
    }

    /// Start SPAKE2 with the four words: the state to finish with, and what
    /// to send the other side.
    pub fn start(&self) -> (Spake2<Ed25519Group>, Vec<u8>) {
        Spake2::<Ed25519Group>::start_symmetric(
            &Password::new(self.to_string()),
            &Identity::new(CONTEXT.as_bytes()),
        )
    }
}

/// Seal the invite under the key SPAKE2 agreed on.
pub fn seal_invite(key: &[u8], invite: &str) -> Result<Vec<u8>, ShareError> {
    CollectionKey::from_bytes(blake3::derive_key(CONTEXT, key)).seal(b"invite", invite.as_bytes())
}

/// Open what [`seal_invite`] made — only with the same key, which only the
/// same words give.
pub fn open_invite(key: &[u8], sealed: &[u8]) -> Result<String, ShareError> {
    let bytes =
        CollectionKey::from_bytes(blake3::derive_key(CONTEXT, key)).open(b"invite", sealed)?;
    String::from_utf8(bytes).map_err(|e| ShareError::Invalid(e.to_string()))
}

/// What a code's DHT record says: where the hub is, and the certificate of
/// the relay it is reached through, when that relay has one of its own.
///
/// Anyone told the first two words can write one, so nothing in it is taken
/// on trust beyond the one exchange the words then guard.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Whereabouts {
    /// Where the hub is: its key, and its relay — or, with none, its IP
    /// addresses.
    #[serde(flatten)]
    pub addr: EndpointAddr,
    /// The certificate its relay serves (see `tessera_relay::tls`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_tls: Option<Pin>,
}

/// The DHT, for leaving and finding where a code's hub is.
#[derive(Debug, Clone)]
pub struct Rendezvous {
    dht: Dht,
}

impl Rendezvous {
    /// Join the DHT through `bootstrap`, or through its usual nodes.
    pub fn join(bootstrap: Option<&[String]>) -> Result<Self, ShareError> {
        let mut builder = Dht::builder();
        if let Some(nodes) = bootstrap {
            builder.bootstrap(nodes);
        }
        Ok(Rendezvous {
            dht: builder.build()?,
        })
    }

    /// Leave where `addr` is, and the certificate `relay_tls` of its relay,
    /// under `code`'s first two words: the record's sequence number, for
    /// [`Rendezvous::forget`].
    pub async fn leave(
        &self,
        code: &Code,
        addr: &EndpointAddr,
        relay_tls: Option<&Pin>,
    ) -> Result<i64, ShareError> {
        let value = record(addr, relay_tls)?;
        let seq = now_seq();
        let item = MutableItem::new(&code.signing_key(), &value, seq, Some(CONTEXT.as_bytes()));
        self.dht.put_mutable(item, None).await.map_err(|e| {
            ShareError::Transport(format!("could not leave the code in the DHT: {e}"))
        })?;
        Ok(seq)
    }

    /// Write over what [`Rendezvous::leave`] left as `seq` with nothing — and
    /// only that: a record someone else left since under the same two words
    /// is theirs, and stays.
    pub async fn forget(&self, code: &Code, seq: i64) -> Result<(), ShareError> {
        let item = MutableItem::new(
            &code.signing_key(),
            NOTHING,
            now_seq().max(seq + 1),
            Some(CONTEXT.as_bytes()),
        );
        self.dht.put_mutable(item, Some(seq)).await.map_err(|e| {
            ShareError::Transport(format!("could not take the code out of the DHT: {e}"))
        })?;
        Ok(())
    }

    /// Where the hub that gave `code` is, if one left word in time.
    pub async fn find(&self, code: &Code) -> Result<Option<Whereabouts>, ShareError> {
        let key = code.signing_key().verifying_key().to_bytes();
        let found = tokio::time::timeout(
            LOOK_FOR,
            self.dht
                .get_mutable_most_recent(&key, Some(CONTEXT.as_bytes())),
        )
        .await
        .map_err(|_| ShareError::Transport("the DHT did not answer in time".into()))?
        .map_err(|e| ShareError::Transport(e.to_string()))?;
        Ok(found.and_then(|item| serde_json::from_slice(item.value()).ok()))
    }
}

/// What a record is written over with: no hub at all.
const NOTHING: &[u8] = b"null";

/// A sequence number newer than any record left under the same words before.
fn now_seq() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_micros() as i64)
}

/// What the record says: the hub's relays and their certificate when it has
/// any — they reach it from anywhere, and say nothing of where it is — and
/// only without one its IP addresses, as many as fit.
fn record(addr: &EndpointAddr, relay_tls: Option<&Pin>) -> Result<Vec<u8>, ShareError> {
    let relays: Vec<_> = addr
        .addrs
        .iter()
        .filter(|a| matches!(a, iroh::TransportAddr::Relay(_)))
        .cloned()
        .collect();
    let (given, relay_tls) = if relays.is_empty() {
        (addr.addrs.iter().cloned().collect(), None)
    } else {
        (relays, relay_tls.cloned())
    };
    for n in (0..=given.len()).rev() {
        let fitted = Whereabouts {
            addr: EndpointAddr::from_parts(addr.id, given[..n].iter().cloned()),
            relay_tls: relay_tls.clone(),
        };
        let bytes = serde_json::to_vec(&fitted).map_err(|e| ShareError::Invalid(e.to_string()))?;
        if bytes.len() <= RECORD_MAX {
            return Ok(bytes);
        }
    }
    Err(ShareError::Invalid(
        "an address too long for the DHT".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_read_back_as_people_type_them() {
        let code = Code::generate().unwrap();
        let text = code.to_string();
        assert_eq!(text.split('-').count(), WORDS);
        assert_eq!(Code::parse(&text), Some(code.clone()));
        assert_eq!(
            Code::parse(&text.replace('-', " ").to_uppercase()),
            Some(code.clone())
        );
        // Four letters each are enough.
        let short: Vec<String> = text
            .split('-')
            .map(|w| w[..w.len().min(4)].to_string())
            .collect();
        assert_eq!(Code::parse(&short.join(", ")), Some(code));
        assert_eq!(Code::parse("abandon ability able"), None, "three words");
        assert_eq!(
            Code::parse("abandon ability able qwertyuiop"),
            None,
            "not a word"
        );
        assert_eq!(
            Code::parse("aban abil able abou"),
            Code::parse("abandon ability able about")
        );
    }

    fn addr(with_relay: bool) -> EndpointAddr {
        let mut addrs = vec![
            iroh::TransportAddr::Ip("192.168.1.186:57229".parse().unwrap()),
            iroh::TransportAddr::Ip("203.0.113.7:57229".parse().unwrap()),
        ];
        if with_relay {
            addrs.push(iroh::TransportAddr::Relay(
                "https://relay.example:4443".parse().unwrap(),
            ));
        }
        EndpointAddr::from_parts(iroh::SecretKey::generate().public(), addrs)
    }

    #[test]
    fn a_hub_with_a_relay_leaves_no_ip_address() {
        let pin = Pin {
            host: "relay.example".into(),
            tls: "ab".repeat(32),
        };
        let with = addr(true);
        let left: Whereabouts =
            serde_json::from_slice(&record(&with, Some(&pin)).unwrap()).unwrap();
        assert_eq!(left.addr.id, with.id);
        assert_eq!(left.addr.ip_addrs().count(), 0, "{left:?}");
        assert_eq!(left.addr.relay_urls().count(), 1);
        assert_eq!(left.relay_tls, Some(pin.clone()));

        // With nothing else to give, a hub leaves its IP addresses — and no
        // certificate, with no relay to vouch for.
        let without = addr(false);
        let left: Whereabouts =
            serde_json::from_slice(&record(&without, Some(&pin)).unwrap()).unwrap();
        assert_eq!(left.addr, without);
        assert_eq!(left.relay_tls, None);

        // A bare address, as an older hub leaves, still reads.
        let old: Whereabouts = serde_json::from_slice(&serde_json::to_vec(&with).unwrap()).unwrap();
        assert_eq!((old.addr, old.relay_tls), (with, None));
        // And what a spent code leaves is no hub.
        assert!(serde_json::from_slice::<Whereabouts>(NOTHING).is_err());
    }

    #[test]
    fn only_the_same_words_open_the_invite() {
        let code = Code::generate().unwrap();
        let (mine, to_them) = code.start();
        let (theirs, to_me) = code.start();
        let a = mine.finish(&to_me).unwrap();
        let b = theirs.finish(&to_them).unwrap();
        let sealed = seal_invite(&a, "the invite").unwrap();
        assert_eq!(open_invite(&b, &sealed).unwrap(), "the invite");

        let other = if code.to_string().ends_with("zoo-zoo") {
            "abandon-abandon"
        } else {
            "zoo-zoo"
        };
        let wrong = Code::parse(&format!("{}-{other}", code.place())).unwrap();
        let (mine, to_them) = code.start();
        let (guess, to_me) = wrong.start();
        let a = mine.finish(&to_me).unwrap();
        let b = guess.finish(&to_them).unwrap();
        assert!(open_invite(&b, &seal_invite(&a, "the invite").unwrap()).is_err());
    }
}
