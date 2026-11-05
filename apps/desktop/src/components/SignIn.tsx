import { useEffect, useState, type ReactNode } from 'react';

import { Unlock } from './Security';

const BASE: string = import.meta.env.VITE_TESSERA_API ?? '';

/** Said whenever any request comes back "not signed in". */
const SIGNED_OUT = 'tessera:signed-out';

// Every request the app makes goes through `fetch`; one that comes back
// 401 means the sign-in is gone (signed out, or the token was replaced),
// and the app locks rather than showing a screen of errors.
const plainFetch = window.fetch.bind(window);
window.fetch = async (...args: Parameters<typeof fetch>) => {
  const res = await plainFetch(...args);
  if (res.status === 401) window.dispatchEvent(new Event(SIGNED_OUT));
  return res;
};

async function signIn(body: { code: string } | { token: string }): Promise<boolean> {
  const res = await plainFetch(`${BASE}/api/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
  return res.ok;
}

type State = 'checking' | 'in' | 'out' | 'locked';

/**
 * The lock in front of the app (see the daemon's `login`). A library opens
 * only for its owner: the launcher opens `/login#<code>` with a one-time
 * code, spent here for a cookie no script can read; the code is then taken
 * out of the address bar and the history. Without one, this says how to
 * sign in — and takes the token, pasted, for a daemon run by hand.
 */
export function SignIn({ children }: { children: ReactNode }) {
  const [state, setState] = useState<State>('checking');
  const [note, setNote] = useState<string | null>(null);
  const [token, setToken] = useState('');
  const [why, setWhy] = useState<string | null>(null);

  useEffect(() => {
    const out = (): void => setState('out');
    window.addEventListener(SIGNED_OUT, out);
    const start = async (): Promise<void> => {
      if (window.location.pathname === '/login') {
        const code = window.location.hash.replace(/^#/, '');
        // Out of the address bar and the history before anything else.
        window.history.replaceState(null, '', '/');
        if (code && (await signIn({ code }))) {
          await session();
          return;
        }
        setNote('That sign-in link was used already. Open Tessera again to get a new one.');
      }
      await session();
    };
    // Signed in — and the library open, or locked until its words are typed.
    const session = async (): Promise<void> => {
      const res = await plainFetch(`${BASE}/api/session`);
      if (!res.ok) {
        setState('out');
        return;
      }
      const body = (await res.json().catch(() => ({}))) as { locked?: boolean; why?: string };
      if (body.locked) {
        setWhy(body.why ?? null);
        setState('locked');
      } else {
        setState('in');
      }
    };
    start().catch(() => setState('out'));
    return () => window.removeEventListener(SIGNED_OUT, out);
  }, []);

  if (state === 'checking') return null;
  if (state === 'in') return <>{children}</>;
  if (state === 'locked') return <Unlock why={why} />;
  return (
    <main className="signin">
      <h1>Tessera is locked</h1>
      <p>
        This library opens only for its owner. Open Tessera from your apps menu, or run <code>tessera open</code>{' '}
        in a terminal, and it signs this browser in.
      </p>
      {note ? <p className="signin-note">{note}</p> : null}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setNote(null);
          signIn({ token: token.trim() })
            .then((ok) => {
              if (ok) {
                setToken('');
                setState('in');
                window.location.reload();
              } else {
                setNote('That is not this library’s token.');
              }
            })
            .catch(() => setNote('Tessera did not answer.'));
        }}
      >
        <label>
          <span>
            Or paste the token from <code>api.token</code> in the library’s folder:
          </span>
          <input
            type="password"
            autoComplete="off"
            value={token}
            onChange={(e) => setToken(e.target.value)}
          />
        </label>
        <button type="submit" disabled={token.trim() === ''}>
          Sign in
        </button>
      </form>
    </main>
  );
}
