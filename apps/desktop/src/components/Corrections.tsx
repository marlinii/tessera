import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import type { Correction } from '../types';

function parse(json: string | null): Record<string, unknown> {
  if (!json) return {};
  try {
    return JSON.parse(json) as Record<string, unknown>;
  } catch {
    return {};
  }
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v): v is string => typeof v === 'string') : [];
}

function text(value: unknown): string | null {
  return typeof value === 'string' ? value : null;
}

/** What a correction says, in the words the owner would have used. */
function sentence(c: Correction): { subject: string; said: string } {
  const after = parse(c.after_json);
  const before = parse(c.before_json);
  const [kind, key] = [c.target.slice(0, c.target.indexOf(':')), c.target.slice(c.target.indexOf(':') + 1)];

  switch (kind) {
    case 'asset-photo': {
      const assets = strings(after.assets);
      return {
        subject: `Photo #${key}`,
        said: assets.length > 0 ? `is of ${assets.join(', ')}` : 'is of nothing the library named',
      };
    }
    case 'asset':
      return { subject: `“${key}”`, said: `is really “${text(after.label) ?? '?'}”` };
    case 'place':
      return { subject: `The place “${key}”`, said: `is called “${text(after.label) ?? '?'}”` };
    case 'event': {
      const when = Number(key);
      const day = Number.isFinite(when) ? new Date(when).toLocaleDateString() : key;
      return { subject: `The event of ${day}`, said: `is “${text(after.title) ?? '?'}”` };
    }
    case 'person':
      return {
        subject: text(before.name) ? `“${text(before.name)}”` : `Person ${key}`,
        said:
          typeof after.merged_into === 'number'
            ? `is the same person as ${text(after.name) ?? '?'} (merged)`
            : `is ${text(after.name) ?? '?'}`,
      };
    case 'faces': {
      const n = Array.isArray(after.confirmed) ? after.confirmed.length : 0;
      return {
        subject: `${n} ${n === 1 ? 'face' : 'faces'}`,
        said: `are ${text(after.name) ?? `person ${key}`} — confirmed`,
      };
    }
    case 'face':
      return {
        subject: `A face filed under ${text(before.name) ?? `person ${String(before.cluster ?? '?')}`}`,
        said: 'is not them',
      };
    case 'suggestion':
      return after.dismissed === true
        ? { subject: `The suggestion “${text(after.title) ?? key}”`, said: 'is not wanted' }
        : {
            subject: `The suggestion “${text(after.title) ?? key}”`,
            said: 'is taken — its album made (undoing takes its photos back out)',
          };
    case 'rescue':
      return after.dismissed === true
        ? { subject: `The photo in screenshot #${key}`, said: 'is not a photo worth keeping' }
        : {
            subject: `The photo in screenshot #${key}`,
            said: `is kept, as photo #${String(after.photo ?? '?')} (undoing moves it to the trash)`,
          };
    case 'sensitivity': {
      const word: Record<string, string> = {
        'public-ish': 'not sensitive',
        personal: 'personal',
        sensitive: 'sensitive — held back from every share',
      };
      const tier = text(after.tier) ?? '?';
      return { subject: `Photo #${key}`, said: `is ${word[tier] ?? tier}` };
    }
    default:
      return { subject: c.target, said: c.after_json ?? '' };
  }
}

/**
 * Everything the owner has told the library, and the way to take it back.
 *
 * Corrections outlive every rebuild by design — that is what makes them worth
 * saying. It also means a wrong one outlives every rebuild, and until now the
 * only way to answer a mistake was to make another correction on top of it,
 * with both of them on the record for good.
 *
 * Withdrawing one is not a second correction: the remaining ones are folded
 * from scratch, so what comes back is what the library read for itself.
 */
export function Corrections({ onChanged }: { onChanged: () => void }) {
  const [corrections, setCorrections] = useState<Correction[] | null>(null);
  const [undoing, setUndoing] = useState<number | null>(null);

  const load = useCallback((): void => {
    api
      .corrections(200)
      .then((r) => setCorrections(r.corrections))
      .catch(() => setCorrections([]));
  }, []);

  useEffect(load, [load]);

  const undo = (id: number): void => {
    setUndoing(id);
    api
      .undoCorrection(id)
      .then(() => {
        load();
        onChanged();
      })
      .catch(() => undefined)
      .finally(() => setUndoing(null));
  };

  if (corrections === null) return <div className="empty">Loading…</div>;
  if (corrections.length === 0) {
    return (
      <div className="empty">
        Nothing corrected yet. What you tell the library about a photo, a place or a thing is
        kept here, and outlives every later rebuild.
      </div>
    );
  }
  return (
    <div className="corrections">
      {corrections.map((c) => {
        const { subject, said } = sentence(c);
        return (
          <div className="correction" key={c.id}>
            <div className="correction-what">
              <span className="correction-subject">{subject}</span> {said}
            </div>
            <div className="correction-who">
              {c.user === 'owner' ? 'you' : c.user ?? 'unknown'} ·{' '}
              {new Date(c.created_at).toLocaleString()}
            </div>
            <button
              className="correction-undo"
              disabled={undoing === c.id}
              onClick={() => undo(c.id)}
              title="Withdraw this — the library goes back to what it read for itself"
            >
              {undoing === c.id ? 'undoing…' : 'undo'}
            </button>
          </div>
        );
      })}
    </div>
  );
}
