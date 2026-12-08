import { useState, type FormEvent, type ReactNode } from 'react';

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
/** The same, for lists that have no natural limit — events grow with use. */
const SIDEBAR_ROWS = 8;

/**
 * A sidebar section that does not grow without end.
 *
 * A library of a few thousand photos has hundreds of events, and a sidebar
 * that lists every one of them is a mile long and slow to draw. The rest are
 * one click away rather than always present.
 */
function Section({
  title,
  count,
  children,
}: {
  title: string;
  /** Total available, so "+N more" can say how many are hidden. */
  count: number;
  children: (limit: number) => ReactNode;
}) {
  const [all, setAll] = useState(false);
  if (count === 0) return null;
  return (
    <>
      <div className="side-h">{title}</div>
      {children(all ? count : SIDEBAR_ROWS)}
      {count > SIDEBAR_ROWS ? (
        <button className="navitem more-link" onClick={() => setAll(!all)}>
          {all ? 'show fewer' : `+${count - SIDEBAR_ROWS} more`}
        </button>
      ) : null}
    </>
  );
}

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
      <Link to={href({ kind: 'you' })} className={nav({ kind: 'you' }, '')}>
        📊 You
      </Link>
      <Link to={href({ kind: 'agents' })} className={nav({ kind: 'agents' }, '')}>
        🔑 Agents
      </Link>
      <Link to={href({ kind: 'corrections' })} className={nav({ kind: 'corrections' }, '')}>
        ✍️ Corrections
      </Link>
      <Link to={href({ kind: 'vaults' })} className={nav({ kind: 'vaults' }, '')}>
        🔒 Vaults
      </Link>
      <Link to={href({ kind: 'sharing' })} className={nav({ kind: 'sharing' }, '')}>
        🤝 Sharing
      </Link>
      <Link to={href({ kind: 'phones' })} className={nav({ kind: 'phones' }, '')}>
        📱 Phones
      </Link>
      <Link to={href({ kind: 'security' })} className={nav({ kind: 'security' }, '')}>
        🔐 Security
      </Link>
      <Link to={href({ kind: 'brains' })} className={nav({ kind: 'brains' }, '')}>
        🧠 Brains
      </Link>
      <Link to={href({ kind: 'exports' })} className={nav({ kind: 'exports' }, '')}>
        📦 Exports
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
      <Section title="Events" count={events.length}>
        {(limit) =>
          events.slice(0, limit).map((e) => (
            <Link
              key={e.id}
              to={href({ kind: 'event', id: e.id })}
              className={nav({ kind: 'event', id: e.id }, '')}
            >
              {EVENT_ICONS[e.kind] ?? '📅'} {e.title}
            </Link>
          ))
        }
      </Section>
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
      {people.length === 0 ? (
        <>
          <div className="side-h">People</div>
          <Link to={href({ kind: 'faces' })} className={nav({ kind: 'faces' }, '')}>
            👤 Faces
          </Link>
        </>
      ) : null}
      <Section title="People" count={people.length}>
        {(limit) =>
          people.slice(0, limit).map((p) => (
            <Link
              key={p.cluster_id}
              to={href({ kind: 'person', id: p.cluster_id })}
              className={nav({ kind: 'person', id: p.cluster_id }, '')}
            >
              👤 {p.display_name ?? `Person ${p.cluster_id}`}
            </Link>
          ))
        }
      </Section>
      {people.length >= 2 ? (
        <Link to={href({ kind: 'circles' })} className={nav({ kind: 'circles' }, 'all')}>
          ◎ Circles →
        </Link>
      ) : null}
      {people.length > 0 ? (
        <Link to={href({ kind: 'faces' })} className={nav({ kind: 'faces' }, 'all')}>
          Faces settings
        </Link>
      ) : null}
      <Section title="Albums" count={albums.length}>
        {(limit) =>
          albums.slice(0, limit).map((a) => (
            <Link
              key={a.id}
              to={href({ kind: 'album', id: a.id })}
              className={nav({ kind: 'album', id: a.id }, '')}
            >
              {a.name}
            </Link>
          ))
        }
      </Section>
      {albums.length === 0 ? <div className="side-h">Albums</div> : null}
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
