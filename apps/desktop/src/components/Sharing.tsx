import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';

import { api } from '../api';
import { href } from '../route';
import { ShareAgreement, useFaces } from './Faces';
import { Link } from './Link';
import type {
  Album,
  Kept,
  NamedPerson,
  PeopleNote,
  OwnedSpace,
  ContentLevel,
  MemoryLevel,
  OutgoingShare,
  Peer,
  PeerAuditEntry,
  Reached,
  RelayStatus,
  RefusedRemoval,
  RemotePhoto,
  RemoteShare,
  Story,
  StoryKind,
  Scope,
  Selection,
  ShareRole,
  SharingOverview,
  SourceFolder,
  Vault,
} from '../types';

const ROLE: Record<ShareRole, string> = {
  view: 'can look',
  contribute: 'can add photos',
  curate: 'can add and remove photos',
  admin: 'can manage',
};

/** What a space's member may be: a share, or one of two collaborations. */
const MEMBER_ROLES: ShareRole[] = ['view', 'contribute', 'curate'];

function memberRole(role: ShareRole): string {
  return `${role === 'view' ? 'Share' : 'Collaboration'} — ${ROLE[role]}`;
}

const SPACE_HINT =
  'A space is one of your albums that several peers see. Everyone in it sees every photo in it — yours, and whatever members add — at the same picture and memory settings. Each member is a share (can look) or a collaboration (can add photos and take out their own, or add and remove any). Members see each other by the names their hubs paired under, and who added each photo. A space can be of someone you have named — a reel of Grandpa from everyone’s photos: it then also holds every photo you have confirmed shows them. Removing takes a photo out of the space, never out of your library; a removal asked for while you are offline happens when you are next online.';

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

const LOCATION_HINT =
  'Phones write the exact spot a photo was taken into the file — to a few metres. Tessera takes it out of every original it sends, since a share tells at most the town. Tick this to send originals with it: anyone who has them can see where each was taken, and so can anyone they pass them to.';

const KEPT_LOCATION_NOTE =
  '📍 The originals go with the exact spot each was taken — closer than any town. Whoever has them can see it, and so can anyone they pass them to.';

const IMAGE_RIGHTS_NOTE =
  'In some places — France, Germany, Quebec among them — showing photos of someone to others needs their consent. If someone in these photos would mind, ask them first.';

const AGENTS_HINT =
  'Let their AI agents search this share by place, date and description — only what the memory setting already lets them read — and, when the share carries pictures, look at a photo’s preview (never the original). Answered by this hub while it is running; every question and every look is shown under what they have asked.';

function dials(s: {
  role: ShareRole;
  content: ContentLevel;
  memory: MemoryLevel;
  space?: unknown;
}): string {
  const role = s.space ? memberRole(s.role) : ROLE[s.role];
  return `${role} · ${CONTENT[s.content]} · ${MEMORY[s.memory]}`;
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

/**
 * A peer's audit as the owner reads it: a run of the same request is one
 * line — opening an album fetches every preview, and a hub retrying asks
 * the same thing over and over. Fetches through one share run together
 * whichever photo they were for, and say what was sent; anything else runs
 * together only when the answer was the same too. The log keeps every
 * request; this only decides what a row is.
 */
type AuditRow = { first: PeerAuditEntry; entries: PeerAuditEntry[] };

/** Fetches further apart than this are separate visits. */
const VISIT_GAP_MS = 2 * 60_000;

function auditRows(entries: PeerAuditEntry[]): AuditRow[] {
  const rows: AuditRow[] = [];
  for (const e of entries) {
    const last = rows[rows.length - 1];
    const prev = last?.entries[last.entries.length - 1];
    if (
      last &&
      prev &&
      e.request === prev.request &&
      (e.request === 'fetch' || e.detail === prev.detail) &&
      e.share === prev.share &&
      e.allowed === prev.allowed &&
      Math.abs(prev.created_at - e.created_at) <= VISIT_GAP_MS
    ) {
      last.entries.push(e);
    } else {
      rows.push({ first: e, entries: [e] });
    }
  }
  return rows;
}

function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** What a run of fetches sent: "24 previews, 1 original · 3.1 MB". */
function fetchSummary(entries: PeerAuditEntry[]): string {
  if (!entries[0].allowed) return `${entries.length} refused — ${entries[0].detail}`;
  let previews = 0;
  let originals = 0;
  let total = 0;
  for (const e of entries) {
    const m = /(Thumb|Full) \((\d+) bytes\)/.exec(e.detail);
    if (!m) continue;
    if (m[1] === 'Thumb') previews += 1;
    else originals += 1;
    total += Number(m[2]);
  }
  const parts = [
    previews ? plural(previews, 'preview') : '',
    originals ? plural(originals, 'original') : '',
  ].filter(Boolean);
  return `${parts.join(', ')} · ${bytes(total)}`;
}

function AuditTable({ entries }: { entries: PeerAuditEntry[] }) {
  const [open, setOpen] = useState<number | null>(null);
  return (
    <table className="audit">
      <tbody>
        {auditRows(entries).flatMap(({ first, entries: run }) => {
          const many = run.length > 1;
          const last = run[run.length - 1];
          const row = (
            <tr key={first.id} className={first.allowed ? '' : 'denied'}>
              <td>
                {new Date(last.created_at).toLocaleString()}
                {many &&
                new Date(first.created_at).toLocaleTimeString() !==
                  new Date(last.created_at).toLocaleTimeString()
                  ? ` – ${new Date(first.created_at).toLocaleTimeString()}`
                  : ''}
              </td>
              <td>
                <code>{first.request}</code>
                {many ? ` ×${run.length}` : ''}
              </td>
              <td className="args">
                {many && first.request !== 'fetch' ? (
                  first.detail
                ) : many ? (
                  <button
                    className="audit-more"
                    onClick={() => setOpen(open === first.id ? null : first.id)}
                  >
                    {fetchSummary(run)} {open === first.id ? '▾' : '▸'}
                  </button>
                ) : (
                  first.detail
                )}
              </td>
              <td>{first.allowed ? 'answered' : 'refused'}</td>
            </tr>
          );
          if (!many || open !== first.id) return [row];
          return [
            row,
            ...run.map((e) => (
              <tr key={`${first.id}-${e.id}`} className="audit-sub">
                <td>{new Date(e.created_at).toLocaleTimeString()}</td>
                <td />
                <td className="args">{e.detail}</td>
                <td />
              </tr>
            )),
          ];
        })}
      </tbody>
    </table>
  );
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
  const parts = [`${plural(r.collections, 'share')} kept there`];
  if (r.uploaded) parts.push(`${plural(r.uploaded, 'photo')} sent`);
  if (r.removed) parts.push(`${plural(r.removed, 'photo')} taken down`);
  if (r.withdrawn) parts.push(`${plural(r.withdrawn, 'share')} withdrawn`);
  if (r.rotated) parts.push(`keys changed on ${plural(r.rotated, 'share')}`);
  if (r.contributions) parts.push(`${plural(r.contributions, 'contribution')} collected`);
  const down = r.unreachable?.length
    ? ` ${plural(r.unreachable.length, 'other relay')} could not be reached and will be brought up to date when it can.`
    : '';
  return `Updated ${ago(at)}: ${parts.join(', ')}.${down}${busy}`;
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
        names. Give more than one, separated by <code>;</code>, and your shares are kept on each:
        when one is down, your peers collect from another.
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
          placeholder="Relay address from tessera relay — several, separated by ;"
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
      {addr && status?.live ? (
        <p className="share-note">
          {status.live.ok
            ? status.live.home
              ? 'It also carries live connections: peers whose routers — or yours — block a direct path reach you through it, with nothing for them to set.'
              : 'It also carries live connections; connecting to it now…'
            : `It carries live connections, but not from here: ${status.live.error}.`}
        </p>
      ) : null}
      {!addr ? (
        <p className="share-note">
          No relay: peers see your shares only while this library is running, and reach you only
          where your routers let them connect directly. Run <code>tessera relay</code> on a
          machine that stays on, and give its address here.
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
 * So this shows it plainly — as text, as a QR code to point a camera at, and
 * as four words to read aloud, all the same invite — says how long it lasts,
 * and says when it was used.
 */
function Invite({ peersBefore, onPaired }: { peersBefore: number; onPaired: () => void }) {
  const [invite, setInvite] = useState<string | null>(null);
  const [qr, setQr] = useState<string | null>(null);
  const [code, setCode] = useState<string | null>(null);
  const [codeFailed, setCodeFailed] = useState<string | null>(null);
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

  // The QR code and the four words, made for this invite once it is out.
  useEffect(() => {
    setQr(null);
    setCode(null);
    setCodeFailed(null);
    if (!invite) return undefined;
    let live = true;
    let url: string | null = null;
    api
      .qrCode(invite)
      .then((u) => {
        url = u;
        if (live) setQr(u);
        else URL.revokeObjectURL(u);
      })
      .catch(() => undefined);
    api
      .createCode(invite)
      .then((r) => live && setCode(r.code))
      .catch((e) => live && setCodeFailed(message(e)));
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [invite]);

  if (!invite) {
    return (
      <div className="share-invite">
        <button
          onClick={() => {
            setFailed(null);
            setCopied(false);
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
        Give this to the person you want to pair with, by a channel you trust. It works{' '}
        <strong>once</strong>, for <strong>ten minutes</strong> — whichever form they use. Whoever
        uses it first becomes a peer; nobody sees anything until you share something with them.
      </p>
      <div className="share-invite-forms">
        {qr ? (
          <figure className="share-qr">
            <img src={qr} alt="The invite as a QR code" width={200} height={200} />
            <figcaption>Point their camera here</figcaption>
          </figure>
        ) : null}
        <div className="share-invite-text">
          <div className="share-code" aria-live="polite">
            <span className="share-code-label">Or read out</span>
            {code ? (
              <strong className="share-code-words">{code.split('-').join(' ')}</strong>
            ) : codeFailed ? (
              <span className="share-failed">No words this time: {codeFailed}</span>
            ) : (
              <span className="share-waiting">Making four words…</span>
            )}
          </div>
          <textarea readOnly value={invite} rows={4} onFocus={(e) => e.currentTarget.select()} />
        </div>
      </div>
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

/**
 * Pointing this computer's camera at an invite's QR code. Frames are read
 * by the hub, on this machine, a couple of times a second until one holds a
 * code; nothing is kept.
 */
function Scanner({ onRead, onClose }: { onRead: (text: string) => void; onClose: () => void }) {
  const video = useRef<HTMLVideoElement | null>(null);
  const [failed, setFailed] = useState<string | null>(null);

  useEffect(() => {
    let stream: MediaStream | null = null;
    let timer: number | undefined;
    let busy = false;
    let live = true;
    const canvas = document.createElement('canvas');
    navigator.mediaDevices
      ?.getUserMedia({ video: { facingMode: 'environment' }, audio: false })
      .then((s) => {
        if (!live) {
          s.getTracks().forEach((t) => t.stop());
          return;
        }
        stream = s;
        if (video.current) {
          video.current.srcObject = s;
          void video.current.play();
        }
        timer = window.setInterval(() => {
          const v = video.current;
          if (busy || !v || v.videoWidth === 0) return;
          canvas.width = v.videoWidth;
          canvas.height = v.videoHeight;
          canvas.getContext('2d')?.drawImage(v, 0, 0);
          busy = true;
          canvas.toBlob(
            (blob) => {
              if (!blob) {
                busy = false;
                return;
              }
              api
                .readQr(blob)
                .then((r) => {
                  if (live && r.text) onRead(r.text);
                })
                .catch(() => undefined)
                .finally(() => {
                  busy = false;
                });
            },
            'image/jpeg',
            0.85,
          );
        }, 500);
      })
      .catch((e) => live && setFailed(message(e)));
    if (!navigator.mediaDevices) setFailed('this browser offers no camera here');
    return () => {
      live = false;
      if (timer !== undefined) window.clearInterval(timer);
      stream?.getTracks().forEach((t) => t.stop());
    };
  }, [onRead]);

  return (
    <div className="share-scanner">
      {failed ? (
        <span className="share-failed">No camera: {failed}</span>
      ) : (
        <video ref={video} muted playsInline aria-label="Camera, looking for a QR code" />
      )}
      <button type="button" onClick={onClose}>
        Stop
      </button>
    </div>
  );
}

function Join({ onPaired }: { onPaired: (peer: Peer) => void }) {
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const picture = useRef<HTMLInputElement | null>(null);

  const pair = useCallback(
    (what: string): void => {
      if (!what.trim()) return;
      setBusy(true);
      setFailed(null);
      api
        .pair(what.trim())
        .then((r) => {
          setText('');
          onPaired(r.peer);
        })
        .catch((err) => setFailed(message(err)))
        .finally(() => setBusy(false));
    },
    [onPaired],
  );

  // A QR code read is an invite in hand: paired at once, as if pasted.
  const read = useCallback(
    (found: string): void => {
      setScanning(false);
      setText(found);
      pair(found);
    },
    [pair],
  );

  const submit = (e: FormEvent): void => {
    e.preventDefault();
    pair(text);
  };

  return (
    <form className="share-join" onSubmit={submit}>
      <textarea
        placeholder="Paste an invite, or type the four words you were told"
        value={text}
        rows={2}
        onChange={(e) => setText(e.target.value)}
      />
      {scanning ? <Scanner onRead={read} onClose={() => setScanning(false)} /> : null}
      <div className="share-actions">
        <button type="submit" disabled={busy || !text.trim()}>
          {busy ? 'Pairing…' : 'Pair'}
        </button>
        {!scanning ? (
          <button type="button" onClick={() => setScanning(true)} disabled={busy}>
            Scan a QR code
          </button>
        ) : null}
        <button type="button" onClick={() => picture.current?.click()} disabled={busy}>
          From a picture…
        </button>
        <input
          ref={picture}
          type="file"
          accept="image/*"
          hidden
          onChange={(e) => {
            const file = e.currentTarget.files?.[0];
            e.currentTarget.value = '';
            if (!file) return;
            setFailed(null);
            api
              .readQr(file)
              .then((r) =>
                r.text ? read(r.text) : setFailed('No QR code could be read in that picture.'),
              )
              .catch((err) => setFailed(message(err)));
          }}
        />
        {failed ? <span className="share-failed">{failed}</span> : null}
      </div>
    </form>
  );
}

const MONTH = /^(\d{4})-(\d{2})$/;

/** `2024-05` → the first ms of May 2024 (UTC), or of the month after. */
function monthStart(text: string, after = false): number | undefined {
  const m = MONTH.exec(text);
  if (!m) return undefined;
  return Date.UTC(Number(m[1]), Number(m[2]) - 1 + (after ? 1 : 0), 1);
}

function monthName(ms: number): string {
  return new Date(ms).toLocaleDateString(undefined, {
    month: 'short',
    year: 'numeric',
    timeZone: 'UTC',
  });
}

/** One selection in words, for the owner — who may see what it leaves out. */
function describeSelection(
  sel: Selection,
  albums: Album[],
  vaults: Vault[],
  people: NamedPerson[] = [],
): string {
  const words: string[] = [];
  if (sel.person) {
    const who = people.find((p) => p.key === sel.person)?.name ?? 'someone no longer known';
    words.push(sel.unconfirmed ? `👤 ${who} (and unconfirmed matches)` : `👤 ${who}`);
  }
  if (sel.album !== undefined) {
    words.push(albums.find((a) => a.id === sel.album)?.name ?? 'a deleted album');
  }
  if (sel.vault !== undefined) {
    words.push(`🔒 ${vaults.find((v) => v.id === sel.vault)?.name ?? 'a vault'}`);
  }
  if (sel.place) words.push(sel.place);
  if (sel.tag) words.push(`#${sel.tag}`);
  if (sel.folder) words.push(sel.folder);
  const { taken_from: from, taken_to: to } = sel;
  if (from !== undefined && to !== undefined) {
    const a = monthName(from);
    const b = monthName(to - 1);
    words.push(a === b ? a : `${a} – ${b}`);
  } else if (from !== undefined) words.push(`since ${monthName(from)}`);
  else if (to !== undefined) words.push(`until ${monthName(to - 1)}`);
  return words.join(' · ');
}

function describeScope(scope: Scope, albums: Album[], vaults: Vault[], people: NamedPerson[] = []): string {
  const taken = scope.include.map((s) => describeSelection(s, albums, vaults, people)).join(' + ');
  const chosen = scope.sensitive?.length
    ? ` · 🔒 ${plural(scope.sensitive.length, 'sensitive photo')} you chose`
    : '';
  if (scope.exclude.length === 0) return taken + chosen;
  return `${taken}, except ${scope.exclude.map((s) => describeSelection(s, albums, vaults, people)).join(', ')}${chosen}`;
}

/** Everyone the owner has named — who a scope can choose photos by. */
function useNamedPeople(): NamedPerson[] {
  const [people, setPeople] = useState<NamedPerson[]>([]);
  useEffect(() => {
    api
      .sharePeople()
      .then((r) => setPeople(r.people))
      .catch(() => setPeople([]));
  }, []);
  return people;
}

/**
 * What a scope's people mean right now, in a sentence or two: photos still
 * to confirm, photos held back, and anyone the face layer no longer knows.
 */
function PeopleSay({ note, people }: { note: PeopleNote; people: NamedPerson[] }) {
  const gone = note.people.filter((p) => !p.known);
  const waitingFor = note.people
    .filter((p) => p.known)
    .map((p) => people.find((n) => n.key === p.key))
    .filter((p): p is NamedPerson => p !== undefined);
  return (
    <>
      {gone.length > 0 ? (
        <p className="share-note share-warn">
          ⚠ This names someone the library no longer knows — faces were turned off since it was shared.
          Taking them in, it sends no photos of them; leaving them out, it sends nothing at all.
          Share again to choose them anew.
        </p>
      ) : null}
      {note.waiting > 0 ? (
        <p className="share-note">
          {plural(note.waiting, 'more photo')} may show{' '}
          {waitingFor.map((p, i) => (
            <span key={p.key}>
              {i > 0 ? ', ' : ''}
              <Link to={href({ kind: 'person', id: p.cluster_id })}>{p.name}</Link>
            </span>
          ))}{' '}
          — they go only once you confirm them.
        </p>
      ) : null}
      {note.held_back > 0 ? (
        <p className="share-note">
          {plural(note.held_back, 'photo')} held back by who it leaves out — they show them, or
          have not been checked for faces yet.
        </p>
      ) : null}
    </>
  );
}

/** A selection as it is being written: every condition optional. */
interface Draft {
  album: number | '';
  vault: number | '';
  place: string | null;
  from: string | null;
  to: string | null;
  tag: string | null;
  folder: string | null;
  /** A person's sharing key; '' while none is chosen, null when the condition is off. */
  person: string | null;
  unconfirmed: boolean;
}

const EMPTY: Draft = {
  album: '',
  vault: '',
  place: null,
  from: null,
  to: null,
  tag: null,
  folder: null,
  person: null,
  unconfirmed: false,
};

type Condition = 'person' | 'place' | 'dates' | 'tag' | 'folder';

const CONDITION: Record<Condition, string> = {
  person: 'a person',
  place: 'a place',
  dates: 'a span of months',
  tag: 'a tag',
  folder: 'a folder',
};

function selectionOf(d: Draft): Selection | null {
  const sel: Selection = {};
  if (d.album !== '') sel.album = d.album;
  if (d.vault !== '') sel.vault = d.vault;
  if (d.place?.trim()) sel.place = d.place.trim();
  if (d.tag?.trim()) sel.tag = d.tag.trim();
  if (d.folder?.trim()) sel.folder = d.folder.trim();
  if (d.person) {
    sel.person = d.person;
    if (d.unconfirmed) sel.unconfirmed = true;
  }
  const from = d.from ? monthStart(d.from) : undefined;
  const to = d.to ? monthStart(d.to, true) : undefined;
  if (from !== undefined) sel.taken_from = from;
  if (to !== undefined) sel.taken_to = to;
  return Object.keys(sel).length > 0 ? sel : null;
}

/** A selection read back into the form, to change a share in place. */
function draftOf(sel: Selection): Draft {
  const month = (ms: number): string => new Date(ms).toISOString().slice(0, 7);
  return {
    album: sel.album ?? '',
    vault: sel.vault ?? '',
    place: sel.place ?? null,
    // `taken_to` is the first instant after the last month.
    from: sel.taken_from !== undefined ? month(sel.taken_from) : null,
    to: sel.taken_to !== undefined ? month(sel.taken_to - 1) : null,
    tag: sel.tag ?? null,
    folder: sel.folder ?? null,
    person: sel.person ?? null,
    unconfirmed: sel.unconfirmed ?? false,
  };
}

/** One row of the scope: an album and any further conditions, all of which must hold. */
function SelectionRow({
  draft,
  albums,
  vaults,
  people,
  leavingOut,
  onChange,
  onRemove,
}: {
  draft: Draft;
  albums: Album[];
  vaults: Vault[];
  people: NamedPerson[];
  leavingOut: boolean;
  onChange: (d: Draft) => void;
  onRemove: (() => void) | null;
}) {
  const set = (patch: Partial<Draft>): void => onChange({ ...draft, ...patch });
  const shown: Record<Condition, boolean> = {
    person: draft.person !== null,
    place: draft.place !== null,
    dates: draft.from !== null || draft.to !== null,
    tag: draft.tag !== null,
    folder: draft.folder !== null,
  };
  const remove = (c: Condition) => (
    <button
      type="button"
      className="scope-x"
      title="Remove this condition"
      onClick={() =>
        set(
        c === 'dates'
          ? { from: null, to: null }
          : c === 'person'
            ? { person: null, unconfirmed: false }
            : ({ [c]: null } as Partial<Draft>),
      )
      }
    >
      ×
    </button>
  );
  return (
    <div className="scope-row">
      <select
        value={draft.vault !== '' ? `v${draft.vault}` : draft.album !== '' ? `a${draft.album}` : ''}
        onChange={(e) => {
          const v = e.target.value;
          set({
            album: v.startsWith('a') ? Number(v.slice(1)) : '',
            vault: v.startsWith('v') ? Number(v.slice(1)) : '',
          });
        }}
      >
        <option value="">{leavingOut ? 'In any album' : 'From the whole library'}</option>
        {albums.length > 0 ? (
          <optgroup label="Albums">
            {albums.map((a) => (
              <option key={a.id} value={`a${a.id}`}>
                {a.name}
              </option>
            ))}
          </optgroup>
        ) : null}
        {vaults.length > 0 ? (
          <optgroup label="Vaults — while unlocked">
            {vaults.map((v) => (
              <option key={v.id} value={`v${v.id}`}>
                🔒 {v.name}
              </option>
            ))}
          </optgroup>
        ) : null}
      </select>
      {shown.person ? (
        <span
          className="scope-cond"
          title={
            leavingOut
              ? 'Leaves out every photo the library matched to them, confirmed or not — and every photo not yet checked for faces'
              : 'Only photos you confirmed show them, unless you tick the box'
          }
        >
          showing
          <select value={draft.person ?? ''} onChange={(e) => set({ person: e.target.value })}>
            <option value="">someone…</option>
            {people.map((p) => (
              <option key={p.key} value={p.key}>
                {p.name} — {leavingOut ? plural(p.photos, 'photo') : `${p.confirmed} of ${p.photos} confirmed`}
              </option>
            ))}
          </select>
          {!leavingOut && draft.person ? (
            <label className="scope-unconfirmed">
              <input
                type="checkbox"
                checked={draft.unconfirmed}
                onChange={(e) => set({ unconfirmed: e.target.checked })}
              />
              also send photos I haven’t confirmed
            </label>
          ) : null}
          {remove('person')}
        </span>
      ) : null}
      {shown.place ? (
        <span className="scope-cond">
          in
          <input
            list="share-places"
            placeholder="town or area"
            value={draft.place ?? ''}
            onChange={(e) => set({ place: e.target.value })}
          />
          {remove('place')}
        </span>
      ) : null}
      {shown.dates ? (
        <span className="scope-cond">
          from
          <input type="month" value={draft.from ?? ''} onChange={(e) => set({ from: e.target.value })} />
          to
          <input type="month" value={draft.to ?? ''} onChange={(e) => set({ to: e.target.value })} />
          {remove('dates')}
        </span>
      ) : null}
      {shown.tag ? (
        <span className="scope-cond" title={leavingOut ? 'Any tag' : 'Only tags you added count — not ones a detector guessed'}>
          tagged
          <input
            list="share-tags"
            placeholder={leavingOut ? 'tag' : 'one of your tags'}
            value={draft.tag ?? ''}
            onChange={(e) => set({ tag: e.target.value })}
          />
          {remove('tag')}
        </span>
      ) : null}
      {shown.folder ? (
        <span className="scope-cond">
          under
          <input
            list="share-folders"
            placeholder="/path/to/folder"
            value={draft.folder ?? ''}
            onChange={(e) => set({ folder: e.target.value })}
          />
          {remove('folder')}
        </span>
      ) : null}
      <select
        className="scope-add"
        value=""
        onChange={(e) => {
          const c = e.target.value as Condition;
          if (c === 'dates') set({ from: draft.from ?? '', to: draft.to ?? '' });
          else if (c) set({ [c]: '' } as Partial<Draft>);
        }}
      >
        <option value="">and…</option>
        {(Object.keys(CONDITION) as Condition[])
          // A person can be chosen once someone is named.
          .filter((c) => !shown[c] && (c !== 'person' || people.length > 0))
          .map((c) => (
            <option key={c} value={c}>
              {CONDITION[c]}
            </option>
          ))}
      </select>
      {onRemove ? (
        <button type="button" className="scope-x" title="Remove this row" onClick={onRemove}>
          ×
        </button>
      ) : null}
    </div>
  );
}

/** Suggestions for the scope's text fields; typing anything else is fine. */
function useScopeSuggestions(): { places: string[]; tags: string[]; folders: string[] } {
  const [places, setPlaces] = useState<string[]>([]);
  const [tags, setTags] = useState<string[]>([]);
  const [folders, setFolders] = useState<string[]>([]);
  useEffect(() => {
    api
      .entities('place')
      .then((r) => setPlaces(r.entities.map((e) => e.label)))
      .catch(() => undefined);
    api
      .tags()
      .then((r) => setTags(r.tags.map((t) => t.tag)))
      .catch(() => undefined);
    api
      .sources()
      .then((r) => setFolders(r.sources.map((f: SourceFolder) => f.path)))
      .catch(() => undefined);
  }, []);
  return { places, tags, folders };
}

/**
 * Give a peer a scope of photos — albums, places, months, tags, folders,
 * less anything left out — on the three dials of spec §9.2. Says how many
 * photos that is before anything is shared; the peer sees only the name.
 */
function NewShare({
  peer,
  albums,
  vaults,
  onShared,
  editing,
  onCancel,
}: {
  peer: Peer;
  albums: Album[];
  vaults: Vault[];
  onShared: () => void;
  /** A live share to change in place, rather than a new one. */
  editing?: OutgoingShare;
  onCancel?: () => void;
}) {
  const [include, setInclude] = useState<Draft[]>(
    editing ? editing.scope.include.map(draftOf) : [EMPTY],
  );
  const [exclude, setExclude] = useState<Draft[]>(editing ? editing.scope.exclude.map(draftOf) : []);
  const [name, setName] = useState(editing?.name ?? '');
  const [role, setRole] = useState<ShareRole>('view');
  const [content, setContent] = useState<ContentLevel>('thumbnails');
  const [memory, setMemory] = useState<MemoryLevel>('none');
  const [agents, setAgents] = useState(false);
  const [keepLocation, setKeepLocation] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [preview, setPreview] = useState<{
    photos: number;
    sealed: number;
    name: string;
    people: PeopleNote | null;
    sensitive_held: number[];
    change: { before: number; after: number; gained: number; lost: number } | null;
  } | null>(null);
  // Sensitive photos the owner chose to send anyway, one by one (§9.1).
  const [chosen, setChosen] = useState<number[]>(editing?.scope.sensitive ?? []);
  const people = useNamedPeople();
  const [faces, setFaces] = useFaces(false);
  const [previewFailed, setPreviewFailed] = useState<string | null>(null);
  const suggestions = useScopeSuggestions();

  const selected: Scope = {
    include: include.map(selectionOf).filter((s): s is Selection => s !== null),
    exclude: exclude.map(selectionOf).filter((s): s is Selection => s !== null),
  };
  // What is chosen is chosen from what the conditions take in: change them,
  // and the choice starts again.
  const selectedKey = JSON.stringify(selected);
  const firstKey = useRef(selectedKey);
  useEffect(() => {
    // Not on opening a share to change: what it already sends stays chosen.
    if (selectedKey !== firstKey.current) setChosen([]);
  }, [selectedKey]);
  const scope: Scope = chosen.length > 0 ? { ...selected, sensitive: chosen } : selected;
  const key = JSON.stringify(scope);
  const empty = scope.include.length === 0;
  // A share that takes someone in goes only by a name the owner writes: the
  // names they gave people never leave this hub (Design Law 7).
  const takesSomeoneIn = scope.include.some((s) => s.person !== undefined);
  const unnamed = takesSomeoneIn && name.trim() === '';
  // What leaves this computer about people waits for the owner's agreement,
  // asked once, here if not before.
  const mustAgree = takesSomeoneIn && faces !== null && faces.agreed === null;

  // What it would share, asked a moment after the owner stops typing.
  useEffect(() => {
    setPreviewFailed(null);
    if (empty) {
      setPreview(null);
      return undefined;
    }
    const timer = window.setTimeout(() => {
      api
        .previewShare(JSON.parse(key) as Scope, editing?.id)
        .then(setPreview)
        .catch((e) => {
          setPreview(null);
          setPreviewFailed(message(e));
        });
    }, 300);
    return () => window.clearTimeout(timer);
  }, [key, empty, editing?.id]);

  const landing = scope.include.find((s) => s.album !== undefined)?.album;
  const landingName = albums.find((a) => a.id === landing)?.name;
  const edit = (list: Draft[], set: (d: Draft[]) => void, i: number) => (d: Draft) =>
    set(list.map((x, j) => (j === i ? d : x)));

  return (
    <form
      className="share-new"
      onSubmit={(e) => {
        e.preventDefault();
        if (empty) return;
        setFailed(null);
        if (editing) {
          api
            .editShare(editing.id, { scope, name: name.trim() || undefined })
            .then(onShared)
            .catch((err) => setFailed(message(err)));
          return;
        }
        api
          .share({
            scope,
            name: name.trim() || undefined,
            peer: peer.id,
            role,
            content,
            memory,
            agents,
            keep_location: content === 'full' && keepLocation,
          })
          .then(() => {
            setInclude([EMPTY]);
            setExclude([]);
            setName('');
            setAgents(false);
            setKeepLocation(false);
            onShared();
          })
          .catch((err) => setFailed(message(err)));
      }}
    >
      <datalist id="share-places">
        {suggestions.places.map((p) => (
          <option key={p} value={p} />
        ))}
      </datalist>
      <datalist id="share-tags">
        {suggestions.tags.map((t) => (
          <option key={t} value={t} />
        ))}
      </datalist>
      <datalist id="share-folders">
        {suggestions.folders.map((f) => (
          <option key={f} value={f} />
        ))}
      </datalist>

      <div className="scope-h">{editing ? `Change what “${editing.name}” holds` : 'Share'}</div>
      {include.map((d, i) => (
        <SelectionRow
          key={`in-${i}`}
          draft={d}
          albums={albums}
          vaults={vaults}
          people={people}
          leavingOut={false}
          onChange={edit(include, setInclude, i)}
          onRemove={include.length > 1 ? () => setInclude(include.filter((_, j) => j !== i)) : null}
        />
      ))}
      <div className="scope-more">
        <button type="button" onClick={() => setInclude([...include, EMPTY])}>
          + also share…
        </button>
        <button type="button" onClick={() => setExclude([...exclude, EMPTY])}>
          + leave out…
        </button>
      </div>
      {exclude.length > 0 ? <div className="scope-h">Leave out</div> : null}
      {exclude.map((d, i) => (
        <SelectionRow
          key={`out-${i}`}
          draft={d}
          albums={albums}
          vaults={vaults}
          people={people}
          leavingOut
          onChange={edit(exclude, setExclude, i)}
          onRemove={() => setExclude(exclude.filter((_, j) => j !== i))}
        />
      ))}

      <p className="share-note">
        {empty
          ? 'Choose an album, or add a condition, to say which photos.'
          : previewFailed
            ? previewFailed
            : preview
              ? `${plural(preview.photos, 'photo')} now${
                  preview.sealed ? ` (${preview.sealed} more while the vault is unlocked)` : ''
                }, and whatever else comes to match. Sensitive photos go only if you choose them below${
                  scope.include.some((s) => s.vault !== undefined) ? '' : ', and nothing in a vault'
                }.`
              : 'Counting…'}
      </p>
      {preview && preview.sensitive_held.length + chosen.length > 0 ? (
        <div className="share-sensitive">
          <p className="share-note">
            🔒{' '}
            {preview.sensitive_held.length > 0
              ? `${plural(preview.sensitive_held.length, 'sensitive photo')} this takes in ${
                  preview.sensitive_held.length === 1 ? 'is' : 'are'
                } held back. `
              : ''}
            {chosen.length > 0 ? `${chosen.length} chosen to send anyway. ` : ''}
            Choose one to send it to {peer.name} too — only that one, and only through this share.
          </p>
          <div className="share-sensitive-grid">
            {[...chosen, ...preview.sensitive_held].map((id) => {
              const on = chosen.includes(id);
              return (
                <button
                  key={id}
                  type="button"
                  className={`share-sensitive-tile ${on ? 'on' : ''}`}
                  title={on ? 'Will be sent — choose again to hold it back' : 'Held back — choose to send it anyway'}
                  onClick={() => setChosen(on ? chosen.filter((c) => c !== id) : [...chosen, id])}
                >
                  <img src={api.thumbUrl(id)} alt="" loading="lazy" />
                  <span>{on ? 'sent' : 'held back'}</span>
                </button>
              );
            })}
          </div>
        </div>
      ) : null}
      {preview?.people ? <PeopleSay note={preview.people} people={people} /> : null}
      {scope.include.some((s) => s.person !== undefined) ? (
        <p className="share-note">
          👤 {peer.name} receives the photos — never the faces, where in each photo they are, or your
          name for them. They see this share only by the name you write{name.trim() ? `: “${name.trim()}”` : ''}.
          {scope.include.some((s) => s.unconfirmed)
            ? ' You chose to send photos the library matches before you confirm them: a mistaken match goes too.'
            : ''}{' '}
          In some places — France, Germany, Quebec among them — showing photos of someone to others needs their
          consent; ask them if you are not sure.
        </p>
      ) : !editing && content !== 'none' ? (
        <p className="share-note">{IMAGE_RIGHTS_NOTE}</p>
      ) : null}
      {!editing && content === 'full' && keepLocation ? <p className="share-note">{KEPT_LOCATION_NOTE}</p> : null}
      {scope.include.some((s) => s.vault !== undefined) ? (
        <p className="share-note">
          🔒 {peer.name} sees into a vault only while you have it unlocked, and only while Tessera is
          running — never from the relay. Nothing else you share reaches into a vault.
        </p>
      ) : null}

      {mustAgree && faces ? (
        <ShareAgreement
          status={faces}
          onAgreed={setFaces}
          why={`Choosing photos by who is in them tells ${peer.name} who is in them. Tessera asks you this once, before anything about people leaves this computer.`}
        />
      ) : null}

      <div className="share-dials-row">
        <input
          className="share-name"
          placeholder={
            takesSomeoneIn
              ? 'Name it — they see only what you write'
              : preview
                ? `Called “${preview.name}”`
                : 'What they see it called'
          }
          value={name}
          required={takesSomeoneIn}
          onChange={(e) => setName(e.target.value)}
          title={
            takesSomeoneIn
              ? `${peer.name} sees only the name you write here — never the name you gave the person, nor which faces are whose`
              : `${peer.name} sees only this name — not what is left out, nor which folders it reads`
          }
        />
        {editing ? null : (
          <>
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
            <label className="share-agents" title={AGENTS_HINT}>
              <input type="checkbox" checked={agents} onChange={(e) => setAgents(e.target.checked)} />
              their agents may search and look
            </label>
            {content === 'full' ? (
              <label className="share-agents" title={LOCATION_HINT}>
                <input
                  type="checkbox"
                  checked={keepLocation}
                  onChange={(e) => setKeepLocation(e.target.checked)}
                />
                originals keep where they were taken
              </label>
            ) : null}
          </>
        )}
        <button type="submit" disabled={empty || unnamed || mustAgree || previewFailed !== null}>
          {editing ? 'Save' : 'Share'}
        </button>
        {editing && onCancel ? (
          <button type="button" onClick={onCancel}>
            Keep it as it was
          </button>
        ) : null}
      </div>
      {editing && preview?.change ? (
        <p className="share-note">
          {preview.change.gained === 0 && preview.change.lost === 0
            ? `${peer.name} would see the same ${plural(preview.change.after, 'photo')}.`
            : `${peer.name} would gain ${plural(preview.change.gained, 'photo')} and lose ${plural(
                preview.change.lost,
                'photo',
              )} — ${preview.change.after} in all. What they already received stays with them.`}
        </p>
      ) : null}
      {role === 'contribute' ? (
        <p className="share-note">
          {landingName
            ? `What ${peer.name} adds goes into ${landingName}.`
            : `What ${peer.name} adds needs an album to go into — choose one above.`}
        </p>
      ) : null}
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
  // Removals asked while the owner was away that the owner then refused:
  // kept by this hub, and said until they are read.
  const [notRemoved, setNotRemoved] = useState<RefusedRemoval[]>([]);
  const [telling, setTelling] = useState(false);
  const mayRemove = (p: RemotePhoto): boolean =>
    share.space === true &&
    (share.role === 'curate' || share.role === 'admin' || (share.role === 'contribute' && p.mine === true));

  const takeOut = (photo: string): void => {
    const name = share.name ?? 'the space';
    const away = reached.offline
      ? ` ${peer.name} is offline, so it comes out when they are next online.`
      : '';
    if (!window.confirm(`Take this photo out of ${name}? It leaves the space for everyone in it. ${peer.name} keeps it.${away}`)) {
      return;
    }
    setFailed(null);
    api
      .removeFromRemote(peer.id, share.id, photo)
      .then(load)
      .catch((e) => setFailed(message(e)));
  };

  const load = useCallback((): void => {
    setFailed(null);
    api
      .remotePhotos(peer.id, share.id)
      .then((r) => {
        setPhotos(r.photos);
        setNotRemoved(r.not_removed ?? []);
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
      {notRemoved.map((n) => (
        <p key={n.photo} className="share-failed">
          {peer.name} kept a photo you asked to take out on{' '}
          {new Date(n.asked_at).toLocaleDateString()}: {n.refused}.{' '}
          <button
            onClick={() => {
              api
                .forgetRemoval(peer.id, share.id, n.photo)
                .then(() => setNotRemoved((all) => all.filter((x) => x.photo !== n.photo)))
                .catch((e) => setFailed(message(e)));
            }}
          >
            OK
          </button>
        </p>
      ))}
      {share.space ? (
        <p className="share-note">
          In this space: {peer.name} (owner), you ({ROLE[share.role]})
          {(share.members ?? []).map((m) => `, ${m.name} (${ROLE[m.role]})`).join('')}.
        </p>
      ) : null}
      {photos === null && !failed ? <p className="share-note">Asking {peer.name}…</p> : null}
      {photos && photos.length === 0 ? <p className="share-note">Nothing in it yet.</p> : null}
      {photos && photos.length > 0 ? (
        <div className="remote-grid">
          {photos.map((p) => (
            <figure key={p.photo} className={p.leaving ? 'remote-photo remote-leaving' : 'remote-photo'}>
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
                {p.made ? (
                  <span className={`remote-made ${p.made}`}>
                    {p.made === 'generated' ? '✦ generated by a model — not a photograph' : 'edited'}
                  </span>
                ) : null}
                {share.space ? (
                  <span className={p.mine ? 'remote-mine' : 'remote-by'}>
                    {p.mine ? 'added by you' : `added by ${p.by ?? peer.name}`}
                  </span>
                ) : null}
                {p.leaving ? (
                  <span className="remote-by">comes out when {peer.name} is back</span>
                ) : mayRemove(p) ? (
                  <button className="remote-out" onClick={() => takeOut(p.photo)}>
                    Remove
                  </button>
                ) : null}
              </figcaption>
            </figure>
          ))}
        </div>
      ) : null}
      {share.space ? (
        telling ? (
          <SpaceStory
            tell={(k) => api.memberStory(peer.id, share.id, k)}
            page={(k) => api.memberStoryPage(peer.id, share.id, k)}
            picture={(p) =>
              share.content === 'none' ? null : api.remotePhotoUrl(peer.id, share.id, p.photo, 'thumb')
            }
          />
        ) : (
          <div className="share-actions">
            <button onClick={() => setTelling(true)}>Tell its story</button>
          </div>
        )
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

const STORY_KINDS: [StoryKind, string][] = [
  ['event', 'An event — everyone’s photos as one timeline'],
  ['progress', 'Progress — day by day'],
  ['year', 'A year — month by month'],
];

/**
 * A space told as one story: its photos from everyone in it, in chapters,
 * with who took what. `picture` says where a photo's preview comes from,
 * or `null` when there is none to show.
 */
function SpaceStory({
  tell,
  page,
  picture,
}: {
  tell: (kind: StoryKind) => Promise<{ story: Story }>;
  page: (kind: StoryKind) => string;
  picture: (p: Story['chapters'][number]['moments'][number]['photos'][number]) => string | null;
}) {
  const [kind, setKind] = useState<StoryKind>('event');
  const [story, setStory] = useState<Story | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = (k: StoryKind): void => {
    setBusy(true);
    setFailed(null);
    tell(k)
      .then((r) => setStory(r.story))
      .catch((e) => setFailed(message(e)))
      .finally(() => setBusy(false));
  };
  useEffect(() => load(kind), [kind]); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="story">
      <div className="share-actions">
        <select value={kind} onChange={(e) => setKind(e.target.value as StoryKind)}>
          {STORY_KINDS.map(([k, label]) => (
            <option key={k} value={k}>
              {label}
            </option>
          ))}
        </select>
        <a className="story-save" href={page(kind)} download>
          Save as a web page
        </a>
        {busy ? <span className="share-note">Telling…</span> : null}
      </div>
      {failed ? <p className="share-failed">{failed}</p> : null}
      {story ? (
        <>
          <h3 className="story-title">{story.title}</h3>
          <p className="story-summary">
            {story.when ? `${story.when} · ` : ''}
            {story.summary}
          </p>
          <p className="share-note">
            Photos by {story.people.map((c) => `${c.name} (${c.photos})`).join(' · ')}
          </p>
          {story.chapters.map((c, i) => (
            <section key={i} className="story-chapter">
              <h4>{c.heading}</h4>
              <p className="share-note">{c.text}</p>
              <div className="story-moments">
              {c.moments.map((m, j) => (
                <div key={j} className={m.angles > 1 ? 'story-moment story-angles' : 'story-moment'}>
                  {m.angles > 1 ? <span className="story-angle-note">{m.angles} angles</span> : null}
                  <div className="story-grid">
                    {m.photos.map((p) => {
                      const src = picture(p);
                      return (
                        <figure key={p.photo} className={p.photo === c.cover ? 'remote-photo story-cover' : 'remote-photo'}>
                          {src ? <img loading="lazy" src={src} alt={p.caption ?? ''} /> : <div className="remote-blank">no picture</div>}
                          <figcaption>
                            {p.by}
                            {p.taken_at ? ` · ${new Date(p.taken_at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit', timeZone: 'UTC' })}` : ''}
                            {p.caption ? <span className="remote-caption">{p.caption}</span> : null}
                          </figcaption>
                        </figure>
                      );
                    })}
                  </div>
                </div>
              ))}
              </div>
            </section>
          ))}
        </>
      ) : null}
    </div>
  );
}

/** One space this library owns: its photos, its members, their roles. */
function SpaceCard({
  space,
  peers,
  onChanged,
}: {
  space: OwnedSpace;
  peers: Peer[];
  onChanged: () => void;
}) {
  const [telling, setTelling] = useState(false);
  const [photos, setPhotos] = useState<number[] | null>(null);
  const [peer, setPeer] = useState<number | ''>('');
  const [role, setRole] = useState<ShareRole>('view');
  const [failed, setFailed] = useState<string | null>(null);
  const [faces, setFaces] = useFaces(false);
  // A new member of a space of someone is told who is in what.
  const mustAgree = space.person !== null && faces !== null && faces.agreed === null;
  const name = space.name ?? 'A space';
  const outside = peers.filter((p) => !space.members.some((m) => m.peer === p.id));
  const peerName = (id: number): string => peers.find((p) => p.id === id)?.name ?? 'A peer';

  const act = (call: Promise<unknown>): void => {
    setFailed(null);
    call.then(onChanged).catch((e) => setFailed(message(e)));
  };
  const people = useNamedPeople();
  const of = space.person ? people.find((p) => p.key === space.person) : undefined;
  const loadPhotos = (): void => {
    api
      .spacePhotos(space.id)
      .then((r) => setPhotos(r.photo_ids))
      .catch((e) => setFailed(message(e)));
  };

  return (
    <div className="space-card">
      <div className="peer-head">
        <span className="peer-name">
          {name}
          {of ? (
            <span className="share-scope">
              👤 the album, and every photo you confirmed shows{' '}
              <Link to={href({ kind: 'person', id: of.cluster_id })}>{of.name}</Link>
            </span>
          ) : null}
        </span>
        <span className="share-dials">
          {plural(space.photos, 'photo')} · {CONTENT[space.content]} · {MEMORY[space.memory]}
        </span>
        <label className="share-agents" title={AGENTS_HINT}>
          <input
            type="checkbox"
            checked={space.agents}
            onChange={(e) => act(api.setSpaceAgents(space.id, e.target.checked))}
          />
          agents
        </label>
        {space.content === 'full' ? (
          <label className="share-agents" title={LOCATION_HINT}>
            <input
              type="checkbox"
              checked={space.keep_location}
              onChange={(e) => act(api.setSpaceLocation(space.id, e.target.checked))}
            />
            📍 location
          </label>
        ) : null}
        <button onClick={() => (photos === null ? loadPhotos() : setPhotos(null))}>
          {photos === null ? 'Photos' : 'Hide photos'}
        </button>
        <button onClick={() => setTelling((t) => !t)}>{telling ? 'Hide story' : 'Story'}</button>
        <button
          className="peer-unpair"
          onClick={() => {
            if (
              window.confirm(
                `Close ${name}? Every member loses it at once. The album and its photos stay in your library. What members already received stays with them.`,
              )
            ) {
              act(api.closeSpace(space.id));
            }
          }}
        >
          Close space
        </button>
      </div>

      {space.people ? <PeopleSay note={space.people} people={people} /> : null}
      {telling ? (
        <SpaceStory
          tell={(k) => api.spaceStory(space.id, k)}
          page={(k) => api.spaceStoryPage(space.id, k)}
          picture={(p) => (p.id !== undefined ? api.thumbUrl(p.id) : null)}
        />
      ) : null}
      {photos !== null ? (
        photos.length === 0 ? (
          <p className="share-note">
            Nothing in it yet. Add photos from any photo’s “Add to album…”, choosing {name}
            {of ? <>, or confirm photos of {of.name}</> : null}.
          </p>
        ) : (
          <div className="remote-grid">
            {photos.map((id) => (
              <figure key={id} className="remote-photo">
                <img loading="lazy" src={api.thumbUrl(id)} alt="" />
                <figcaption>
                  <span className="remote-by">
                    {space.added_by[id] !== undefined ? `added by ${peerName(space.added_by[id])}` : 'yours'}
                  </span>
                  <button
                    className="remote-out"
                    onClick={() => {
                      setFailed(null);
                      api
                        .spaceTakeOut(space.id, id)
                        .then(() => {
                          loadPhotos();
                          onChanged();
                        })
                        .catch((e) => setFailed(message(e)));
                    }}
                  >
                    Remove
                  </button>
                </figcaption>
              </figure>
            ))}
          </div>
        )
      ) : null}

      {space.members.length === 0 ? <p className="share-note">No one in it yet.</p> : null}
      {space.members.map((m) => (
        <div className="share-row" key={m.share}>
          <span className="share-album">{peerName(m.peer)}</span>
          <select value={m.role} onChange={(e) => act(api.setMemberRole(m.share, e.target.value as ShareRole))}>
            {MEMBER_ROLES.map((r) => (
              <option key={r} value={r}>
                {memberRole(r)}
              </option>
            ))}
          </select>
          <button onClick={() => act(api.revokeShare(m.share))}>Remove from space</button>
        </div>
      ))}
      {outside.length > 0 && mustAgree && faces ? (
        <ShareAgreement
          status={faces}
          onAgreed={setFaces}
          why="Whoever you add to a space of someone learns which photos show them. Tessera asks you this once, before anything about people leaves this computer."
        />
      ) : null}
      {outside.length > 0 ? (
        <div className="share-actions">
          <select value={peer} onChange={(e) => setPeer(e.target.value ? Number(e.target.value) : '')}>
            <option value="">Add someone…</option>
            {outside.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <select value={role} onChange={(e) => setRole(e.target.value as ShareRole)}>
            {MEMBER_ROLES.map((r) => (
              <option key={r} value={r}>
                {memberRole(r)}
              </option>
            ))}
          </select>
          <button
            disabled={peer === '' || mustAgree}
            onClick={() => {
              if (peer === '') return;
              act(api.addSpaceMember(space.id, peer, role));
              setPeer('');
            }}
          >
            Add
          </button>
        </div>
      ) : null}
      {failed ? <p className="share-failed">{failed}</p> : null}
    </div>
  );
}

/** Make a space: a new album, or one the owner already has. */
function NewSpace({ albums, taken, onMade }: { albums: Album[]; taken: number[]; onMade: () => void }) {
  const people = useNamedPeople();
  const [name, setName] = useState('');
  const [album, setAlbum] = useState<number | ''>('');
  const [person, setPerson] = useState('');
  const [content, setContent] = useState<ContentLevel>('full');
  const [memory, setMemory] = useState<MemoryLevel>('facts');
  const [agents, setAgents] = useState(false);
  const [keepLocation, setKeepLocation] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [faces, setFaces] = useFaces(false);
  const free = albums.filter((a) => a.kind === 'manual' && !taken.includes(a.id));
  // A space of someone tells its members who is in what.
  const mustAgree = person !== '' && faces !== null && faces.agreed === null;
  const ready = (album !== '' || name.trim() !== '') && !mustAgree;

  return (
    <form
      className="share-dials-row space-new"
      onSubmit={(e) => {
        e.preventDefault();
        if (!ready) return;
        setFailed(null);
        api
          .createSpace({
            ...(album !== '' ? { album } : { name: name.trim() }),
            ...(person !== '' ? { person } : {}),
            content,
            memory,
            agents,
            keep_location: content === 'full' && keepLocation,
          })
          .then(() => {
            setName('');
            setAlbum('');
            setPerson('');
            setAgents(false);
            setKeepLocation(false);
            onMade();
          })
          .catch((err) => setFailed(message(err)));
      }}
    >
      <input
        className="share-name"
        placeholder="New space called…"
        value={name}
        disabled={album !== ''}
        onChange={(e) => setName(e.target.value)}
      />
      <select value={album} onChange={(e) => setAlbum(e.target.value ? Number(e.target.value) : '')}>
        <option value="">or make one of your albums a space…</option>
        {free.map((a) => (
          <option key={a.id} value={a.id}>
            {a.name}
          </option>
        ))}
      </select>
      {people.length > 0 ? (
        <select
          value={person}
          title="A space of someone also holds every photo you have confirmed shows them — and only those."
          onChange={(e) => {
            // Not named for them by itself: its members see the name, and
            // the names given to people never leave this hub unless the
            // owner writes one (Design Law 7).
            setPerson(e.target.value);
          }}
        >
          <option value="">of no one in particular</option>
          {people.map((p) => (
            <option key={p.key} value={p.key}>
              of {p.name} ({p.confirmed} of {plural(p.photos, 'photo')} confirmed)
            </option>
          ))}
        </select>
      ) : null}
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
      <label className="share-agents" title={AGENTS_HINT}>
        <input type="checkbox" checked={agents} onChange={(e) => setAgents(e.target.checked)} />
        members’ agents may search and look
      </label>
      {content === 'full' ? (
        <label className="share-agents" title={LOCATION_HINT}>
          <input type="checkbox" checked={keepLocation} onChange={(e) => setKeepLocation(e.target.checked)} />
          originals keep where they were taken
        </label>
      ) : null}
      <button type="submit" disabled={!ready}>
        Make space
      </button>
      {person !== '' ? (
        <p className="share-note space-of-note">
          Members see every photo you have confirmed shows{' '}
          {people.find((p) => p.key === person)?.name ?? 'them'}, beside the album’s and what they add —
          photos waiting for you to confirm go only once you do. Their face, and your name for them, stay
          here; the space is called whatever you name it.
        </p>
      ) : null}
      {mustAgree && faces ? (
        <ShareAgreement
          status={faces}
          onAgreed={setFaces}
          why="A space of someone tells its members which photos show them. Tessera asks you this once, before anything about people leaves this computer."
        />
      ) : null}
      {failed ? <span className="share-failed">{failed}</span> : null}
    </form>
  );
}

/** The spaces this library owns (spec §9.4). */
function Spaces({
  spaces,
  peers,
  albums,
  onChanged,
}: {
  spaces: OwnedSpace[];
  peers: Peer[];
  albums: Album[];
  onChanged: () => void;
}) {
  return (
    <div className="peer spaces">
      <div className="peer-head">
        <span className="peer-name">Spaces</span>
      </div>
      <p className="share-note">{SPACE_HINT}</p>
      {spaces.map((sp) => (
        <SpaceCard key={sp.id} space={sp} peers={peers} onChanged={onChanged} />
      ))}
      {peers.length === 0 && spaces.length > 0 ? (
        <p className="share-note">Pair with a hub to add someone to a space.</p>
      ) : null}
      <NewSpace albums={albums} taken={spaces.map((sp) => sp.album)} onMade={onChanged} />
    </div>
  );
}

/**
 * Whose hub a peer is (spec §9.3, "a pairing anchors naturally to a
 * contact"). Face-layer data: said by the owner, kept here, never sent to
 * that hub or any other and never told to an agent; shown only while faces
 * are on. A hub whose name matches someone named is asked about, not
 * assumed.
 */
function Whose({
  peer,
  people,
  onChanged,
}: {
  peer: Peer;
  people: NamedPerson[];
  onChanged: () => void;
}) {
  const [choosing, setChoosing] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const say = (person: string | null): void => {
    setFailed(null);
    api
      .anchorPeer(peer.id, person)
      .then(() => {
        setChoosing(false);
        onChanged();
      })
      .catch((e) => setFailed(message(e)));
  };
  const change = (): void => {
    setFailed(null);
    api
      .unanchorPeer(peer.id)
      .then(onChanged)
      .catch((e) => setFailed(message(e)));
  };

  if (peer.anchored) {
    return (
      <p className="peer-whose">
        {peer.person ? (
          <>
            This is the hub of{' '}
            <Link to={href({ kind: 'person', id: peer.person.cluster_id })}>{peer.person.name}</Link>{' '}
            in your photos.
          </>
        ) : (
          <>This hub is no one in your photos.</>
        )}{' '}
        <button onClick={change}>Change</button>
        {failed ? <span className="share-failed"> {failed}</span> : null}
      </p>
    );
  }
  const suggested = peer.suggested_person;
  if (suggested && !choosing) {
    return (
      <p className="peer-whose">
        Is this the hub of <strong>{suggested.name}</strong> in your photos?{' '}
        <button onClick={() => say(suggested.key)}>Yes</button>{' '}
        <button onClick={() => setChoosing(true)}>Someone else</button>{' '}
        <button onClick={() => say(null)}>None of them</button>
        {failed ? <span className="share-failed"> {failed}</span> : null}
      </p>
    );
  }
  if (people.length === 0) return null;
  return (
    <p className="peer-whose">
      <label>
        Whose hub is this?{' '}
        <select
          value=""
          onChange={(e) => {
            // Person keys are hex: a word cannot be one.
            if (e.target.value === 'none') say(null);
            else if (e.target.value) say(e.target.value);
          }}
        >
          <option value="">Choose someone from your photos…</option>
          {people.map((p) => (
            <option key={p.key} value={p.key}>
              {p.name}
            </option>
          ))}
          <option value="none">None of them</option>
        </select>
      </label>
      {failed ? <span className="share-failed"> {failed}</span> : null}
    </p>
  );
}

function PeerCard({
  peer,
  shares,
  spaces,
  albums,
  vaults,
  onChanged,
}: {
  peer: Peer;
  shares: OutgoingShare[];
  spaces: OwnedSpace[];
  albums: Album[];
  vaults: Vault[];
  onChanged: () => void;
}) {
  const people = useNamedPeople();
  const [incoming, setIncoming] = useState<RemoteShare[] | null>(null);
  const [reached, setReached] = useState<Reached>({ offline: false });
  const [incomingFailed, setIncomingFailed] = useState<string | null>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [audit, setAudit] = useState<PeerAuditEntry[] | null>(null);
  // The live share being changed in place, if one is.
  const [editing, setEditing] = useState<number | null>(null);
  // What each of their shares keeps on this computer.
  const [kept, setKept] = useState<Record<string, Kept>>({});
  // While originals are being collected, look again now and then: they
  // arrive with the relay's next turn, not with the click.
  const collecting = Object.values(kept).some((k) => k.keep && k.missing > 0);
  useEffect(() => {
    if (!collecting) return undefined;
    const timer = window.setTimeout(() => {
      api
        .remoteShares(peer.id)
        .then((r) => setKept(r.kept ?? {}))
        .catch(() => undefined);
    }, 4000);
    return () => window.clearTimeout(timer);
  }, [collecting, kept, peer.id]);

  // A space's members are managed with the space, not one by one here.
  const own = shares.filter((s) => s.space === null);
  const live = own.filter((s) => s.revoked_at === null);
  const revoked = own.filter((s) => s.revoked_at !== null);
  const memberOf = spaces.flatMap((sp) =>
    sp.members.filter((m) => m.peer === peer.id).map((m) => ({ space: sp, role: m.role })),
  );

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

      {peer.anchored !== undefined ? (
        <Whose peer={peer} people={people} onChanged={onChanged} />
      ) : null}

      <div className="side-h">You share with {peer.name}</div>
      {live.length === 0 && memberOf.length === 0 ? <p className="share-note">Nothing yet.</p> : null}
      {memberOf.length > 0 ? (
        <p className="share-note">
          In your spaces:{' '}
          {memberOf.map((m) => `${m.space.name ?? 'a space'} (${memberRole(m.role).toLowerCase()})`).join(', ')}.
        </p>
      ) : null}
      {live.map((s) => (
        <div key={s.id}>
          <div className="share-row">
            <span className="share-album">
              {s.name}
              {describeScope(s.scope, albums, vaults, people) !== s.name ? (
                <span className="share-scope">{describeScope(s.scope, albums, vaults, people)}</span>
              ) : null}
              {s.people ? <PeopleSay note={s.people} people={people} /> : null}
            </span>
            <span className="share-dials">
              {s.photos !== null ? `${plural(s.photos, 'photo')} · ` : ''}
              {s.sealed ? `🔒 ${s.sealed} more while unlocked · ` : ''}
              {dials(s)}
            </span>
            <label className="share-agents" title={AGENTS_HINT}>
              <input
                type="checkbox"
                checked={s.agents}
                onChange={(e) => {
                  api.setShareAgents(s.id, e.target.checked).then(onChanged).catch(() => undefined);
                }}
              />
              agents
            </label>
            {s.content === 'full' && s.space === null ? (
              <label className="share-agents" title={LOCATION_HINT}>
                <input
                  type="checkbox"
                  checked={s.keep_location}
                  onChange={(e) => {
                    api.setShareLocation(s.id, e.target.checked).then(onChanged).catch(() => undefined);
                  }}
                />
                📍 location
              </label>
            ) : null}
            {s.space === null ? (
              <button onClick={() => setEditing(editing === s.id ? null : s.id)}>Change…</button>
            ) : null}
            <button
              onClick={() => {
                api.revokeShare(s.id).then(onChanged).catch(() => undefined);
              }}
            >
              Stop sharing
            </button>
          </div>
          {editing === s.id ? (
            <NewShare
              peer={peer}
              albums={albums}
              vaults={vaults}
              editing={s}
              onShared={() => {
                setEditing(null);
                onChanged();
              }}
              onCancel={() => setEditing(null)}
            />
          ) : null}
        </div>
      ))}
      {revoked.length > 0 ? (
        <p className="share-note">
          Stopped: {revoked.map((s) => s.name).join(', ')}. What was
          already received stays with them.
        </p>
      ) : null}
      <NewShare peer={peer} albums={albums} vaults={vaults} onShared={onChanged} />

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
                  setKept(r.kept ?? {});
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
              <span className="share-album">
                {s.name ?? 'A share'}
                {s.space ? <span className="space-tag">space</span> : null}
              </span>
              <span className="share-dials">
                {s.photos} photo{s.photos === 1 ? '' : 's'} · {dials(s)}
                {s.agents ? ' · your agents may search and look' : ''}
              </span>
              <button onClick={() => setOpen(open === s.id ? null : s.id)}>
                {open === s.id ? 'Close' : 'Open'}
              </button>
            </div>
            {s.content === 'full' && peer.relay_hint ? (
              <label
                className="share-offline"
                title={`Collect its originals from ${peer.name}’s relay ahead, so they open with ${peer.name} away and the relay out of reach`}
              >
                <input
                  type="checkbox"
                  checked={kept[String(s.id)]?.keep ?? false}
                  onChange={(e) => {
                    api
                      .keepOffline(peer.id, s.id, e.target.checked)
                      .then((r) => setKept({ ...kept, [String(s.id)]: r.kept }))
                      .catch(() => undefined);
                  }}
                />
                keep its originals on this computer
                {kept[String(s.id)]?.keep
                  ? kept[String(s.id)].missing > 0
                    ? ` — ${kept[String(s.id)].originals} of ${
                        kept[String(s.id)].originals + kept[String(s.id)].missing
                      } here, collecting the rest`
                    : ` — all ${kept[String(s.id)].originals} here, ${bytes(kept[String(s.id)].bytes)}`
                  : ''}
              </label>
            ) : null}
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
        <AuditTable entries={audit} />
      )}
    </div>
  );
}

/**
 * Sharing between hubs (spec §9.2–§9.3).
 *
 * Nothing leaves this library unless it is shared here, with one named peer,
 * on three dials the owner sets — and what is in a vault never leaves through
 * a share that does not name it, nor what is marked sensitive unless chosen,
 * one by one, for a share.
 */
export function Sharing() {
  const [overview, setOverview] = useState<SharingOverview | null>(null);
  const [albums, setAlbums] = useState<Album[]>([]);
  const [vaults, setVaults] = useState<Vault[]>([]);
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
    api
      .vaults()
      .then((r) => setVaults(r.vaults))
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
          Peers know this hub by its key, not its name. Sensitive photos never leave it, whatever
          you share; a vault's photos leave only through a share that names the vault, while it is
          unlocked; faces never travel.
        </p>
        <Invite peersBefore={overview.peers.length} onPaired={load} />
        <Join onPaired={load} />
        <RelayCard addr={overview.relay.addr} status={overview.relay.status} onChanged={load} />
      </div>

      <Spaces spaces={overview.spaces} peers={overview.peers} albums={albums} onChanged={load} />

      {overview.peers.length === 0 ? (
        <p className="empty">No peers yet. Invite a hub, or paste an invite from one.</p>
      ) : (
        overview.peers.map((p) => (
          <PeerCard
            key={p.id}
            peer={p}
            albums={albums}
            vaults={vaults}
            shares={overview.shares.filter((s) => s.peer === p.id)}
            spaces={overview.spaces}
            onChanged={load}
          />
        ))
      )}
    </div>
  );
}
