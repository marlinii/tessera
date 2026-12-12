//! The phone's side: pair with the library, ask what it lacks, send it.
//!
//! [`PhoneLink`] is an iroh endpoint under the phone's own key, dialling the
//! library's hub by its key — the same lookups a hub uses for its peers, so
//! it finds the library at home directly and away through the owner's relay
//! (the DHT names the relay, never the library's address; without a relay a
//! phone away from home waits). It keeps one connection open while it
//! works, and dials again when that drops. It only dials, and is never
//! dialled, so it leaves no word of itself in the DHT or on the local
//! network.

use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

use iroh::endpoint::Connection;
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tessera_core::ContentHash;
use tessera_relay::tls::{Pin, Pins};

use crate::invite::{hex, PhoneInvite};
use crate::wire::{answer, Request};
use crate::{Network, SyncError, ALPN, CHUNK, MAX_ASK};

/// How long to wait for the library to answer a dial.
pub const DIAL_TIMEOUT: Duration = Duration::from_secs(10);

/// How long to wait for one answer — a chunk on a slow uplink included.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

/// The library a phone is paired with: what it keeps to find it again.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct HubLink {
    /// The hub's key, hex.
    pub id: String,
    /// What the library calls itself.
    pub name: String,
    /// Where it was last known to be: a hint, the key is what is dialled.
    pub addr: EndpointAddr,
    /// The certificate of the relay it is reachable through, from the
    /// invite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_tls: Option<Pin>,
}

/// What the library said about one photo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Have {
    /// It has it.
    Yes,
    /// It does not.
    No,
    /// It has this many bytes of it, from a send that was cut off.
    From(u64),
}

/// A phone on the network.
pub struct PhoneLink {
    endpoint: Endpoint,
    pins: Pins,
    connection: tokio::sync::Mutex<Option<(EndpointId, Connection)>>,
}

impl std::fmt::Debug for PhoneLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhoneLink")
            .field("id", &self.endpoint.id())
            .finish_non_exhaustive()
    }
}

impl PhoneLink {
    /// Join `network` as `key`.
    pub async fn start(key: SecretKey, network: Network) -> Result<Self, SyncError> {
        let pins = Pins::default();
        let endpoint = tessera_relay::bind_dialler(key, network, &pins).await?;
        Ok(PhoneLink {
            endpoint,
            pins,
            connection: tokio::sync::Mutex::new(None),
        })
    }

    /// This phone's key, hex.
    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// Pair with the library whose invite this is, as a phone called `name`.
    pub async fn pair(&self, invite: &str, name: &str, model: &str) -> Result<HubLink, SyncError> {
        let invite = PhoneInvite::decode(invite)?;
        let hub = HubLink {
            id: invite.addr.id.to_string(),
            name: invite.name.clone(),
            addr: invite.addr.clone(),
            relay_tls: invite.relay_tls.clone(),
        };
        self.know(&hub);
        let said = self
            .ask(
                &hub,
                &Request::Pair {
                    secret: hex(&invite.secret),
                    name: name.to_string(),
                    model: model.to_string(),
                },
                Vec::new(),
            )
            .await?;
        Ok(HubLink {
            name: said["hub"].as_str().unwrap_or(&invite.name).to_string(),
            ..hub
        })
    }

    /// Know `hub` again — after the app restarts: the relay its invite
    /// vouched for is trusted for it.
    pub fn know(&self, hub: &HubLink) {
        if let Some(pin) = &hub.relay_tls {
            pin.vouch_for(&hub.addr, &self.pins);
        }
    }

    /// Say hello as `name`: the library's name back, or why not — most
    /// usefully, [`crate::NOT_PAIRED`] when the owner unpaired this phone.
    pub async fn hello(&self, hub: &HubLink, name: &str, model: &str) -> Result<String, SyncError> {
        let said = self
            .ask(
                hub,
                &Request::Hello {
                    name: name.to_string(),
                    model: model.to_string(),
                },
                Vec::new(),
            )
            .await?;
        Ok(said["hub"].as_str().unwrap_or(&hub.name).to_string())
    }

    /// Which of `hashes` the library has.
    pub async fn have(
        &self,
        hub: &HubLink,
        hashes: &[ContentHash],
    ) -> Result<Vec<Have>, SyncError> {
        let mut out = Vec::with_capacity(hashes.len());
        for batch in hashes.chunks(MAX_ASK) {
            let said = self
                .ask(
                    hub,
                    &Request::Have {
                        hashes: batch.iter().map(ContentHash::to_hex).collect(),
                    },
                    Vec::new(),
                )
                .await?;
            let have = said["have"]
                .as_array()
                .filter(|h| h.len() == batch.len())
                .ok_or_else(|| SyncError::Invalid("the library's answer does not match".into()))?;
            for (hash, had) in batch.iter().zip(have) {
                out.push(if had.as_bool() == Some(true) {
                    Have::Yes
                } else {
                    match said["partial"][hash.to_hex()].as_u64() {
                        Some(n) if n > 0 => Have::From(n),
                        _ => Have::No,
                    }
                });
            }
        }
        Ok(out)
    }

    /// Send the photo in `file` — `size` bytes whose hash is `hash`, called
    /// `name` on the phone — from byte `from`, calling `progress` with how
    /// much the library has after each chunk. The library's id for it, or
    /// `None` when it had it already.
    #[allow(clippy::too_many_arguments)]
    pub async fn put<F: Read + Seek>(
        &self,
        hub: &HubLink,
        hash: &ContentHash,
        size: u64,
        name: &str,
        file: &mut F,
        from: u64,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<Option<i64>, SyncError> {
        let mut offset = from.min(size);
        let mut stuck = 0;
        loop {
            file.seek(SeekFrom::Start(offset))?;
            let want = CHUNK.min(size - offset) as usize;
            let mut chunk = vec![0u8; want];
            let mut got = 0;
            while got < want {
                match file.read(&mut chunk[got..])? {
                    0 => break,
                    n => got += n,
                }
            }
            if got < want {
                return Err(SyncError::Invalid(
                    "the photo changed on the phone while it was being sent".into(),
                ));
            }
            let said = self
                .ask(
                    hub,
                    &Request::Put {
                        hash: hash.to_hex(),
                        size,
                        offset,
                        name: name.to_string(),
                    },
                    chunk,
                )
                .await?;
            if let Some(photo) = said.get("photo") {
                progress(size);
                return Ok(photo.as_i64());
            }
            let next = said["next"]
                .as_u64()
                .filter(|n| *n <= size)
                .ok_or_else(|| {
                    SyncError::Invalid("the library's answer does not say where to go on".into())
                })?;
            // The library says where to go on from; one that never moves on
            // is a fault, not a reason to send for ever.
            stuck = if next > offset { 0 } else { stuck + 1 };
            if stuck > 3 {
                return Err(SyncError::Invalid(
                    "the library will not take this photo".into(),
                ));
            }
            offset = next;
            progress(offset);
        }
    }

    /// Hang up, and leave the network.
    pub async fn close(&self) {
        if let Some((_, c)) = self.connection.lock().await.take() {
            c.close(0u32.into(), b"bye");
        }
        self.endpoint.close().await;
    }

    async fn connect(&self, hub: &HubLink) -> Result<Connection, SyncError> {
        let mut held = self.connection.lock().await;
        if let Some((id, c)) = held.as_ref() {
            if id.to_string() == hub.id && c.close_reason().is_none() {
                return Ok(c.clone());
            }
        }
        let addr = hub.addr.clone();
        let id = addr.id;
        let c = tokio::time::timeout(DIAL_TIMEOUT, self.endpoint.connect(addr, ALPN))
            .await
            .map_err(|_| SyncError::Transport(format!("{} did not answer", hub.name)))?
            .map_err(SyncError::transport)?;
        *held = Some((id, c.clone()));
        Ok(c)
    }

    async fn ask(
        &self,
        hub: &HubLink,
        request: &Request,
        body: Vec<u8>,
    ) -> Result<Value, SyncError> {
        let header =
            serde_json::to_value(request).map_err(|e| SyncError::Invalid(e.to_string()))?;
        let mut last = None;
        // Once on the connection held, and once more on a fresh one if that
        // had gone quiet underneath.
        for _ in 0..2 {
            let c = self.connect(hub).await?;
            let asked = tokio::time::timeout(ANSWER_TIMEOUT, async {
                let (mut send, mut recv) = c.open_bi().await.map_err(SyncError::transport)?;
                tessera_relay::frame::write(&mut send, &header, &body).await?;
                let (said, _) = tessera_relay::frame::read(&mut recv, 0).await?;
                Ok::<_, SyncError>(said)
            })
            .await
            .unwrap_or_else(|_| Err(SyncError::Transport("the library stopped answering".into())));
            match asked {
                Ok(said) => return answer(said),
                Err(SyncError::Transport(e)) => {
                    self.connection.lock().await.take();
                    last = Some(SyncError::Transport(e));
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| SyncError::Transport("no answer".into())))
    }
}
