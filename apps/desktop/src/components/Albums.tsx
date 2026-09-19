import { useState, type FormEvent } from 'react';

import type { Album, BrainEvent, ColorCount, Entity, Person, SourceFolder } from '../types';
import { href, same, type Route } from '../route';
import { Link } from './Link';

const EVENT_ICONS: Record<BrainEvent['kind'], string> = {
  trip: '🧳',
  gathering: '🎉',
  job: '🔧',
  milestone: '⭐',
};

/** How many things fit in the sidebar before it becomes a list to scroll. */
const SIDEBAR_ENTITIES = 6;

export function AlbumsPanel({
  albums,
  events,
  people,
  colors,
  sources,
  assets,
  places,
  assetCount,
  route,
  onUnwatch,
  onCreate,
  onSearch,
}: {
  albums: Album[];
  events: BrainEvent[];
  people: Person[];
  colors: ColorCount[];
  sources: SourceFolder[];
  /** The most-photographed things — poles, equipment, whatever recurs. */
  assets: Entity[];
  places: Entity[];
  assetCount: number;
  /** Where the app is now, so the sidebar can show what is open. */
  route: Route;
  onUnwatch: (path: string) => void;
  onCreate: (name: string) => void;
  /** Clicking a colour searches for it; the search box should say so. */
  onSearch: (query: string) => void;
}) {
  const [name, setName] = useState('');

  const submit = (e: FormEvent): void => {
    e.preventDefault();
    const n = name.trim();
    if (n) {
      onCreate(n);
      setName('');
    }
  };

  const nav = (to: Route, label: string): string =>
    `navitem ${same(route, to) ? 'active' : ''} ${label}`.trim();

  return (
    <aside className="sidebar">
      <Link to={href({ kind: 'timeline' })} className={nav({ kind: 'timeline' }, '')}>
        📸 Timeline
      </Link>
      <Link to={href({ kind: 'highlights' })} className={nav({ kind: 'highlights' }, '')}>
        ✨ Highlights
      </Link>
      <Link to={href({ kind: 'agents' })} className={nav({ kind: 'agents' }, '')}>
        🔑 Agents
      </Link>
      {colors.length > 0 ? (
        <>
          <div className="side-h">Colors</div>
          <div className="palette">
            {colors.map((c) => (
              <Link
                key={c.name}
                to={href({ kind: 'search', query: c.name, semantic: false })}
                className="swatch-link"
                title={`Search for ${c.name} — ${c.photos} photos`}
                onNavigate={() => onSearch(c.name)}
              >
                <span className="swatch" style={{ background: c.hex }} aria-hidden="true" />
                <span className="swatch-name">{c.name}</span>
              </Link>
            ))}
          </div>
        </>
      ) : null}
      {events.length > 0 ? (
        <>
          <div className="side-h">Events</div>
          {events.map((e) => (
            <Link
              key={e.id}
              to={href({ kind: 'event', id: e.id })}
              className={nav({ kind: 'event', id: e.id }, '')}
            >
              {EVENT_ICONS[e.kind] ?? '📅'} {e.title}
            </Link>
          ))}
        </>
      ) : null}
      {places.length > 0 ? (
        <>
          <div className="side-h">Places</div>
          {places.slice(0, SIDEBAR_ENTITIES).map((p) => (
            <Link
              key={p.id}
              to={href({ kind: 'asset', id: p.id })}
              className={nav({ kind: 'asset', id: p.id }, '')}
              title={`${p.photos} photos`}
            >
              📍 {p.label} <span className="count">{p.photos}</span>
            </Link>
          ))}
        </>
      ) : null}
      {assets.length > 0 ? (
        <>
          <div className="side-h">Assets</div>
          {assets.slice(0, SIDEBAR_ENTITIES).map((a) => (
            <Link
              key={a.id}
              to={href({ kind: 'asset', id: a.id })}
              className={nav({ kind: 'asset', id: a.id }, '')}
              title={`${a.photos} photos`}
            >
              🏷 {a.label} <span className="count">{a.photos}</span>
            </Link>
          ))}
          <Link to={href({ kind: 'assets' })} className={nav({ kind: 'assets' }, 'all')}>
            All {assetCount} assets →
          </Link>
        </>
      ) : null}
      {people.length > 0 ? (
        <>
          <div className="side-h">People</div>
          {people.map((p) => (
            <Link
              key={p.cluster_id}
              to={href({ kind: 'person', id: p.cluster_id })}
              className={nav({ kind: 'person', id: p.cluster_id }, '')}
            >
              👤 {p.display_name ?? `Person ${p.cluster_id}`}
            </Link>
          ))}
        </>
      ) : null}
      <div className="side-h">Albums</div>
      {albums.map((a) => (
        <Link
          key={a.id}
          to={href({ kind: 'album', id: a.id })}
          className={nav({ kind: 'album', id: a.id }, '')}
        >
          {a.name}
        </Link>
      ))}
      <form className="newalbum" onSubmit={submit}>
        <input value={name} onChange={(e) => setName(e.target.value)} placeholder="New album…" />
      </form>
      {sources.length > 0 ? (
        <>
          <div className="side-h">Watched folders</div>
          {sources.map((s) => (
            <div className="watched" key={s.path} title={s.path}>
              {/* The whole path, ellipsised at the front: two folders both
                  called "photos" are otherwise indistinguishable. The <bdi>
                  keeps the leading slash where it belongs — without it the
                  right-to-left trick moves it to the end of the line. */}
              <span className="watched-path">
                <bdi>{s.path}</bdi>
              </span>
              <button
                className="unwatch"
                onClick={() => onUnwatch(s.path)}
                title="Stop watching (photos stay)"
                aria-label={`Stop watching ${s.path}`}
              >
                ×
              </button>
            </div>
          ))}
        </>
      ) : null}
    </aside>
  );
}
