import { api } from '../api';
import type { TilePhoto } from '../types';

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] ?? path;
}

export function PhotoGrid({
  photos,
  onSelect,
}: {
  photos: TilePhoto[];
  onSelect: (id: number) => void;
}) {
  if (photos.length === 0) {
    return <div className="empty">No photos here yet — scan a folder to begin.</div>;
  }
  return (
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
  );
}
