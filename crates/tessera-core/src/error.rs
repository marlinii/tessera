//! The crate-wide error taxonomy.

use std::result::Result as StdResult;

/// Every fallible Tessera operation returns this error type. Storage backends map
/// their own errors into [`Error::Storage`], which keeps this crate free of any
/// particular backend dependency (Design Law 11).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A requested entity does not exist.
    #[error("{entity} not found: {id}")]
    NotFound {
        /// The kind of entity (e.g. `"photo"`, `"album"`).
        entity: &'static str,
        /// A human-readable identifier for the missing entity.
        id: String,
    },

    /// A value failed validation or could not be parsed.
    #[error("invalid data: {0}")]
    InvalidData(String),

    /// The configuration is inconsistent or unusable.
    #[error("configuration error: {0}")]
    Config(String),

    /// An error surfaced by the storage backend.
    #[error("storage backend error: {0}")]
    Storage(#[source] Box<dyn std::error::Error + Send + Sync + 'static>),

    /// An underlying I/O failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// A JSON (de)serialization failure.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

impl Error {
    /// Wrap an arbitrary backend error as [`Error::Storage`].
    pub fn storage<E>(err: E) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Error::Storage(Box::new(err))
    }

    /// Construct an [`Error::NotFound`].
    pub fn not_found(entity: &'static str, id: impl std::fmt::Display) -> Self {
        Error::NotFound {
            entity,
            id: id.to_string(),
        }
    }
}

/// Convenient result alias used throughout Tessera.
pub type Result<T> = StdResult<T, Error>;
