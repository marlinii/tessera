import { useCallback, useEffect, useState, type FormEvent } from 'react';

import { api } from '../api';
import type {
  Album,
  ContentLevel,
  MemoryLevel,
  OutgoingShare,
  Peer,
  PeerAuditEntry,
  Reached,
  RelayStatus,
  RemotePhoto,
  RemoteShare,
  ShareRole,
  SharingOverview,
} from '../types';

const ROLE: Record<ShareRole, string> = {
  view: 'can look',
  contribute: 'can add photos',
  admin: 'can manage',
};

const CONTENT: Record<ContentLevel, string> = {
  none: 'no pictures',
  thumbnails: 'previews',
  full: 'originals',
};

const MEMORY: Record<MemoryLevel, string> = {
  none: 'dates only',
  facts: 'dates and places',
  rich: 'places and descriptions',
};

function dials(s: { role: ShareRole; content: ContentLevel; memory: MemoryLevel }): string {
  return `${ROLE[s.role]} · ${CONTENT[s.content]} · ${MEMORY[s.memory]}`;
}

function short(key: string): string {
  return `${key.slice(0, 8)}…${key.slice(-4)}`;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function ago(ms: number): string {
  const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return new Date(ms).toLocaleString();
}

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`;
}

/** What the last turn of the relay loop did, in a sentence. */
function relaySummary(status: RelayStatus | null): string | null {
  if (!status) return null;
  if (status.running && status.at === undefined) return 'Syncing with the relay…';
  if (status.error) return status.error;
  const p = status.publish;
  const at = status.at ?? Date.now();
  const busy = status.running ? ' Syncing again now…' : '';
  if (!p) return busy.trim() || null;
  if (!p.ok) return `Could not reach the relay ${ago(at)}: ${p.error}.${busy}`;
  const r = p.report;
  const parts = [`${plural(r.albums, 'album')} kept there`];
  if (r.uploaded) parts.push(`${plural(r.uploaded, 'photo')} sent`);
  if (r.removed) parts.push(`${plural(r.removed, 'photo')} taken down`);
  if (r.withdrawn) parts.push(`${plural(r.withdrawn, 'share')} withdrawn`);
  if (r.rotated) parts.push(`keys changed on ${plural(r.rotated, 'album')}`);
  if (r.contributions) parts.push(`${plural(r.contributions, 'contribution')} collected`);
  return `Updated ${ago(at)}: ${parts.join(', ')}.${busy}`;
}

/** Said wherever an answer came from a relay rather than the peer itself. */
function OfflineNote({ peer, reached }: { peer: Peer; reached: Reached }) {
  if (!reached.offline) return null;
  return (
    <p className="share-offline">
      {peer.name} is offline. This is what they left on their relay
      {reached.synced_at ? `, collected ${ago(reached.synced_at)}` : ''}.
    </p>
  );
}

/**
 * The relay this library leaves its shares on, so peers can look through
 * them — and add to them — while this computer is off.
 */
function RelayCard({
  addr,
  status,
  onChanged,
}: {
  addr: string | null;
  status: RelayStatus | null;
  onChanged: () => void;
}) {
  const [text, setText] = useState(addr ?? '');
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  useEffect(() => setText(addr ?? ''), [addr]);

  const run = (p: Promise<unknown>): void => {
    setBusy(true);
    setFailed(null);
    p.then(onChanged)
      .catch((e) => setFailed(message(e)))
      .finally(() => setBusy(false));
  };
  const summary = relaySummary(status);

  return (
    <div className="relay-card">
      <div className="side-h">While this computer is off</div>
      <p className="share-note">
        A relay keeps what you share sealed, so peers can still look through it and add to it. The
        relay can read none of it — not the photos, not where they were taken, not the album
        names.
      </p>
      <form
        className="share-actions"
        onSubmit={(e) => {
          e.preventDefault();
          run(api.setRelay(text.trim() || null));
        }}
      >
        <input
          className="relay-addr"
          placeholder="Relay address (from tessera-relay)"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        <button type="submit" disabled={busy || text.trim() === (addr ?? '')}>
          {addr && !text.trim() ? 'Stop using' : 'Use'}
        </button>
        {addr ? (
          <button type="button" disabled={busy} onClick={() => run(api.syncRelay())}>
            {busy ? 'Syncing…' : 'Sync now'}
          </button>
        ) : null}
      </form>
      {failed ? <p className="share-failed">{failed}</p> : null}
      {addr && summary ? <p className="share-note">{summary}</p> : null}
      {!addr ? (
        <p className="share-note">
          No relay: peers see your shares only while this library is running.
        </p>
      ) : null}
    </div>
  );
}

/**
 * Making an invite, and watching for it to be used.
 *
 * The invite is the whole pairing ceremony: it goes to the other person by
 * whatever channel the owner trusts, and the first hub to redeem it is pinned.
 * So this shows it plainly, says how long it lasts, and says when it was used.
 */
function Invite({ peersBefore, onPaired }: { peersBefore: number; onPaired: () => void }) {
  const [invite, setInvite] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!invite) return undefined;
    // Pairing happens on the other hub's side; this one only finds out by
    // looking. Every few seconds is enough, and only while an invite is out.
    const timer = window.setInterval(() => {
      api
        .sharing()
        .then((s) => {
          if (s.peers.length > peersBefore) {
            setInvite(null);
            onPaired();
          }
        })
        .catch(() => undefined);
    }, 3000);
    return () => window.clearInterval(timer);
  }, [invite, peersBefore, onPaired]);

  if (!invite) {
    return (
      <div className="share-invite">
        <button
          onClick={() => {
            setFailed(null);
            api
              .createInvite()
              .then((r) => setInvite(r.invite))
              .catch((e) => setFailed(message(e)));
          }}
        >
          Invite a hub
        </button>
        {failed ? <span className="share-failed">{failed}</span> : null}
      </div>
    );
  }
  return (
    <div className="share-invite open">
      <p>
        Send this to the person you want to pair with, by a channel you trust. It works{' '}
        <strong>once</strong>, for <strong>ten minutes</strong>. Whoever uses it first becomes a
        peer — nobody sees anything until you share something with them.
      </p>
      <textarea readOnly value={invite} rows={4} onFocus={(e) => e.currentTarget.select()} />
      <div className="share-actions">
        <button
          onClick={() => {
            void navigator.clipboard?.writeText(invite).then(() => setCopied(true));
          }}
        >
          {copied ? 'Copied' : 'Copy'}
        </button>
        <button onClick={() => setInvite(null)}>Done</button>
        <span className="share-waiting">Waiting for it to be used…</span>
      </div>
    </div>
  );
}

function Join({ onPaired }: { onPaired: (peer: Peer) => void }) {
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  const submit = (e: FormEvent): void => {
    e.preventDefault();
    if (!text.trim()) return;
    setBusy(true);
    setFailed(null);
    api
      .pair(text.trim())
      .then((r) => {
        setText('');
        onPaired(r.peer);
      })
      .catch((err) => setFailed(message(err)))
      .finally(() => setBusy(false));
  };

  return (
    <form className="share-join" onSubmit={submit}>
      <textarea
        placeholder="Paste an invite from another hub"
        value={text}
        rows={2}
        onChange={(e) => setText(e.target.value)}
      />
      <div className="share-actions">
        <button type="submit" disabled={busy || !text.trim()}>
          {busy ? 'Pairing…' : 'Pair'}
        </button>
        {failed ? <span className="share-failed">{failed}</span> : null}
      </div>
    </form>
  );
}

/** Give a peer an album, on the three dials of spec §9.2. */
function NewShare({
  peer,
  albums,
  onShared,
}: {
  peer: Peer;
  albums: Album[];
  onShared: () => void;
}) {
  const [album, setAlbum] = useState<number | ''>('');
  const [role, setRole] = useState<ShareRole>('view');
  const [content, setContent] = useState<ContentLevel>('thumbnails');
  const [memory, setMemory] = useState<MemoryLevel>('none');
  const [failed, setFailed] = useState<string | null>(null);

  if (albums.length === 0) {
    return <p className="share-note">Make an album to share one.</p>;
  }
  return (
    <form
      className="share-new"
      onSubmit={(e) => {
        e.preventDefault();
        if (album === '') return;
        setFailed(null);
        api
          .shareAlbum({ album, peer: peer.id, role, content, memory })
          .then(() => {
            setAlbum('');
            onShared();
          })
          .catch((err) => setFailed(message(err)));
      }}
    >
      <select value={album} onChange={(e) => setAlbum(e.target.value ? Number(e.target.value) : '')}>
        <option value="">Share an album…</option>
        {albums.map((a) => (
          <option key={a.id} value={a.id}>
            {a.name}
          </option>
        ))}
      </select>
      <select value={role} onChange={(e) => setRole(e.target.value as ShareRole)}>
        <option value="view">{ROLE.view}</option>
        <option value="contribute">{ROLE.contribute}</option>
      </select>
      <select value={content} onChange={(e) => setContent(e.target.value as ContentLevel)}>
        {(['none', 'thumbnails', 'full'] as ContentLevel[]).map((c) => (
          <option key={c} value={c}>
            {CONTENT[c]}
          </option>
        ))}
      </select>
      <select value={memory} onChange={(e) => setMemory(e.target.value as MemoryLevel)}>
        {(['none', 'facts', 'rich'] as MemoryLevel[]).map((m) => (
          <option key={m} value={m}>
            {MEMORY[m]}
          </option>
        ))}
      </select>
      <button type="submit" disabled={album === ''}>
        Share
      </button>
      {failed ? <span className="share-failed">{failed}</span> : null}
    </form>
  );
}

/**
 * One of a peer's shares, opened: their photos, and adding ours. Says when
 * the photos came from the relay — unless the list of shares above it
 * already said so.
 */
function RemoteAlbum({
  peer,
  share,
  albums,
  saidOffline,
}: {
  peer: Peer;
  share: RemoteShare;
  albums: Album[];
  saidOffline: boolean;
}) {
  const [photos, setPhotos] = useState<RemotePhoto[] | null>(null);
  const [reached, setReached] = useState<Reached>({ offline: false });
  const [failed, setFailed] = useState<string | null>(null);
  const [from, setFrom] = useState<number | ''>('');
  const [sending, setSending] = useState<string | null>(null);

  const load = useCallback((): void => {
    setFailed(null);
    api
      .remotePhotos(peer.id, share.id)
      .then((r) => {
        setPhotos(r.photos);
        setReached(r);
      })
      .catch((e) => setFailed(message(e)));
  }, [peer.id, share.id]);

  useEffect(load, [load]);

  // Sending an album sends its photos one at a time, and says how far it got:
  // the other hub decides each one, and a revocation can land half-way.
  const send = async (): Promise<void> => {
    if (from === '') return;
    const { photo_ids } = await api.album(from);
    let sent = 0;
    let queued = 0;
    for (const id of photo_ids) {
      setSending(`Sending ${sent + queued + 1} of ${photo_ids.length}…`);
      try {
        const r = await api.contribute(peer.id, share.id, id);
        if (r.queued) queued += 1;
        else sent += 1;
      } catch (e) {
        setSending(null);
        setFailed(`Sent ${sent + queued} of ${photo_ids.length}, then: ${message(e)}`);
        load();
        return;
      }
    }
    // Left in the owner's inbox is not the same as added: say which.
    const done = [];
    if (sent) done.push(`Sent ${plural(sent, 'photo')}.`);
    if (queued) {
      done.push(
        `Left ${plural(queued, 'photo')} for ${peer.name} — added when they are next online, if the share still allows it.`,
      );
    }
    setSending(done.join(' ') || 'Nothing to send.');
    load();
  };

  return (
    <div className="remote-album">
      {saidOffline ? null : <OfflineNote peer={peer} reached={reached} />}
      {failed ? <p className="share-failed">{failed}</p> : null}
      {photos === null && !failed ? <p className="share-note">Asking {peer.name}…</p> : null}
      {photos && photos.length === 0 ? <p className="share-note">Nothing in it yet.</p> : null}
      {photos && photos.length > 0 ? (
        <div className="remote-grid">
          {photos.map((p) => (
            <figure key={p.photo} className="remote-photo">
              {share.content === 'none' ? (
                <div className="remote-blank">no pictures</div>
              ) : (
                <a
                  href={api.remotePhotoUrl(
                    peer.id,
                    share.id,
                    p.photo,
                    share.content === 'full' ? 'full' : 'thumb',
                  )}
                  target="_blank"
                  rel="noreferrer"
                >
                  <img
                    loading="lazy"
                    src={api.remotePhotoUrl(peer.id, share.id, p.photo, 'thumb')}
                    alt={p.caption ?? p.place ?? ''}
                  />
                </a>
              )}
              <figcaption>
                {p.taken_at ? new Date(p.taken_at).toLocaleDateString() : 'undated'}
                {p.place ? ` · ${p.place}` : ''}
                {p.caption ? <span className="remote-caption">{p.caption}</span> : null}
              </figcaption>
            </figure>
          ))}
        </div>
      ) : null}
      {share.role !== 'view' ? (
        <div className="share-actions">
          <select value={from} onChange={(e) => setFrom(e.target.value ? Number(e.target.value) : '')}>
            <option value="">Send photos from one of your albums…</option>
            {albums.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
          </select>
          <button disabled={from === '' || (sending?.startsWith('Sending') ?? false)} onClick={() => void send()}>
            Send
          </button>
          {sending ? <span className="share-note">{sending}</span> : null}
        </div>
      ) : null}
    </div>
  );
}

function PeerCard({
  peer,
  shares,
  albums,
  onChanged,
}: {
  peer: Peer;
  shares: OutgoingShare[];
  albums: Album[];
  onChanged: () => void;
}) {
  const [incoming, setIncoming] = useState<RemoteShare[] | null>(null);
  const [reached, setReached] = useState<Reached>({ offline: false });
  const [incomingFailed, setIncomingFailed] = useState<string | null>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [audit, setAudit] = useState<PeerAuditEntry[] | null>(null);

  const live = shares.filter((s) => s.revoked_at === null);
  const revoked = shares.filter((s) => s.revoked_at !== null);

  return (
    <div className="peer">
      <div className="peer-head">
        <span className="peer-name">{peer.name}</span>
        <code className="peer-key" title={peer.endpoint}>
          {short(peer.endpoint)}
        </code>
        <button
          className="peer-unpair"
          onClick={() => {
            if (
              window.confirm(
                `Unpair ${peer.name}? Everything you share with them stops at once. What they already received stays with them.`,
              )
            ) {
              api.unpair(peer.id).then(onChanged).catch(() => undefined);
            }
          }}
        >
          Unpair
        </button>
      </div>

      <div className="side-h">You share with {peer.name}</div>
      {live.length === 0 ? <p className="share-note">Nothing yet.</p> : null}
      {live.map((s) => (
        <div className="share-row" key={s.id}>
          <span className="share-album">{s.album_name ?? `Album ${s.album}`}</span>
          <span className="share-dials">{dials(s)}</span>
          <button
            onClick={() => {
              api.revokeShare(s.id).then(onChanged).catch(() => undefined);
            }}
          >
            Stop sharing
          </button>
        </div>
      ))}
      {revoked.length > 0 ? (
        <p className="share-note">
          Stopped: {revoked.map((s) => s.album_name ?? `Album ${s.album}`).join(', ')}. What was
          already received stays with them.
        </p>
      ) : null}
      <NewShare peer={peer} albums={albums} onShared={onChanged} />

      <div className="side-h">{peer.name} shares with you</div>
      {incoming === null ? (
        <div className="share-actions">
          <button
            onClick={() => {
              setIncomingFailed(null);
              api
                .remoteShares(peer.id)
                .then((r) => {
                  setIncoming(r.shares);
                  setReached(r);
                })
                .catch((e) => setIncomingFailed(message(e)));
            }}
          >
            Ask {peer.name}
          </button>
          {incomingFailed ? <span className="share-failed">{incomingFailed}</span> : null}
        </div>
      ) : incoming.length === 0 ? (
        <>
          <OfflineNote peer={peer} reached={reached} />
          <p className="share-note">Nothing.</p>
        </>
      ) : (
        incoming.map((s, i) => (
          <div key={s.id} className="share-incoming">
            {i === 0 ? <OfflineNote peer={peer} reached={reached} /> : null}
            <div className="share-row">
              <span className="share-album">{s.album ?? 'An album'}</span>
              <span className="share-dials">
                {s.photos} photo{s.photos === 1 ? '' : 's'} · {dials(s)}
              </span>
              <button onClick={() => setOpen(open === s.id ? null : s.id)}>
                {open === s.id ? 'Close' : 'Open'}
              </button>
            </div>
            {open === s.id ? <RemoteAlbum peer={peer} share={s} albums={albums} saidOffline={reached.offline} /> : null}
          </div>
        ))
      )}

      <div className="side-h">What {peer.name} has asked</div>
      {audit === null ? (
        <button
          onClick={() => {
            api
              .peerAudit(peer.id)
              .then((r) => setAudit(r.entries))
              .catch(() => undefined);
          }}
        >
          Show
        </button>
      ) : audit.length === 0 ? (
        <p className="share-note">Nothing yet.</p>
      ) : (
        <table className="audit">
          <tbody>
            {audit.map((e) => (
              <tr key={e.id} className={e.allowed ? '' : 'denied'}>
                <td>{new Date(e.created_at).toLocaleString()}</td>
                <td>
                  <code>{e.request}</code>
                </td>
                <td className="args">{e.detail}</td>
                <td>{e.allowed ? 'answered' : 'refused'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

/**
 * Sharing between hubs (spec §9.2–§9.3).
 *
 * Nothing leaves this library unless it is shared here, with one named peer,
 * on three dials the owner sets — and what is in a vault or marked sensitive
 * never leaves at all.
 */
export function Sharing() {
  const [overview, setOverview] = useState<SharingOverview | null>(null);
  const [albums, setAlbums] = useState<Album[]>([]);
  const [failed, setFailed] = useState<string | null>(null);

  const load = useCallback((): void => {
    api
      .sharing()
      .then((o) => {
        setOverview(o);
        setFailed(null);
      })
      .catch((e) => setFailed(message(e)));
    api
      .albums()
      .then(setAlbums)
      .catch(() => undefined);
  }, []);

  useEffect(load, [load]);

  if (failed) return <p className="share-failed">{failed}</p>;
  if (!overview) return null;
  if (!overview.hub) {
    return (
      <p className="empty">
        Sharing is not running on this library. It needs the network at start-up; the daemon's
        log says why it could not start. Everything else works as usual.
      </p>
    );
  }

  return (
    <div className="sharing">
      <div className="hub-card">
        <div>
          This library is <strong>{overview.hub.name}</strong>
          <code className="peer-key" title={overview.hub.id}>
            {short(overview.hub.id)}
          </code>
        </div>
        <p className="share-note">
          Peers know this hub by its key, not its name. Vaulted and sensitive photos never leave it,
          whatever you share; faces never travel.
        </p>
        <Invite peersBefore={overview.peers.length} onPaired={load} />
        <Join onPaired={load} />
        <RelayCard addr={overview.relay.addr} status={overview.relay.status} onChanged={load} />
      </div>

      {overview.peers.length === 0 ? (
        <p className="empty">No peers yet. Invite a hub, or paste an invite from one.</p>
      ) : (
        overview.peers.map((p) => (
          <PeerCard
            key={p.id}
            peer={p}
            albums={albums}
            shares={overview.shares.filter((s) => s.peer === p.id)}
            onChanged={load}
          />
        ))
      )}
    </div>
  );
}
