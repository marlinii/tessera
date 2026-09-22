//! Vaults: the parts of the library the owner has put away (spec §9.1).
//!
//! A vault is a container, not a flag. The owner makes them, names them,
//! locks them, and decides who else ever sees one. A photo is in at most one.
//!
//! **The lock is the only thing that decides visibility.** A locked vault's
//! photos are not in the timeline, not in what search answers, not in any
//! count, not in the brain, and not reachable by any agent — the same
//! absence, everywhere, so that nothing anywhere says "something is missing
//! here". Unlocked, they are ordinary photos again, and everything the
//! library knows about them is the owner's to see.
//!
//! This is Design Law 6 as revised. The original read "vaulted content is
//! excluded from everything, period, regardless of any grant". That made the
//! vault a dead end: a thing could be hidden but never deliberately shown to
//! anyone. A vault can now be shared, and the exclusion becomes exact rather
//! than absolute — invisible to everyone except the people the owner named.
//!
//! What has not changed is what the absence looks like from outside. A peer a
//! vault is not shared with is not told that it is empty, or refused, or that
//! it exists at all (spec line 325): not in search, not in counts, not in any
//! rollup their queries touch.

use serde::{Deserialize, Serialize};

use crate::model::{PhotoId, Timestamp, VaultId};
use crate::Result;

/// A vault as stored.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Vault {
    /// Row identity.
    pub id: VaultId,
    /// What the owner calls it.
    pub name: String,
    /// When it was made.
    pub created_at: Timestamp,
    /// Whether it re-seals itself when the daemon restarts.
    ///
    /// The owner's choice per vault, because "I left it open on purpose" and
    /// "I forgot to close it" are the same state to everyone but them.
    pub relock_on_restart: bool,
    /// Whether it is open right now.
    pub unlocked: bool,
}

/// What becomes of the photos in a vault that is being deleted.
///
/// There is no default. Deleting a container the owner filled deliberately is
/// not a question the library gets to answer for them — one reading puts
/// private photos back in the timeline and another drops them out of the
/// library, and both are reasonable readings of the same button.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "contents")]
pub enum VaultContents {
    /// Back into the library, visible like any other photo.
    Release,
    /// Into another vault, so they are never briefly in the open.
    MoveTo {
        /// The vault to move them to.
        vault: VaultId,
    },
    /// Out of the library altogether.
    ///
    /// The rows go; the files on disk are not touched. Tessera does not
    /// delete the owner's originals, here or anywhere — forgetting a photo
    /// and destroying it are different acts, and only one of them is ours.
    Forget,
}

/// A peer a vault has been shared with.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct VaultShare {
    /// The vault.
    pub vault: VaultId,
    /// Who it is shared with. A peer identity; `tessera-share` (Phase 4)
    /// gives these meaning on the wire.
    pub peer: String,
    /// When the owner shared it.
    pub shared_at: Timestamp,
}

/// Making, opening, filling and sharing vaults.
pub trait VaultStore: crate::store::PhotoStore {
    /// Make a vault. Names are unique; the same name twice is an error.
    fn create_vault(&self, name: &str) -> Result<VaultId>;

    /// Every vault, oldest first.
    fn list_vaults(&self) -> Result<Vec<Vault>>;

    /// One vault by id.
    fn get_vault(&self, id: VaultId) -> Result<Option<Vault>>;

    /// Rename a vault. `false` if there is no such vault.
    fn rename_vault(&self, id: VaultId, name: &str) -> Result<bool>;

    /// Set whether a vault re-seals itself on restart.
    fn set_relock_on_restart(&self, id: VaultId, relock: bool) -> Result<bool>;

    /// Delete a vault, having been told what becomes of its photos.
    ///
    /// Returns how many photos were affected.
    fn delete_vault(&self, id: VaultId, contents: VaultContents) -> Result<u64>;

    /// Put a photo in a vault, or (with `None`) take it out of whatever vault
    /// it is in.
    fn put_in_vault(&self, photo: PhotoId, vault: Option<VaultId>) -> Result<()>;

    /// The photos in a vault, newest capture first.
    fn vault_photos(&self, id: VaultId) -> Result<Vec<PhotoId>>;

    /// How many photos a vault holds.
    fn vault_photo_count(&self, id: VaultId) -> Result<u64>;

    /// Open a vault for this session.
    fn unlock_vault(&self, id: VaultId) -> Result<bool>;

    /// Seal a vault.
    fn lock_vault(&self, id: VaultId) -> Result<bool>;

    /// Seal every vault — what a restart does, and what the owner gets one
    /// button for.
    fn lock_all_vaults(&self) -> Result<()>;

    /// The vaults that are open right now.
    fn unlocked_vaults(&self) -> Result<Vec<VaultId>>;

    /// Share a vault with a peer. Recording the owner's intent; the transport
    /// is Phase 4 (`tessera-share`).
    fn share_vault(&self, id: VaultId, peer: &str) -> Result<()>;

    /// Stop sharing a vault with a peer. `false` if it was not shared.
    fn unshare_vault(&self, id: VaultId, peer: &str) -> Result<bool>;

    /// Who a vault is shared with.
    fn vault_shares(&self, id: VaultId) -> Result<Vec<VaultShare>>;

    /// Whether the owner can see this photo right now.
    ///
    /// The one question every view has to ask, so that it is asked the same
    /// way everywhere. A photo in no vault is always visible; a photo in a
    /// vault is visible exactly while that vault is open.
    fn can_see(&self, photo: &crate::model::Photo) -> Result<bool> {
        match photo.vault {
            None => Ok(true),
            Some(v) => Ok(self.unlocked_vaults()?.contains(&v)),
        }
    }

    /// The photo, if it is not sealed away right now.
    ///
    /// What every read path that answers the owner or an agent should call.
    /// [`crate::store::PhotoStore::get_photo`] does not filter, because the
    /// passes have to be able to enrich a photo the owner has put away —
    /// locking a vault hides a photo, it does not make the library stop
    /// understanding it.
    fn get_visible_photo(&self, id: PhotoId) -> Result<Option<crate::model::Photo>> {
        let Some(photo) = self.get_photo(id)? else {
            return Ok(None);
        };
        Ok(self.can_see(&photo)?.then_some(photo))
    }
}
