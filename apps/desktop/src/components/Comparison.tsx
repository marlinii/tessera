import { api } from '../api';

/**
 * Photos side by side, the way an agent puts them up for a "which of these?"
 * question (spec §8.3 `show_comparison`). Full images, not thumbnails — the
 * whole point is looking closely.
 */
export function Comparison({
  photoIds,
  onSelect,
}: {
  photoIds: number[];
  onSelect: (id: number) => void;
}) {
  return (
    <div className="comparison">
      {photoIds.map((id, i) => (
        <figure key={id} className="compare-item">
          <img src={api.fileUrl(id)} alt="" onClick={() => onSelect(id)} />
          <figcaption>#{i + 1}</figcaption>
        </figure>
      ))}
    </div>
  );
}
