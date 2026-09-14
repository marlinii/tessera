import { useEffect, useRef } from 'react';

import { api } from '../api';
import type { TilePhoto } from '../types';

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] ?? path;
}

export function PhotoGrid({
  photos,
  onSelect,
  onReachEnd,
}: {
  photos: TilePhoto[];
  onSelect: (id: number) => void;
  /** Called when the bottom comes into view — the timeline reads further back. */
  onReachEnd?: () => void;
}) {
  const sentinel = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const node = sentinel.current;
    if (!node || !onReachEnd) return;
    // Watching the end of the list, rather than the scroll position, means
    // the next page is already arriving by the time the owner gets there.
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) onReachEnd();
      },
      { rootMargin: '600px' },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [onReachEnd, photos.length]);

  if (photos.length === 0) {
    return <div className="empty">No photos here yet — watch a folder to begin.</div>;
  }
  return (
    <>
      <div className="grid">
        {photos.map((p) => (
          <button
            key={p.id}
            className="tile"
            onClick={() => onSelect(p.id)}
            title={p.file_path ?? String(p.id)}
          >
            <img
              loading="lazy"
              src={api.thumbUrl(p.id)}
              alt={p.file_path ? basename(p.file_path) : String(p.id)}
            />
            {p.group ? <span className="badge">burst</span> : null}
          </button>
        ))}
      </div>
      {onReachEnd ? <div ref={sentinel} className="more" /> : null}
    </>
  );
}
