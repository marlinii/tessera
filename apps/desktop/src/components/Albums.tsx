import { useState, type FormEvent } from 'react';

import type { Album } from '../types';

export function AlbumsPanel({
  albums,
  activeId,
  isTimeline,
  onTimeline,
  onOpen,
  onCreate,
}: {
  albums: Album[];
  activeId: number | null;
  isTimeline: boolean;
  onTimeline: () => void;
  onOpen: (a: Album) => void;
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
