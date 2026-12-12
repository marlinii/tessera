import { useCallback, useEffect, useRef, useState } from 'react';

import { api } from '../api';
import type { PairedPhone, PhoneInvite, PhoneList } from '../types';

function size(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

function when(ms: number | null): string {
  if (ms === null) return 'not yet';
  const ago = Date.now() - ms;
  if (ago < 60_000) return 'just now';
  if (ago < 3_600_000) return `${Math.round(ago / 60_000)} min ago`;
  if (ago < 86_400_000) return `${Math.round(ago / 3_600_000)} h ago`;
  return new Date(ms).toLocaleDateString();
}

/**
 * The owner's phones (spec §5.3): pair one by scanning a QR code with the
 * Tessera app, see what each has sent, unpair one.
 */
export function Phones() {
  const [phones, setPhones] = useState<PairedPhone[] | null>(null);
  const [reachable, setReachable] = useState(true);
  const [door, setDoor] = useState<Pick<PhoneList, 'port' | 'firewall' | 'let_in'>>({});
  const [invite, setInvite] = useState<PhoneInvite | null>(null);
  const [until, setUntil] = useState<number>(0);
  const [paired, setPaired] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // The phones there were when the invite was shown: one that is not among
  // them scanned it.
  const before = useRef<Set<number> | null>(null);

  const load = useCallback((): void => {
    api
      .phones()
      .then((r) => {
        setPhones(r.phones);
        setReachable(r.reachable);
        setDoor({ port: r.port, firewall: r.firewall, let_in: r.let_in });
        const fresh = before.current && r.phones.find((p) => !before.current?.has(p.id));
        if (fresh) {
          before.current = null;
          setPaired(fresh.name);
          setInvite(null);
        }
      })
      .catch((e: Error) => setError(e.message));
  }, []);

  useEffect(load, [load]);

  // While an invite is up, look for the phone that scans it.
  useEffect(() => {
    if (!invite) return;
    const timer = window.setInterval(() => {
      if (Date.now() > until) {
        setInvite(null);
        return;
      }
      load();
    }, 3000);
    return () => window.clearInterval(timer);
  }, [invite, until, load]);

  const makeInvite = (): void => {
    setBusy(true);
    setError(null);
    setPaired(null);
    api
      .phoneInvite()
      .then((i) => {
        before.current = new Set((phones ?? []).map((p) => p.id));
        setInvite(i);
        setUntil(Date.now() + i.minutes * 60_000);
      })
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };

  const unpair = (p: PairedPhone): void => {
    if (
      !window.confirm(
        `Unpair ${p.name}? It will send no more photos. The ${p.photos} it sent stay in the library.`,
      )
    )
      return;
    api
      .unpairPhone(p.id)
      .then(load)
      .catch((e: Error) => setError(e.message));
  };

  return (
    <div className="phones">
      <p className="phones-lead">
        The Tessera app on your phone sends the photos you take to this library — only the new ones,
        the originals byte for byte, on Wi-Fi while it charges unless you tell it otherwise. It
        finds this computer at home directly, and away the same way your sharing does: no one
        else&apos;s server in between.
      </p>

      {!reachable ? (
        <p className="phones-warn">
          Phones reach the library through its network connection, which is not running right now.
          Restart Tessera with the network available to pair or hear from a phone.
        </p>
      ) : null}
      {error ? <p className="phones-warn">{error}</p> : null}
      {paired ? <p className="phones-ok">Paired: {paired}. Its new photos will start arriving.</p> : null}

      <section>
        <h3>Pair a phone</h3>
        {invite ? (
          <div className="phones-invite">
            <figure className="share-qr">
              <img
                src={`data:image/svg+xml;utf8,${encodeURIComponent(invite.qr_svg)}`}
                alt="The phone invite as a QR code"
                width={220}
                height={220}
              />
            </figure>
            <div>
              <p>
                Open the Tessera app on your phone and scan this. It works once, for {invite.minutes}{' '}
                minutes.
              </p>
              <p className="phones-muted">Or paste this into the app:</p>
              <textarea className="phones-text" readOnly value={invite.invite} rows={4} />
              {door.port ? (
                <p className="phones-muted">
                  {door.firewall
                    ? `This computer's firewall (${door.firewall}) is on. If the phone cannot pair, let UDP port ${door.port} in`
                    : `If the phone cannot pair, check that this computer's firewall lets UDP port ${door.port} in from your network`}
                  {door.let_in ? (
                    <>
                      : <code>{door.let_in}</code>
                    </>
                  ) : (
                    '.'
                  )}
                </p>
              ) : null}
              <p>
                <button
                  onClick={() => {
                    before.current = null;
                    setInvite(null);
                  }}
                >
                  Done
                </button>
              </p>
            </div>
          </div>
        ) : (
          <button onClick={makeInvite} disabled={busy || !reachable}>
            {busy ? 'Making an invite…' : 'Show a pairing code'}
          </button>
        )}
      </section>

      <section>
        <h3>Your phones</h3>
        {phones === null ? (
          <p className="phones-muted">Loading…</p>
        ) : phones.length === 0 ? (
          <p className="phones-muted">No phone is paired yet.</p>
        ) : (
          <ul className="phones-list">
            {phones.map((p) => (
              <li key={p.id}>
                <div>
                  <strong>{p.name}</strong>
                  {p.model && p.model !== p.name ? <span className="phones-muted"> · {p.model}</span> : null}
                </div>
                <div className="phones-muted">
                  {p.photos} photo{p.photos === 1 ? '' : 's'} sent ({size(p.bytes)}) · last heard from{' '}
                  {when(p.last_seen)}
                </div>
                <button className="phones-unpair" onClick={() => unpair(p)}>
                  Unpair
                </button>
              </li>
            ))}
          </ul>
        )}
        <p className="phones-muted">
          What your phones send is kept with the library, in its <code>phones</code> folder —
          encrypted, when the library is. Deleting a photo here does not make the phone send it
          again.
        </p>
      </section>
    </div>
  );
}
