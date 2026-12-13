import { href } from '../route';
import type { EnrichmentStatus } from '../types';
import { Link } from './Link';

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
  { key: 'captions', label: 'Describing them', note: 'the slow one: a model runs on each photo' },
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
  // A pass with no real model behind it belongs here even when nothing is
  // pending: "nothing left to do" and "nothing here can do it" look the same
  // from the outside, and only one of them is finished.
  const standIns = PASSES.filter((p) => status.providers?.[p.key]?.stand_in);
  // Off: no brain does these. Not finished: nothing here can do them.
  const off = PASSES.filter((p) => p.key !== 'appearance' && status.providers?.[p.key] === null);
  const rows = PASSES.filter(
    (p) =>
      !off.includes(p) && (status.pending[p.key] > 0 || running === p.key || standIns.includes(p)),
  );
  const offRow =
    off.length > 0 ? (
      <div className="enrich-row note">
        Off (no brain): {off.map((p) => p.label.toLowerCase()).join(', ')}.{' '}
        <Link to={href({ kind: 'brains' })}>Add one</Link>
      </div>
    ) : null;
  if (rows.length === 0) {
    return (
      <div className="enrichment">
        <div className="enrich-row done">Everything the library can work out, it has worked out.</div>
        {offRow}
      </div>
    );
  }
  return (
    <div className="enrichment">
      {rows.map((p) => {
        const provider = status.providers?.[p.key];
        const left = status.pending[p.key];
        const done = Math.max(photos - left, 0);
        const share = photos > 0 ? done / photos : 0;
        return (
          <div className={`enrich-row ${running === p.key ? 'running' : ''}`} key={p.key}>
            <div className="enrich-label">
              {running === p.key ? <span className="dot" /> : null}
              {p.label}
              {provider?.stand_in ? (
                <span className="enrich-note stand-in" title={`running on ${provider.name}`}>
                  no model installed: this pass finds nothing
                </span>
              ) : p.note ? (
                <span className="enrich-note">{p.note}</span>
              ) : null}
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
      {offRow}
      {status.unreadable > 0 ? (
        <div className="enrich-row note">
          {status.unreadable} {status.unreadable === 1 ? 'file' : 'files'} cannot be read by this
          build. They are not pending, and nothing waits on them.
        </div>
      ) : null}
    </div>
  );
}
