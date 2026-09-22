import { useCallback, useEffect, useState, type FormEvent } from 'react';

import { api } from '../api';
import type { Vault, VaultContents } from '../types';

/**
 * What to do with a vault's photos when the vault goes.
 *
 * Deliberately a question with no pre-selected answer. "Delete this vault"
 * reads two opposite ways — put these back in the timeline, or drop them out
 * of the library — and a default would be the software deciding which one the
 * owner meant.
 */
function DeleteVault({
  vault,
  others,
  onCancel,
  onDone,
}: {
  vault: Vault;
  others: Vault[];
  onCancel: () => void;
  onDone: () => void;
}) {
  const [choice, setChoice] = useState<'release' | 'move_to' | 'forget' | null>(null);
  const [moveTo, setMoveTo] = useState<number | ''>(others[0]?.id ?? '');
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  const ready = choice === 'move_to' ? moveTo !== '' : choice !== null;

  const go = (): void => {
    if (!choice || !ready) return;
    const contents: VaultContents =
      choice === 'move_to' ? { contents: 'move_to', to: Number(moveTo) } : { contents: choice };
    setBusy(true);
    setFailed(null);
    api
      .deleteVault(vault.id, contents)
      .then(onDone)
      .catch((e: Error) => setFailed(e.message))
      .finally(() => setBusy(false));
  };

  return (
    <div className="vault-delete">
      <p className="vault-delete-q">
        Delete <strong>{vault.name}</strong>?{' '}
        {vault.photos > 0
          ? `It holds ${vault.photos} ${vault.photos === 1 ? 'photo' : 'photos'} — what should happen to them?`
          : 'It is empty.'}
      </p>
      {vault.photos > 0 ? (
        <div className="vault-choices">
          <label>
            <input
              type="radio"
              name={`d${vault.id}`}
              checked={choice === 'release'}
              onChange={() => setChoice('release')}
            />
            Put them back in the library — visible like any other photo.
          </label>
          <label className={others.length === 0 ? 'disabled' : ''}>
            <input
              type="radio"
              name={`d${vault.id}`}
              disabled={others.length === 0}
              checked={choice === 'move_to'}
              onChange={() => setChoice('move_to')}
            />
            Move them to{' '}
            <select
              value={moveTo}
              disabled={others.length === 0}
              onChange={(e) => {
                setMoveTo(e.target.value === '' ? '' : Number(e.target.value));
                setChoice('move_to');
              }}
            >
              {others.map((o) => (
                <option key={o.id} value={o.id}>
                  {o.name}
                </option>
              ))}
              {others.length === 0 ? <option value="">no other vault</option> : null}
            </select>
          </label>
          <label>
            <input
              type="radio"
              name={`d${vault.id}`}
              checked={choice === 'forget'}
              onChange={() => setChoice('forget')}
            />
            Forget them — out of the library. The files on your disk are not touched.
          </label>
        </div>
      ) : null}
      {failed ? <p className="vault-failed">{failed}</p> : null}
      <div className="vault-delete-do">
        <button onClick={onCancel} disabled={busy}>
          Cancel
        </button>
        <button
          className="danger"
          disabled={busy || (vault.photos > 0 && !ready)}
          onClick={vault.photos > 0 ? go : () => {
            setBusy(true);
            api
              .deleteVault(vault.id, { contents: 'release' })
              .then(onDone)
              .catch((e: Error) => setFailed(e.message))
              .finally(() => setBusy(false));
          }}
        >
          {busy ? 'deleting…' : 'Delete'}
        </button>
      </div>
    </div>
  );
}

function VaultRow({
  vault,
  others,
  onChanged,
}: {
  vault: Vault;
  others: Vault[];
  onChanged: () => void;
}) {
  const [deleting, setDeleting] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [sharing, setSharing] = useState(false);
  const [peer, setPeer] = useState('');

  const act = (p: Promise<unknown>): void => {
    p.then(onChanged).catch(() => undefined);
  };

  return (
    <div className={`vault ${vault.unlocked ? 'open' : ''}`}>
      <div className="vault-head">
        <span className="vault-lock" aria-hidden="true">
          {vault.unlocked ? '🔓' : '🔒'}
        </span>
        {renaming ? (
          <form
            className="vault-rename"
            onSubmit={(e: FormEvent) => {
              e.preventDefault();
              const name = String(new FormData(e.currentTarget as HTMLFormElement).get('n') ?? '')
                .trim();
              if (name && name !== vault.name) act(api.renameVault(vault.id, name));
              setRenaming(false);
            }}
          >
            <input name="n" defaultValue={vault.name} autoFocus />
            <button type="submit">Save</button>
          </form>
        ) : (
          <button className="vault-name" onClick={() => setRenaming(true)} title="Rename">
            {vault.name}
          </button>
        )}
        <span className="count">{vault.photos}</span>
        <button
          onClick={() =>
            act(vault.unlocked ? api.lockVault(vault.id) : api.unlockVault(vault.id))
          }
        >
          {vault.unlocked ? 'Lock' : 'Unlock'}
        </button>
      </div>

      <div className="vault-detail">
        <label title="A vault that re-seals itself always starts sealed after a restart.">
          <input
            type="checkbox"
            checked={vault.relock_on_restart}
            onChange={(e) => act(api.setVaultRelock(vault.id, e.target.checked))}
          />
          re-lock when Tessera restarts
        </label>
        <span className="vault-shares">
          {vault.shared_with.length === 0 ? (
            <span className="muted">shared with nobody</span>
          ) : (
            vault.shared_with.map((s) => (
              <span className="sharechip" key={s.peer}>
                {s.peer}
                <button
                  onClick={() => act(api.unshareVault(vault.id, s.peer))}
                  aria-label={`Stop sharing with ${s.peer}`}
                  title={`Stop sharing with ${s.peer}`}
                >
                  ×
                </button>
              </span>
            ))
          )}
          {sharing ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                const who = peer.trim();
                if (who) act(api.shareVault(vault.id, who));
                setPeer('');
                setSharing(false);
              }}
            >
              <input
                value={peer}
                onChange={(e) => setPeer(e.target.value)}
                placeholder="who?"
                autoFocus
              />
            </form>
          ) : (
            <button className="linky" onClick={() => setSharing(true)}>
              share…
            </button>
          )}
        </span>
        <button className="linky danger" onClick={() => setDeleting(true)}>
          delete
        </button>
      </div>

      {deleting ? (
        <DeleteVault
          vault={vault}
          others={others}
          onCancel={() => setDeleting(false)}
          onDone={() => {
            setDeleting(false);
            onChanged();
          }}
        />
      ) : null}
    </div>
  );
}

/**
 * The parts of the library the owner has put away.
 *
 * A vault is a container: made here, named here, opened and sealed here. The
 * lock is the only thing that decides what the rest of the app can see — a
 * sealed vault's photos are not in the timeline, in what search answers, in
 * any count, or reachable by any agent; an open one's are ordinary photos.
 */
export function Vaults({ onChanged }: { onChanged: () => void }) {
  const [vaults, setVaults] = useState<Vault[] | null>(null);
  const [name, setName] = useState('');

  const load = useCallback((): void => {
    api
      .vaults()
      .then((r) => setVaults(r.vaults))
      .catch(() => setVaults([]));
  }, []);

  useEffect(load, [load]);

  const refresh = (): void => {
    load();
    onChanged();
  };

  if (vaults === null) return <div className="empty">Loading…</div>;

  return (
    <>
      <form
        className="vault-new"
        onSubmit={(e) => {
          e.preventDefault();
          const n = name.trim();
          if (!n) return;
          api
            .createVault(n)
            .then(() => {
              setName('');
              refresh();
            })
            .catch(() => undefined);
        }}
      >
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="New vault — “Paperwork”, “Before the move”…"
        />
        <button type="submit" disabled={!name.trim()}>
          Make it
        </button>
        {vaults.some((v) => v.unlocked) ? (
          <button
            type="button"
            className="lockall"
            onClick={() => api.lockAllVaults().then(refresh).catch(() => undefined)}
          >
            Lock everything
          </button>
        ) : null}
      </form>

      {vaults.length === 0 ? (
        <div className="empty">
          No vaults. A vault is a part of the library you put away: while it is locked its photos
          are not in the timeline, not in what search answers, not in any count, and not reachable
          by any agent. Unlocked, they are ordinary photos again.
        </div>
      ) : (
        <div className="vaults">
          {vaults.map((v) => (
            <VaultRow
              key={v.id}
              vault={v}
              others={vaults.filter((o) => o.id !== v.id)}
              onChanged={refresh}
            />
          ))}
        </div>
      )}
    </>
  );
}
