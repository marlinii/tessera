import { api } from '../api';
import type { EditDraft as Draft } from '../types';

/**
 * A draft an agent composed, waiting on the owner (spec §8.3). Nothing has
 * been saved yet: Keep writes a *new* photo and leaves the original alone,
 * Discard throws the draft away. The choice is always the owner's.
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
  const summary = draft.ops
    .map((op) => (op.op === 'caption' ? `“${op.text}” · ${op.position ?? 'bottom'} · ${op.size ?? 'medium'}` : op.op))
    .join(' + ');

  return (
    <div className="modal-backdrop" onClick={onDiscard}>
      <div className="modal draft" onClick={(e) => e.stopPropagation()}>
        <img className="detail-img" src={`${api.base}${draft.preview_url}`} alt="" />
        <div className="detail-side">
          <span className="kindbadge draft-badge">draft — not saved</span>
          <p className="draft-summary">{summary}</p>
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
