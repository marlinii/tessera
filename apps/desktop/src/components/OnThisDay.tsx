import { useEffect, useState } from 'react';

import { api } from '../api';
import type { PhotoSummary } from '../types';

/** Today as the viewer's calendar has it — not the daemon's UTC date. */
function today(): string {
  const d = new Date();
  const pad = (n: number): string => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/**
 * "On this day" (spec §10.4): what was photographed on today's date in
 * earlier years, one row a year, the best-looking first. Says nothing at
 * all when there is nothing — an empty memory is not worth a heading.
 */
export function OnThisDay({ onSelect }: { onSelect: (id: number) => void }) {
  const [years, setYears] = useState<{ year: number; photos: PhotoSummary[] }[] | null>(null);

  useEffect(() => {
    api
      .onThisDay(today())
      .then((r) => setYears(r.years))
      .catch(() => setYears([]));
  }, []);

  if (!years || years.length === 0) return null;
  const now = new Date().getFullYear();
  return (
    <section className="onthisday">
      <h3>On this day</h3>
      {years.map(({ year, photos }) => (
        <div className="otd-year" key={year}>
          <div className="otd-when">
            {now - year === 1 ? 'A year ago' : `${now - year} years ago`}
            <span>{year}</span>
          </div>
          <div className="otd-strip">
            {photos.map((p) => (
              <button
                key={p.id}
                className="otd-tile"
                onClick={() => onSelect(p.id)}
                title={p.group_size && p.group_size > 1 ? `${p.group_size} frames` : undefined}
              >
                <img src={api.thumbUrl(p.id)} alt="" loading="lazy" />
                {p.group_size && p.group_size > 1 ? <span className="otd-burst">{p.group_size}</span> : null}
              </button>
            ))}
          </div>
        </div>
      ))}
    </section>
  );
}
