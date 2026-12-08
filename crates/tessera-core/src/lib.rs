//! # tessera-core
//!
//! Foundational, storage-agnostic layer of Tessera: domain types, configuration,
//! the error taxonomy, and the traits every storage backend implements.
//!
//! This crate has **zero AI dependencies** and, together with `tessera-store`,
//! forms the free/open (AGPL-3.0) standalone core — see the master spec §4.
#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod ai_brain;
pub mod appearance;
pub mod brain;
pub mod caption;
pub mod config;
pub mod decode;
pub mod edit;
pub mod error;
pub mod face;
pub mod hash;
pub mod insight;
pub mod job;
pub mod model;
pub mod ocr;
pub mod phone;
pub mod policy;
pub mod provider;
pub mod quality;
pub mod receipt;
pub mod rescue;
pub mod sealed;
pub mod share;
pub mod source;
pub mod store;
pub mod suggest;
pub mod tag;
pub mod vault;
pub mod vector;

pub use ai_brain::{
    warning_for, warning_version, AiBrain, AiBrainStore, Assignment, Capability, Locality,
    NewAiBrain, Reach, SendTally, Sent, ServiceApi, CLOUD_WARNING,
};
pub use appearance::{
    Appearance, AppearanceStore, ColorCount, Gem, KindCount, MediaKind, NewAppearance, Swatch,
};
pub use brain::{
    owner_only_correction, sensitivity_target, BrainStore, Correction, Entity, EntityId,
    EntityKind, EntityTally, Event, EventId, EventKind, Rollup, RollupScope,
};
pub use caption::{Caption, CaptionStore};
pub use config::Config;
pub use decode::{DecodeFailure, DecodeStore};
pub use edit::{Derivation, EditStore};
pub use error::{Error, Result};
pub use face::{
    consent_version, faces_on, faces_wait_for, may_share_people, region, responsibility_version,
    AnchoredPerson, CirclePerson, CircleTie, Circles, EarlierFaces, Face, FaceCluster, FaceConsent,
    FaceDestruction, FaceEmbedding, FaceId, FaceStore, FacesForgotten, FacesResponsibility, Merged,
    NamedPerson, NewFace, PeerAnchor, PersonForgotten, YearCount, BIOMETRIC_POLICY, CONSENT_TEXT,
    DEFAULT_RETENTION_YEARS, FACES_NOTICE, RESPONSIBILITY_TEXT,
};
pub use hash::{ContentHash, Phash};
pub use insight::{
    CountryCount, DeviceCount, GeoBin, InsightStore, MonthCount, PlaceCount, YouStats,
};
pub use job::{Job, JobId, JobState, JobStore};
pub use model::{
    Album, AlbumId, AlbumKind, Device, DeviceId, ExifEntry, Location, NewAlbum, NewPhoto, Photo,
    PhotoId, PhotoStatus, PlaceSource, SensitivityTier, Timestamp, VaultId,
};
pub use ocr::{NewOcrRegion, OcrRegion, OcrStore, PlaceReading, StoredPlaceReading};
pub use phone::{Phone, PhoneId, PhoneStore};
pub use policy::{vault_grant, AgentSummary, AuditEntry, Grant, PolicyStore, VAULT_GRANT_PREFIX};
pub use provider::{Pass, ProviderStore};
pub use quality::Quality;
pub use receipt::{Receipt, ReceiptStore, Unreceipted};
pub use rescue::{Rescuable, Rescue, RescueStore};
pub use share::{
    ContentLevel, MemoryLevel, NewShare, Peer, PeerAuditEntry, PeerId, PendingRemoval, RelayBlob,
    RelayCollection, RelayEpoch, RelayHolder, RelayManifest, RelayStore, Role, Scope, ScopePerson,
    Selection, Share, ShareId, ShareStore, Space, SpaceId,
};
pub use source::{SourceFolder, SourceStore};
pub use store::{AlbumStore, NearDuplicate, PhotoStore};
pub use suggest::{SuggestStore, Suggestion, SuggestionKind};
pub use tag::{NewTag, Tag, TagCount, TagSource, TagStore};
pub use vault::{Vault, VaultContents, VaultStore};
pub use vector::{VectorHit, VectorStore};
