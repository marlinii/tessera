import { useState } from 'react';

import { api } from '../api';
import { go, href } from '../route';

/**
 * Everything the library knows about one person: exported for them, or
 * forgotten at the owner's word (someone asked to be, or the owner chose
 * to). Forgetting deletes every face, the name, whose hubs are theirs, and
 * what agents asked about them; the record of deletions notes only that
 * someone was, and how much.
 */
export function ForgetPerson({ cluster, name, onForgotten }: { cluster: number; name: string | null; onForgotten: () => void }) {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const who = name ?? 'this person';
  return (
    <section className="forget-person">
      <a className="button-link" href={api.personExportUrl(cluster)} download>
        Export what Tessera knows about {who}
      </a>{' '}
      {confirming ? (
        <>
          <span className="faces-warn">
            Delete every face of {who}, {name ? 'their name, ' : ''}and whose hubs you said are theirs — now and for
            good? Photos stay. Shares of them stop sending their photos.
          </span>{' '}
          <button
            type="button"
            className="danger"
            disabled={busy}
            onClick={() => {
              setBusy(true);
              setError(null);
              api
                .forgetPerson(cluster)
                .then(() => {
                  onForgotten();
                  go(href({ kind: 'faces' }));
                })
                .catch((e: Error) => {
                  setError(e.message);
                  setBusy(false);
                });
            }}
          >
            {busy ? 'Forgetting…' : `Forget ${who}`}
          </button>{' '}
          <button type="button" disabled={busy} onClick={() => setConfirming(false)}>
            Keep them
          </button>
        </>
      ) : (
        <button type="button" onClick={() => setConfirming(true)}>
          Forget {who}…
        </button>
      )}
      {error ? <p className="faces-error">{error}</p> : null}
    </section>
  );
}
