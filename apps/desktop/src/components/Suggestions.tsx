import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import { href } from '../route';
import type { Suggestion } from '../types';
import { Link } from './Link';

/**
 * What the library thinks is worth gathering (spec §10.4): two people you
 * named, in photos together you have never opened; someone not
 * photographed for years; a trip never looked at. A few at a time, each one
 * tap to make into an album or to put away for good — both undone from
 * Corrections. An agent you let in may offer the same ones. Says nothing
 * when there is nothing.
 */
export function Suggestions({ onSelect }: { onSelect: (id: number) => void }) {
  const [list, setList] = useState<Suggestion[] | null>(null);
  const [made, setMade] = useState<Record<string, number>>({});
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  const load = useCallback((): void => {
    api
      .suggestions()
      .then((r) => setList(r.suggestions))
      .catch(() => setList([]));
  }, []);
  useEffect(load, [load]);

  if (!list || list.length === 0) return null;
  const answer = (s: Suggestion, yes: boolean): void => {
    setBusy(true);
    setFailed(null);
    api
      .answerSuggestion(s.key, yes)
      .then((r) => {
        if (r.album !== undefined) setMade((m) => ({ ...m, [s.key]: r.album as number }));
        else setList((l) => (l ?? []).filter((x) => x.key !== s.key));
      })
      .catch((e: Error) => setFailed(e.message))
      .finally(() => setBusy(false));
  };

  return (
    <section className="onthisday suggestions">
      <h3>Worth gathering</h3>
      {failed ? <p className="share-failed">{failed}</p> : null}
      {list.map((s) => (
        <div key={s.key} className="suggestion">
          <p className="suggestion-say">{s.sentence}</p>
          <div className="otd-strip">
            {s.photos.slice(0, 8).map((id) => (
              <button key={id} type="button" className="otd-tile" onClick={() => onSelect(id)}>
                <img src={api.thumbUrl(id)} alt="" loading="lazy" />
              </button>
            ))}
            {s.photos.length > 8 ? <span className="suggestion-more">+{s.photos.length - 8}</span> : null}
          </div>
          <div className="suggestion-acts">
            {made[s.key] !== undefined ? (
              <span className="rescue-kept">
                Made “{s.title}” — <Link to={href({ kind: 'album', id: made[s.key] })}>open the album</Link>
              </span>
            ) : (
              <>
                <button type="button" disabled={busy} onClick={() => answer(s, true)}>
                  Make the album “{s.title}”
                </button>
                <button type="button" disabled={busy} onClick={() => answer(s, false)}>
                  No thanks
                </button>
              </>
            )}
          </div>
        </div>
      ))}
    </section>
  );
}
