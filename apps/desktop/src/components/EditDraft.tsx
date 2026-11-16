import { useEffect, useState } from 'react';

import { api } from '../api';
import type { DraftAbout, EditDraft as Draft } from '../types';

/**
 * A draft waiting on the owner (spec §8.3, §11) — composed by an agent, or
 * asked of Studio. Nothing has been saved yet: Keep writes a *new* photo and
 * leaves the original alone, Discard throws the draft away. The choice is
 * always the owner's — and when a model generated the picture, that is said
 * here, before the choice, not after it.
 */
export function EditDraft({
  draft,
  onKeep,
  onDiscard,
}: {
  draft: Draft;
  onKeep: () => void;
  onDiscard: () => void;
}) {
  const token = draft.preview_url.split('/').pop() ?? '';
  const [about, setAbout] = useState<DraftAbout | null>(null);
  useEffect(() => {
    let live = true;
    setAbout(null);
    api
      .aboutDraft(token)
      .then((a) => {
        if (live) setAbout(a);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [token]);

  const summary =
    about?.what ??
    draft.ops
      .map((op) =>
        op.op === 'caption' ? `“${op.text}” · ${op.position ?? 'bottom'} · ${op.size ?? 'medium'}` : op.op,
      )
      .join(' + ');

  return (
    <div className="modal-backdrop" onClick={onDiscard}>
      <div className="modal draft" onClick={(e) => e.stopPropagation()}>
        <img className="detail-img" src={`${api.base}${draft.preview_url}`} alt="" />
        <div className="detail-side">
          <span className="kindbadge draft-badge">draft — not saved</span>
          <p className="draft-summary">{summary}</p>
          {about?.generated ? (
            <p className="made-note generated">
              <strong>A model generated this picture.</strong> It is not a photograph of anything that happened.
              If you keep it, it is marked as generated for good — on its tile, in its file, and wherever it is
              shared.
            </p>
          ) : about?.studio ? (
            <p className="made-note">
              Made by adjusting the photo itself — nothing in it was invented. If you keep it, it is marked as
              edited.
            </p>
          ) : null}
          <p className="draft-note">
            Keeping this adds a new photo to your library and records that it came from the
            original. The original itself is never changed.
          </p>
          <div className="draft-actions">
            <button className="primary" onClick={onKeep}>
              Keep it
            </button>
            <button onClick={onDiscard}>Discard</button>
          </div>
        </div>
      </div>
    </div>
  );
}
