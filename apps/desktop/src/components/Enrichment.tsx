import type { EnrichmentStatus } from '../types';

/**
 * What each pass is called in the interface, in the order they run.
 *
 * The notes say what a pass costs in kind, not in seconds: how long one takes
 * depends on which model is installed, and a number here that the machine
 * cannot honour would be a promise rather than a fact.
 */
const PASSES: { key: keyof EnrichmentStatus['pending']; label: string; note: string }[] = [
  { key: 'embedding', label: 'Making photos searchable', note: '' },
  { key: 'text', label: 'Reading text', note: '' },
  { key: 'appearance', label: 'Looking at colour and kind', note: '' },
  { key: 'objects', label: 'Naming what is in them', note: '' },
  { key: 'faces', label: 'Finding faces', note: '' },
  { key: 'captions', label: 'Describing them', note: 'the slow one — a model runs on each photo' },
];

/**
 * What the library is working on, pass by pass.
 *
 * "3,412 to enrich" is a number the owner can watch go down and nothing else.
 * Which pass, how many are left in it, and which of them is slow is the
 * difference between a library that looks stuck and one that is honest about
 * taking a week to describe a decade of photos.
 */
export function Enrichment({
  status,
  running,
  photos,
}: {
  status: EnrichmentStatus;
  /** The pass the scheduler last said it had started, if any. */
  running: keyof EnrichmentStatus['pending'] | null;
  /** Photos in the library, as the denominator for "how far along". */
  photos: number;
}) {
  const rows = PASSES.filter((p) => status.pending[p.key] > 0 || running === p.key);
  if (rows.length === 0) {
    return (
      <div className="enrichment">
        <div className="enrich-row done">Everything the library can work out, it has worked out.</div>
      </div>
    );
  }
  return (
    <div className="enrichment">
      {rows.map((p) => {
        const left = status.pending[p.key];
        const done = Math.max(photos - left, 0);
        const share = photos > 0 ? done / photos : 0;
        return (
          <div className={`enrich-row ${running === p.key ? 'running' : ''}`} key={p.key}>
            <div className="enrich-label">
              {running === p.key ? <span className="dot" /> : null}
              {p.label}
              {p.note ? <span className="enrich-note">{p.note}</span> : null}
            </div>
            <div className="enrich-bar">
              <span style={{ width: `${Math.round(share * 100)}%` }} />
            </div>
            <div className="enrich-count">
              {done} of {photos}
            </div>
          </div>
        );
      })}
      {status.unreadable > 0 ? (
        <div className="enrich-row note">
          {status.unreadable} {status.unreadable === 1 ? 'file' : 'files'} cannot be read by this
          build — not pending, nothing waiting on them.
        </div>
      ) : null}
    </div>
  );
}
