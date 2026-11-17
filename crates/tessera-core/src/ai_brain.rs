//! AI brains: what the owner adds to give the library a capability.
//!
//! Tessera ships with no AI model and never fetches one by itself. Reading
//! text, naming what is in a photo, describing it, finding faces, search by
//! meaning, painted Studio styles — each is off until the owner adds a
//! **brain** for it. A brain is one of two things, the owner's choice per
//! capability:
//!
//! - **A local model** — one Tessera knows how to run, on this computer.
//!   The owner points Tessera at files they have, or asks for it to be
//!   fetched from its publisher. Photos never leave the machine.
//! - **A service** — a model server the owner connects: one running on
//!   this computer (llama.cpp, LM Studio, Ollama), or one on the internet
//!   (OpenAI, Anthropic, any OpenAI-compatible host) with the owner's own
//!   key.
//!
//! A service may be anywhere, and an address on this computer is no proof
//! that the photos stay here — Ollama's cloud models answer on
//! `localhost` and run on Ollama's servers. So each service brain carries
//! where Tessera found it really runs ([`Locality`]), and a brain that
//! takes photos off this computer can only be given a capability after the
//! owner has read and accepted [`CLOUD_WARNING`] for it. Sensitive photos
//! and vaults are separate choices inside that warning, off unless ticked.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::{PhotoId, Timestamp};

/// Something the library can do once a brain does it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Search by meaning ("a dog on a beach").
    Search,
    /// Reading the text in a photo.
    Text,
    /// Naming what is in a photo, as tags.
    Tags,
    /// A sentence or two saying what a photo shows.
    Descriptions,
    /// Finding faces and telling people apart (Design Law 7: local only).
    Faces,
    /// Studio's painted styles (spec §11).
    Painting,
}

impl Capability {
    /// Every capability, in the order the owner is shown them.
    pub const ALL: [Capability; 6] = [
        Capability::Descriptions,
        Capability::Text,
        Capability::Tags,
        Capability::Search,
        Capability::Faces,
        Capability::Painting,
    ];

    /// The stable string it is stored under.
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Search => "search",
            Capability::Text => "text",
            Capability::Tags => "tags",
            Capability::Descriptions => "descriptions",
            Capability::Faces => "faces",
            Capability::Painting => "painting",
        }
    }

    /// Parse the stored string.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "search" => Capability::Search,
            "text" => Capability::Text,
            "tags" => Capability::Tags,
            "descriptions" => Capability::Descriptions,
            "faces" => Capability::Faces,
            "painting" => Capability::Painting,
            other => return Err(Error::InvalidData(format!("no capability called {other}"))),
        })
    }

    /// Whether a service can do this. Faces need templates — no service
    /// API gives them, and faces would not leave this computer if one did
    /// (Design Law 7). Painting by service is not built. Search by a
    /// service is over each photo's words, not its picture, and needs an
    /// embedding model ([`Capability::by_api`]).
    pub fn by_service(self) -> bool {
        matches!(
            self,
            Capability::Text | Capability::Tags | Capability::Descriptions | Capability::Search
        )
    }

    /// Whether a service speaking `api` can do this. Looking at a picture
    /// is something every dialect does; embeddings for search are offered
    /// only by OpenAI-compatible services.
    pub fn by_api(self, api: ServiceApi) -> bool {
        match self {
            Capability::Search => api == ServiceApi::Openai,
            other => other.by_service(),
        }
    }
}

/// The two ways of talking to a service.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceApi {
    /// `POST …/chat/completions` — OpenAI, and what llama.cpp, LM Studio,
    /// Ollama and most other servers speak.
    Openai,
    /// Anthropic's `POST /v1/messages`.
    Anthropic,
    /// A provider's own app on this computer, which the owner signed in to
    /// with a subscription — Tessera runs it and never sees the sign-in.
    App,
}

impl ServiceApi {
    /// The stored string.
    pub fn as_str(self) -> &'static str {
        match self {
            ServiceApi::Openai => "openai",
            ServiceApi::Anthropic => "anthropic",
            ServiceApi::App => "app",
        }
    }

    /// Parse the stored string.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "openai" => Ok(ServiceApi::Openai),
            "anthropic" => Ok(ServiceApi::Anthropic),
            "app" => Ok(ServiceApi::App),
            other => Err(Error::InvalidData(format!("no service API called {other}"))),
        }
    }
}

/// Where a brain really runs — what photos given to it reach.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locality {
    /// On this computer: a local model, or a server on this computer that
    /// Tessera found no sign of forwarding elsewhere.
    ThisComputer,
    /// Another computer on the owner's own network.
    ThisNetwork,
    /// Someone's servers on the internet.
    Internet,
}

impl Locality {
    /// The stored string.
    pub fn as_str(self) -> &'static str {
        match self {
            Locality::ThisComputer => "this_computer",
            Locality::ThisNetwork => "this_network",
            Locality::Internet => "internet",
        }
    }

    /// Parse the stored string.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "this_computer" => Ok(Locality::ThisComputer),
            "this_network" => Ok(Locality::ThisNetwork),
            "internet" => Ok(Locality::Internet),
            other => Err(Error::InvalidData(format!("no locality called {other}"))),
        }
    }

    /// Whether photos given to a brain here leave this computer — and so
    /// whether the owner must accept the warning first.
    pub fn leaves(self) -> bool {
        self != Locality::ThisComputer
    }
}

/// A brain the owner added.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct AiBrain {
    /// Row identity.
    pub id: i64,
    /// What the owner calls it.
    pub name: String,
    /// `Some` for a local model: which one (`"clip"`, `"ocrs"`, …).
    pub family: Option<String>,
    /// `Some` for a service: how to talk to it.
    pub api: Option<ServiceApi>,
    /// A service's address.
    pub endpoint: Option<String>,
    /// A service's model name.
    pub model: Option<String>,
    /// Where its API key is kept in the system keychain, when it has one.
    /// Never the key itself.
    #[serde(skip)]
    pub key_id: Option<String>,
    /// Where it really runs.
    pub locality: Locality,
    /// Where photos given to it go, in words: a host name, or "this
    /// computer".
    pub destination: String,
    /// When it was added.
    pub created_at: Timestamp,
}

impl AiBrain {
    /// Whether this is a local model rather than a service.
    pub fn is_local(&self) -> bool {
        self.family.is_some()
    }
}

/// A brain to add.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct NewAiBrain {
    /// What the owner calls it.
    pub name: String,
    /// A local model's family.
    pub family: Option<String>,
    /// A service's API.
    pub api: Option<ServiceApi>,
    /// A service's address.
    pub endpoint: Option<String>,
    /// A service's model.
    pub model: Option<String>,
    /// Where its key is kept.
    pub key_id: Option<String>,
    /// Where it was found to run.
    pub locality: Option<Locality>,
    /// Where photos given to it go, in words.
    pub destination: String,
}

/// Which photos a capability's brain may be given.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Reach {
    /// Photos marked sensitive — and, because what is in them is only known
    /// after they have been read, screenshots and documents.
    pub sensitive: bool,
    /// Photos in vaults, while their vault is open.
    pub vaulted: bool,
}

impl Reach {
    /// Every photo: what a brain on this computer is given.
    pub const ALL: Reach = Reach {
        sensitive: true,
        vaulted: true,
    };

    /// Ordinary photos only: what a brain off this computer is given unless
    /// the owner ticked more.
    pub const ORDINARY: Reach = Reach {
        sensitive: false,
        vaulted: false,
    };
}

/// A capability given to a brain.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Assignment {
    /// What it does.
    pub capability: Capability,
    /// Which brain does it.
    pub brain: i64,
    /// Which photos it may be given.
    pub reach: Reach,
    /// When the owner accepted the warning, for a brain off this computer.
    pub warned_at: Option<Timestamp>,
    /// The version of the warning they accepted ([`warning_version`]).
    pub warning_version: Option<String>,
    /// When it was assigned.
    pub assigned_at: Timestamp,
}

/// How many photos went where, for what.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct SendTally {
    /// The brain, by the name it had when it was sent.
    pub brain: String,
    /// Where they went.
    pub destination: String,
    /// For what.
    pub capability: Capability,
    /// How many photos.
    pub photos: u64,
    /// The last time one went.
    pub last: Timestamp,
}

/// One time a photo was sent off this computer.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Sent {
    /// The brain, by the name it had then.
    pub brain: String,
    /// Where it went.
    pub destination: String,
    /// For what.
    pub capability: Capability,
    /// When.
    pub at: Timestamp,
}

/// Where brains, what they do, and what was sent are kept.
pub trait AiBrainStore {
    /// Keep a new brain; its id.
    fn add_brain(&self, brain: &NewAiBrain) -> Result<i64>;

    /// Every brain, oldest first.
    fn list_brains(&self) -> Result<Vec<AiBrain>>;

    /// One brain.
    fn get_brain(&self, id: i64) -> Result<Option<AiBrain>>;

    /// Forget a brain, and every capability it had. `false` if there was
    /// no such brain. What it already sent stays in the record.
    fn remove_brain(&self, id: i64) -> Result<bool>;

    /// Give a capability to a brain, replacing whichever had it.
    fn assign(&self, assignment: &Assignment) -> Result<()>;

    /// Take a capability back from whichever brain had it.
    fn unassign(&self, capability: Capability) -> Result<bool>;

    /// Every capability that has a brain.
    fn assignments(&self) -> Result<Vec<Assignment>>;

    /// Record that `photos` were sent to `brain` for `capability`.
    fn record_sends(
        &self,
        brain: &AiBrain,
        capability: Capability,
        photos: &[PhotoId],
    ) -> Result<()>;

    /// What was sent where, grouped.
    fn send_tallies(&self) -> Result<Vec<SendTally>>;

    /// Every time one photo was sent off this computer, newest first.
    fn sends_of(&self, photo: PhotoId) -> Result<Vec<Sent>>;
}

/// What the owner reads and accepts before a brain off this computer is
/// given photos. `{destination}` is filled in when shown. Its version is
/// its hash ([`warning_version`]): change a word and every acceptance of
/// the old words no longer counts.
pub const CLOUD_WARNING: &str = "\
Your photos will leave this computer.

Every photo this brain works on is sent, as a picture, to {destination}. \
Tessera sends the picture only: no file name, no location, no date, no \
camera details. But what is in the picture is in the picture — faces, \
house numbers, number plates, addresses or coordinates stamped on it, \
screens, papers on a desk.

Once a photo is sent, it is out of Tessera's hands and out of yours. What \
is kept, for how long, who can look at it, whether it is used to train \
models, and which country's law applies are decided by whoever runs \
{destination}, under their terms — not by Tessera. Read those terms. \
Tessera cannot take a photo back.

It is not one photo. The brain works through your whole library, and \
every photo you add from now on, until you take the capability away.

For search by meaning, it is not the picture that is sent but what your \
library knows of it, in words: its description, the text read in it, its \
tags, and where and when it was taken.

Photos marked sensitive, screenshots, documents and photos in your vaults \
are not sent unless you tick them below. Screenshots and documents count \
as sensitive here because what they say is only known after they are read.

Every photo sent is recorded, with where it went and when.";

/// The warning's version: the hash of its words.
pub fn warning_version() -> String {
    blake3::hash(CLOUD_WARNING.as_bytes()).to_hex()[..16].to_string()
}

/// The warning as shown for one destination.
pub fn warning_for(destination: &str) -> String {
    CLOUD_WARNING.replace("{destination}", destination)
}
