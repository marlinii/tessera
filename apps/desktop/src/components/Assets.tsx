import { useMemo, useState } from 'react';

import type { Entity } from '../types';
import { href } from '../route';
import { Link } from './Link';

const KIND_ICONS: Record<Entity['kind'], string> = {
  person: '👤',
  pet: '🐾',
  vehicle: '🚗',
  place: '📍',
  object: '🏷',
  org: '🏢',
};

/** How the list is broken up. */
type Grouping = 'place' | 'visit' | 'count';

const UNKNOWN_PLACE = 'Place unknown';
const UNKNOWN_DAY = 'Date unknown';

/**
 * The day something was last photographed.
 *
 * A heading names a visit, so it carries the weekday — a day of field work is
 * remembered as "that Thursday". In a row it is a supporting fact beside the
 * label, and the label is what the owner is reading, so it stays short.
 */
function day(ms: number | null | undefined, full = false): string {
  if (ms === null || ms === undefined) return UNKNOWN_DAY;
  return new Date(ms).toLocaleDateString(undefined, {
    ...(full ? { weekday: 'short' } : {}),
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  });
}

/** A group of things, and the order groups appear in. */
interface Group {
  key: string;
  /** What sorts this group against the others: a date, or a count. */
  rank: number;
  entities: Entity[];
}

function group(entities: Entity[], by: Grouping): Group[] {
  if (by === 'count') return [{ key: '', rank: 0, entities }];
  const groups = new Map<string, Group>();
  for (const e of entities) {
    const key = by === 'place' ? e.place ?? UNKNOWN_PLACE : day(e.last_seen, true);
    const existing = groups.get(key);
    if (existing) {
      existing.entities.push(e);
      // A group of a day's work is ranked by that day; a place by how much of
      // the library is there.
      existing.rank = by === 'place' ? existing.entities.length : existing.rank;
    } else {
      groups.set(key, { key, rank: by === 'place' ? 1 : e.last_seen ?? 0, entities: [e] });
    }
  }
  const out = [...groups.values()];
  // Unknowns last either way: they are the absence of the thing being
  // grouped by, not the earliest example of it.
  const unknown = by === 'place' ? UNKNOWN_PLACE : UNKNOWN_DAY;
  out.sort((a, b) => {
    if ((a.key === unknown) !== (b.key === unknown)) return a.key === unknown ? 1 : -1;
    return b.rank - a.rank;
  });
  return out;
}

/**
 * Everything the library has learned it has photos of — the poles, the
 * places, the equipment.
 *
 * This is the one view that says what recognition actually produced. It is
 * also where a wrong reading shows up: an index number misread as another
 * number appears here as a thing with one photo, next to the pole it should
 * have joined.
 *
 * Four hundred and sixty of those, listed as "index 232 · 1 photo" four
 * hundred times over, is not a list anyone reads — and a filter box only
 * helps someone who already knows the number they want. Where a thing was
 * last seen and when is what turns the list into a town's worth of poles, or
 * a day's work.
 */
export function Assets({ entities }: { entities: Entity[] }) {
  const [filter, setFilter] = useState('');
  const [by, setBy] = useState<Grouping>('place');

  const shown = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return entities;
    return entities.filter((e) => e.label.toLowerCase().includes(needle));
  }, [entities, filter]);

  // Grouping by something nothing carries makes one heading over the whole
  // list, which is the flat list with a title on it.
  const groups = useMemo(() => {
    const grouped = group(shown, by);
    return grouped.length === 1 && by !== 'count'
      ? [{ ...grouped[0], key: '' }]
      : grouped;
  }, [shown, by]);

  if (entities.length === 0) {
    return (
      <div className="empty">
        Nothing identified yet — labels are read from photos as they are enriched.
      </div>
    );
  }
  return (
    <>
      <div className="assetbar">
        <input
          className="assetfilter"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder={`Filter ${entities.length} things…`}
        />
        <div className="assetgroup" role="group" aria-label="Group things by">
          {(
            [
              ['place', 'by place'],
              ['visit', 'by visit'],
              ['count', 'most photographed'],
            ] as [Grouping, string][]
          ).map(([value, label]) => (
            <button
              key={value}
              className={`assetgroup-b ${by === value ? 'on' : ''}`}
              onClick={() => setBy(value)}
              aria-pressed={by === value}
            >
              {label}
            </button>
          ))}
        </div>
      </div>
      {shown.length === 0 ? <div className="empty">Nothing matches “{filter}”.</div> : null}
      {groups.map((g) => (
        <section className="assetsection" key={g.key || 'all'}>
          {g.key ? (
            <h3 className="assetsection-h">
              {g.key} <span className="count">{g.entities.length}</span>
            </h3>
          ) : null}
          <div className="assetlist">
            {g.entities.map((e) => (
              <Link
                key={e.id}
                to={href({ kind: 'asset', id: e.id })}
                className="assetrow"
                title={`${e.photos} photos`}
              >
                <span className="assetkind">{KIND_ICONS[e.kind] ?? '•'}</span>
                <span className="assetlabel">{e.label}</span>
                {/* Whichever of the two the grouping is not already saying. */}
                {by !== 'place' && e.place ? <span className="assetwhere">{e.place}</span> : null}
                {by === 'place' && e.last_seen ? (
                  <span className="assetwhere">{day(e.last_seen)}</span>
                ) : null}
                <span className="count">{e.photos}</span>
              </Link>
            ))}
          </div>
        </section>
      ))}
    </>
  );
}
