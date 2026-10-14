-- v24 — a vault is shared by a share whose scope names it (spec §9.2,
-- `docs/vaults.md`), decided by the same policy as every other share.
--
-- `vault_share` recorded a peer by whatever words the owner typed, before
-- there were peers to name; nothing ever carried it. Its rows are not
-- turned into shares: a name typed in a box is not a grant, and making one
-- out of it would widen what leaves the hub without the owner deciding to.
DROP TABLE vault_share;
