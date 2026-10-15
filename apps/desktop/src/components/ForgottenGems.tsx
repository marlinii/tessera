import { useEffect, useState } from 'react';

import { api } from '../api';
import type { Gem } from '../types';

/** Today as the viewer's calendar has it — not the daemon's UTC date. */
function today(): string {
  const d = new Date();
  const pad = (n: number): string => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** Why a gem is one, in a few words: where it was, or who, or when. */
function why(g: Gem): string {
  const year = g.photo.taken_at ? new Date(g.photo.taken_at).getUTCFullYear() : null;
  const parts = [g.occasion ?? (g.people ? 'People' : null), year].filter((p) => p !== null);
  return parts.join(' · ');
}

/**
 * "Forgotten gems" (spec §10.4): good photographs from more than a year ago
 * that have never been opened here, the ones from a trip or gathering or
 * with people in them first. Opening one takes it off the list. Says
 * nothing when there is nothing.
 */
export function ForgottenGems({ onSelect }: { onSelect: (id: number) => void }) {
  const [gems, setGems] = useState<Gem[] | null>(null);

  useEffect(() => {
    api
      .forgottenGems(today())
      .then((r) => setGems(r.gems))
      .catch(() => setGems([]));
  }, []);

  if (!gems || gems.length === 0) return null;
  return (
    <section className="onthisday gems">
      <h3>Forgotten gems</h3>
      <p className="gems-note">Good photographs you have not opened here, from more than a year ago.</p>
      <div className="otd-strip">
        {gems.map((g) => (
          <button key={g.photo.id} className="otd-tile gem-tile" onClick={() => onSelect(g.photo.id)}>
            <img src={api.thumbUrl(g.photo.id)} alt="" loading="lazy" />
            <span className="gem-why">{why(g)}</span>
          </button>
        ))}
      </div>
    </section>
  );
}
