import { useEffect, useState } from 'react';

import { api } from '../api';
import { href } from '../route';
import type { SecurityStatus } from '../types';
import { Link } from './Link';

function when(ms: number): string {
  return new Date(ms).toLocaleDateString(undefined, { dateStyle: 'long' });
}

/**
 * Until the owner has written the recovery words down, every screen says so:
 * a library whose keychain loses its key opens with nothing else.
 */
export function WordsReminder() {
  const [status, setStatus] = useState<SecurityStatus | null>(null);
  useEffect(() => {
    api
      .security()
      .then(setStatus)
      .catch(() => undefined);
  }, []);
  if (!status) return null;
  if (!status.encrypted && status.note) {
    return (
      <p className="security-banner warn">
        ⚠ {status.note} <Link to={href({ kind: 'security' })}>Security</Link>
      </p>
    );
  }
  if (!status.encrypted || status.words_confirmed !== null) return null;
  return (
    <p className="security-banner">
      🔐 Your library is encrypted. Write down its recovery words — they are the only way to open it from a
      backup, on another computer, or if this one’s keychain loses its key.{' '}
      <Link to={href({ kind: 'security' })}>Show them</Link>
    </p>
  );
}

/**
 * Security: the library encrypted under a key the keychain keeps, and its
 * recovery words — shown here, to the owner, and confirmed written down by
 * typing three of them back.
 */
export function Security() {
  const [status, setStatus] = useState<SecurityStatus | null>(null);
  const [words, setWords] = useState<{ words: string[]; check: number[] } | null>(null);
  const [typed, setTyped] = useState<Record<number, string>>({});
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api
      .security()
      .then(setStatus)
      .catch((e: Error) => setError(e.message));
  }, []);

  if (!status) return <p className="empty">{error ?? 'Loading…'}</p>;

  const show = (): void => {
    setError(null);
    api
      .recoveryWords()
      .then((w) => {
        setWords(w);
        setTyped({});
      })
      .catch((e: Error) => setError(e.message));
  };
  const confirm = (): void => {
    setError(null);
    api
      .confirmWords(typed)
      .then((s) => {
        setStatus(s);
        setWords(null);
        setTyped({});
      })
      .catch((e: Error) => setError(e.message));
  };

  return (
    <div className="security">
      {status.encrypted ? (
        <div className="faces-state on">
          <strong>Your library is encrypted.</strong> Everything Tessera knows — captions, places, names, albums,
          shares, what agents asked — is in a database encrypted under a key kept in {status.key_place}.{' '}
          {status.thumbnails_sealed ? 'Thumbnails are encrypted too. ' : ''}A copy of the library’s folder, wherever
          it ends up, can be opened only with its recovery words.
          {status.note ? <p className="faces-carry">{status.note}</p> : null}
        </div>
      ) : (
        <div className="faces-state paused">
          <strong>Your library is not encrypted.</strong> {status.note ?? ''}
        </div>
      )}

      {status.encrypted ? (
        <section className="security-words">
          <h3>Recovery words</h3>
          <p>
            24 words that are your library’s key. With them, it opens from any backup ever made of it, on another
            computer, or here if the keychain loses its key. Without them, none of that can be done — not by you,
            and not by anyone. Write them on paper and keep it somewhere safe; anyone holding them and a copy of
            the library can read it.
          </p>
          {status.words_confirmed !== null ? (
            <p className="faces-done">You confirmed you wrote them down on {when(status.words_confirmed)}.</p>
          ) : null}
          {words ? (
            <>
              <ol className="words">
                {words.words.map((w, i) => (
                  <li key={i}>{w}</li>
                ))}
              </ol>
              <p>Written down? Type these three back from what you wrote:</p>
              <div className="words-check">
                {words.check.map((i) => (
                  <label key={i}>
                    Word {i + 1}{' '}
                    <input
                      autoComplete="off"
                      spellCheck={false}
                      value={typed[i] ?? ''}
                      onChange={(e) => setTyped({ ...typed, [i]: e.target.value })}
                    />
                  </label>
                ))}
              </div>
              <button
                type="button"
                disabled={words.check.some((i) => (typed[i] ?? '').trim() === '')}
                onClick={confirm}
              >
                I wrote them down
              </button>{' '}
              <button type="button" onClick={() => setWords(null)}>
                Hide them
              </button>
            </>
          ) : (
            <button type="button" onClick={show}>
              Show the recovery words
            </button>
          )}
        </section>
      ) : null}

      {error ? <p className="faces-error">{error}</p> : null}

      <section className="security-words">
        <h3>Faces</h3>
        <p>
          Face templates are sealed again inside the encrypted library, under a key of their own kept in{' '}
          {status.face_key_place ?? 'the system keychain'}. It has no recovery words: turning faces off destroys it,
          so not even a backup opened with your words gives up a face template made before. A library restored
          from a backup finds faces again; the names you gave people are kept.
        </p>
      </section>
    </div>
  );
}

/**
 * A library whose key is not here — restored from a backup, moved from
 * another computer, or a keychain that lost it — opens with its words.
 */
export function Unlock({ why }: { why: string | null }) {
  const [words, setWords] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <main className="signin">
      <h1>Your library is locked</h1>
      <p>
        Tessera cannot open it without its recovery words{why ? `: ${why}` : ''}. Type the 24 words — in any case,
        numbered or not; the first four letters of each are enough.
      </p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setBusy(true);
          setError(null);
          fetch('/api/unlock', {
            method: 'POST',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify({ words }),
          })
            .then(async (res) => {
              const body = (await res.json().catch(() => ({}))) as { error?: string };
              if (!res.ok) throw new Error(body.error ?? 'Tessera did not answer.');
              setWords('');
              // The library opens in full on the same address: wait for it.
              const ready = async (): Promise<void> => {
                for (let i = 0; i < 120; i++) {
                  await new Promise((r) => setTimeout(r, 500));
                  const health = await fetch('/api/health')
                    .then((r) => r.json() as Promise<{ status?: string }>)
                    .catch(() => null);
                  if (health?.status === 'ok') break;
                }
                window.location.reload();
              };
              return ready();
            })
            .catch((err: Error) => {
              setError(err.message);
              setBusy(false);
            });
        }}
      >
        <label>
          <span>Recovery words:</span>
          <textarea
            rows={5}
            autoComplete="off"
            spellCheck={false}
            value={words}
            onChange={(e) => setWords(e.target.value)}
          />
        </label>
        <button type="submit" disabled={busy || words.trim() === ''}>
          {busy ? 'Opening…' : 'Open the library'}
        </button>
        {error ? <p className="signin-note">{error}</p> : null}
      </form>
    </main>
  );
}
