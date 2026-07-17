import { useState, type FormEvent } from 'react';

import type { Album, BrainEvent, Person } from '../types';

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
  activeId,
  activeEventId,
  activePersonId,
  isTimeline,
  onTimeline,
  onOpen,
  onOpenEvent,
  onOpenPerson,
  onCreate,
}: {
  albums: Album[];
  events: BrainEvent[];
  people: Person[];
  activeId: number | null;
  activeEventId: number | null;
  activePersonId: number | null;
  isTimeline: boolean;
  onTimeline: () => void;
  onOpen: (a: Album) => void;
  onOpenEvent: (e: BrainEvent) => void;
  onOpenPerson: (p: Person) => void;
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
    </aside>
  );
}
