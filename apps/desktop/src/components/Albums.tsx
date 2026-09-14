import { useState, type FormEvent } from 'react';

import type { Album, BrainEvent, ColorCount, Person, SourceFolder } from '../types';

const EVENT_ICONS: Record<BrainEvent['kind'], string> = {
  trip: '🧳',
  gathering: '🎉',
  job: '🔧',
  milestone: '⭐',
};

export function AlbumsPanel({
  albums,
  events,
  people,
  colors,
  sources,
  onUnwatch,
  activeId,
  activeEventId,
  activePersonId,
  isTimeline,
  isHighlights,
  isAgents,
  onTimeline,
  onHighlights,
  onAgents,
  onOpen,
  onOpenEvent,
  onOpenPerson,
  onOpenColor,
  onCreate,
}: {
  albums: Album[];
  events: BrainEvent[];
  people: Person[];
  colors: ColorCount[];
  sources: SourceFolder[];
  onUnwatch: (path: string) => void;
  activeId: number | null;
  activeEventId: number | null;
  activePersonId: number | null;
  isTimeline: boolean;
  isHighlights: boolean;
  isAgents: boolean;
  onTimeline: () => void;
  onHighlights: () => void;
  onAgents: () => void;
  onOpen: (a: Album) => void;
  onOpenEvent: (e: BrainEvent) => void;
  onOpenPerson: (p: Person) => void;
  onOpenColor: (name: string) => void;
  onCreate: (name: string) => void;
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

  return (
    <aside className="sidebar">
      <button className={`navitem ${isTimeline ? 'active' : ''}`} onClick={onTimeline}>
        📸 Timeline
      </button>
      <button className={`navitem ${isHighlights ? 'active' : ''}`} onClick={onHighlights}>
        ✨ Highlights
      </button>
      <button className={`navitem ${isAgents ? 'active' : ''}`} onClick={onAgents}>
        🔑 Agents
      </button>
      {colors.length > 0 ? (
        <>
          <div className="side-h">Colors</div>
          <div className="palette">
            {colors.map((c) => (
              <button
                key={c.name}
                className="swatch"
                style={{ background: c.hex }}
                title={`${c.name} — ${c.photos} photos`}
                aria-label={`${c.name}, ${c.photos} photos`}
                onClick={() => onOpenColor(c.name)}
              />
            ))}
          </div>
        </>
      ) : null}
      {events.length > 0 ? (
        <>
          <div className="side-h">Events</div>
          {events.map((e) => (
            <button
              key={e.id}
              className={`navitem ${activeEventId === e.id ? 'active' : ''}`}
              onClick={() => onOpenEvent(e)}
            >
              {EVENT_ICONS[e.kind] ?? '📅'} {e.title}
            </button>
          ))}
        </>
      ) : null}
      {people.length > 0 ? (
        <>
          <div className="side-h">People</div>
          {people.map((p) => (
            <button
              key={p.cluster_id}
              className={`navitem ${activePersonId === p.cluster_id ? 'active' : ''}`}
              onClick={() => onOpenPerson(p)}
            >
              👤 {p.display_name ?? `Person ${p.cluster_id}`}
            </button>
          ))}
        </>
      ) : null}
      <div className="side-h">Albums</div>
      {albums.map((a) => (
        <button
          key={a.id}
          className={`navitem ${activeId === a.id ? 'active' : ''}`}
          onClick={() => onOpen(a)}
        >
          {a.name}
        </button>
      ))}
      <form className="newalbum" onSubmit={submit}>
        <input value={name} onChange={(e) => setName(e.target.value)} placeholder="New album…" />
      </form>
      {sources.length > 0 ? (
        <>
          <div className="side-h">Watched folders</div>
          {sources.map((s) => (
            <div className="watched" key={s.path} title={s.path}>
              <span className="watched-path">{s.path.split('/').filter(Boolean).pop() ?? s.path}</span>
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
