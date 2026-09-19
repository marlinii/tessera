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

/**
 * Everything the library has learned it has photos of, most-photographed
 * first — the poles, the places, the equipment.
 *
 * This is the one view that says what recognition actually produced. It is
 * also where a wrong reading shows up: an index number misread as another
 * number appears here as a thing with one photo, next to the pole it should
 * have joined.
 */
export function Assets({ entities }: { entities: Entity[] }) {
  const [filter, setFilter] = useState('');

  const shown = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return entities;
    return entities.filter((e) => e.label.toLowerCase().includes(needle));
  }, [entities, filter]);

  if (entities.length === 0) {
    return (
      <div className="empty">
        Nothing identified yet — labels are read from photos as they are enriched.
      </div>
    );
  }
  return (
    <>
      <input
        className="assetfilter"
        value={filter}
        onChange={(e) => setFilter(e.target.value)}
        placeholder={`Filter ${entities.length} things…`}
      />
      <div className="assetlist">
        {shown.map((e) => (
          <Link
            key={e.id}
            to={href({ kind: 'asset', id: e.id })}
            className="assetrow"
            title={`${e.photos} photos`}
          >
            <span className="assetkind">{KIND_ICONS[e.kind] ?? '•'}</span>
            <span className="assetlabel">{e.label}</span>
            <span className="count">{e.photos}</span>
          </Link>
        ))}
        {shown.length === 0 ? <div className="empty">Nothing matches “{filter}”.</div> : null}
      </div>
    </>
  );
}
