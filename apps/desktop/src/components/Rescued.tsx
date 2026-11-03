import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import type { Rescuable } from '../types';

/**
 * "Rescued from screenshots" (spec §10.4): photographs that live only
 * inside screenshots — a picture someone sent, a frame of a call, a post —
 * offered one by one. Only the photograph is shown, never the conversation
 * around it. "Keep it" cuts it out and adds it to the library as a photo of
 * its own; "Not a photo" stops offering it. Both can be undone from the
 * Corrections screen. Says nothing when there is nothing.
 */
export function Rescued({ onSelect }: { onSelect: (id: number) => void }) {
  const [items, setItems] = useState<Rescuable[] | null>(null);
  const [total, setTotal] = useState(0);
  const [kept, setKept] = useState<Record<number, number>>({});
  const [busy, setBusy] = useState<number | null>(null);
  const [failed, setFailed] = useState<string | null>(null);

  const load = useCallback((): void => {
    api
      .rescued()
      .then((r) => {
        setItems(r.items);
        setTotal(r.total);
      })
      .catch(() => setItems([]));
  }, []);
  useEffect(load, [load]);

  if (!items || (items.length === 0 && Object.keys(kept).length === 0)) return null;
  const act = (id: number, call: Promise<{ photo?: number }>): void => {
    setBusy(id);
    setFailed(null);
    call
      .then((r) => {
        if (r.photo !== undefined) setKept((k) => ({ ...k, [id]: r.photo as number }));
        else setItems((list) => (list ?? []).filter((i) => i.screenshot !== id));
        setTotal((t) => Math.max(0, t - 1));
      })
      .catch((e: Error) => setFailed(e.message))
      .finally(() => setBusy(null));
  };

  return (
    <section className="onthisday rescued">
      <h3>Rescued from screenshots</h3>
      <p className="gems-note">
        {total > 0
          ? `${total} ${total === 1 ? 'screenshot holds a photo' : 'screenshots hold a photo'} you may want to keep on its own — a picture someone sent, a frame of a call. Only the photo is shown here, never what was around it.`
          : 'Kept. They are in your library now, dated when you took the screenshot.'}
      </p>
      {failed ? <p className="share-failed">{failed}</p> : null}
      <div className="otd-strip">
        {items.map((r) => {
          const keptAs = kept[r.screenshot];
          return (
            <figure key={r.screenshot} className="rescue-tile">
              <button
                type="button"
                className="otd-tile"
                title={keptAs !== undefined ? 'Open the kept photo' : 'Open the screenshot'}
                onClick={() => onSelect(keptAs ?? r.screenshot)}
              >
                <img src={api.rescuedPreviewUrl(r.screenshot)} alt="A photo found in a screenshot" loading="lazy" />
              </button>
              <figcaption>
                {r.taken_at ? <span className="gem-why">{new Date(r.taken_at).toLocaleDateString()}</span> : null}
                {keptAs !== undefined ? (
                  <span className="rescue-kept">Kept ✓</span>
                ) : (
                  <span className="rescue-acts">
                    <button
                      type="button"
                      disabled={busy !== null}
                      onClick={() => act(r.screenshot, api.keepRescued(r.screenshot))}
                    >
                      Keep it
                    </button>
                    <button
                      type="button"
                      disabled={busy !== null}
                      onClick={() => act(r.screenshot, api.notAPhoto(r.screenshot))}
                    >
                      Not a photo
                    </button>
                  </span>
                )}
              </figcaption>
            </figure>
          );
        })}
      </div>
    </section>
  );
}
