import { useEffect, useState } from 'react';

import { api } from '../api';
import type { EditDraft, StudioInfo, StudioOp } from '../types';

/**
 * Studio, on a photo (spec §11): restore it, redraw it in a style, give it
 * more room. Each makes a draft to look at; nothing is kept until the owner
 * says so on the draft, and the original is never changed.
 */
export function Studio({ photo, onDraft }: { photo: number; onDraft: (draft: EditDraft) => void }) {
  const [info, setInfo] = useState<StudioInfo | null>(null);
  const [style, setStyle] = useState('');
  const [aspect, setAspect] = useState('');
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api
      .studio()
      .then(setInfo)
      .catch(() => undefined);
  }, []);

  if (!info) return null;

  const ask = (op: StudioOp, label: string): void => {
    setBusy(label);
    setError(null);
    api
      .studioDraft(photo, op)
      .then((d) => onDraft({ photo_id: photo, preview_url: d.url, ops: [] }))
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(null));
  };

  return (
    <details className="studio">
      <summary>Studio</summary>
      <p className="studio-says">
        {info.generates
          ? 'This library’s Studio uses a model that generates pictures. What it makes is marked as generated, for good.'
          : 'This library’s Studio adjusts the photo itself — it invents nothing, and what it makes is marked as edited.'}{' '}
        You see a draft first; the original is never changed.
      </p>
      <div className="studio-row">
        <button type="button" disabled={busy !== null} onClick={() => ask({ op: 'restore', upscale: false }, 'restore')}>
          Restore
        </button>
        <button type="button" disabled={busy !== null} onClick={() => ask({ op: 'restore', upscale: true }, 'restore')}>
          Restore and enlarge
        </button>
      </div>
      <div className="studio-row">
        <select value={style} onChange={(e) => setStyle(e.target.value)}>
          <option value="">Redraw as…</option>
          {info.styles.map((s) => (
            <option key={s.name} value={s.name}>
              {s.name} — {s.what}
            </option>
          ))}
        </select>
        <button type="button" disabled={busy !== null || style === ''} onClick={() => ask({ op: 'stylize', style }, 'style')}>
          Draft
        </button>
      </div>
      <div className="studio-row">
        <select value={aspect} onChange={(e) => setAspect(e.target.value)}>
          <option value="">Give it room, to…</option>
          {info.aspects.map((a) => (
            <option key={a} value={a}>
              {a}
            </option>
          ))}
        </select>
        <button type="button" disabled={busy !== null || aspect === ''} onClick={() => ask({ op: 'expand', aspect }, 'expand')}>
          Draft
        </button>
      </div>
      {busy ? <p className="studio-says">Making a draft…{info.generates ? ' A model can take minutes.' : ''}</p> : null}
      {error ? <p className="faces-error">{error}</p> : null}
      {info.credentials ? null : (
        <p className="studio-says">
          What you keep will not carry a signed content credential yet: the library gets its key when sharing first
          starts.
        </p>
      )}
    </details>
  );
}
