import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import type { FacesStatus } from '../types';

/** Why faces are on but not running, in the owner's words. */
const PAUSED: Record<NonNullable<FacesStatus['paused']>, string> = {
  loading: 'Faces are starting. The first time, Tessera downloads the face models (about 39 MB).',
  key_unavailable:
    'The key the face templates are sealed under could not be read from the system keychain — is it locked? Faces stay paused until it can; restart Tessera once it is unlocked.',
  not_loaded: 'The face detector did not load (see Tessera’s log).',
  not_built: 'This build of Tessera has no face detector, so none runs.',
};

function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { dateStyle: 'long', timeStyle: 'short' });
}

/**
 * Where faces stand — with `follow`, kept current: re-read every few seconds
 * while the pass is finding faces or the detector is loading.
 */
export function useFaces(follow = true): [FacesStatus | null, (s: FacesStatus) => void, string | null] {
  const [status, setStatus] = useState<FacesStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api
      .faces()
      .then(setStatus)
      .catch((e: Error) => setError(e.message));
  }, []);
  const busy = follow && ((status?.on ?? false) || status?.paused === 'loading');
  useEffect(() => {
    if (!busy) return undefined;
    const timer = window.setInterval(() => {
      api
        .faces()
        .then(setStatus)
        .catch(() => undefined);
    }, 3000);
    return () => window.clearInterval(timer);
  }, [busy]);
  return [status, setStatus, error];
}

/** A text from the daemon, a paragraph at a time; a short opening sentence ("Why.") in bold. */
function Paragraphs({ text }: { text: string }) {
  const paragraphs = text
    .split(/\n\s*\n/)
    .map((p) => p.trim())
    .filter(Boolean);
  return (
    <>
      {paragraphs.map((p, i) => {
        const [first, ...rest] = p.split(/(?<=\.)\s/);
        return i > 0 && first.length <= 32 ? (
          <p key={i}>
            <strong>{first}</strong> {rest.join(' ')}
          </p>
        ) : (
          <p key={i} className={i === 0 ? 'faces-title' : undefined}>
            {p}
          </p>
        );
      })}
    </>
  );
}

/**
 * The agreement to share people (Design Law 7): asked once, the first time
 * something about people would leave this computer — a share or space that
 * takes someone in, or an agent granted the face tools — and kept until
 * faces are turned off. The text is the daemon's, exactly as recorded.
 */
export function ShareAgreement({
  status,
  onAgreed,
  why,
}: {
  status: FacesStatus;
  onAgreed: (s: FacesStatus) => void;
  /** What the owner is about to do that needs it, if anything. */
  why?: string;
}) {
  const [read, setRead] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const agree = useCallback(() => {
    setBusy(true);
    setError(null);
    api
      .facesAgree(status.version)
      .then(onAgreed)
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  }, [status.version, onAgreed]);
  return (
    <div className="share-agreement">
      {why ? <p className="share-note">{why}</p> : null}
      <article className="faces-text">
        <Paragraphs text={status.text} />
      </article>
      <label className="faces-agree">
        <input type="checkbox" checked={read} onChange={(e) => setRead(e.target.checked)} /> I have read this
        and agree.
      </label>
      <button type="button" disabled={!read || busy} onClick={agree}>
        {busy ? 'Agreeing…' : 'Agree'}
      </button>
      {error ? <p className="faces-error">{error}</p> : null}
    </div>
  );
}

/**
 * Faces, on and off (Design Law 7). On unless the owner turns them off:
 * nothing about them leaves this computer, so using them here asks nothing.
 * Turning them off destroys every face template and name at once — saying
 * so before, and what went after — and they stay off until turned on again.
 * What does leave waits for the agreement to share people, asked once.
 */
export function Faces({ onChanged }: { onChanged: () => void }) {
  const [status, setStatus, loadError] = useFaces();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmOff, setConfirmOff] = useState(false);
  const [deleted, setDeleted] = useState<FacesStatus['deleted'] | null>(null);

  if (loadError && !status) return <p className="empty">Could not read the face settings: {loadError}</p>;
  if (!status) return <p className="empty">Loading…</p>;

  const turnOn = (): void => {
    setBusy(true);
    setError(null);
    api
      .facesOn()
      .then((s) => {
        setStatus(s);
        setDeleted(null);
        onChanged();
      })
      .catch((e: Error) => {
        setError(e.message);
        api.faces().then(setStatus).catch(() => undefined);
      })
      .finally(() => setBusy(false));
  };
  const turnOff = (): void => {
    setBusy(true);
    setError(null);
    api
      .facesOff()
      .then((s) => {
        setStatus(s);
        setDeleted(s.deleted ?? null);
        setConfirmOff(false);
        onChanged();
      })
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };
  const turnOnLabel = busy ? 'Turning on — the first time downloads the models (about 39 MB)…' : 'Turn faces on';

  return (
    <div className="faces">
      {status.on ? (
        <div className="faces-state on">
          <strong>Faces are on.</strong> {status.faces.toLocaleString()} faces found,{' '}
          {status.people.toLocaleString()} {status.people === 1 ? 'person' : 'people'} so far. Nothing about them
          leaves this computer unless you share it.
          {status.stand_in ? <span className="faces-warn"> Running on a stand-in detector.</span> : null}
          {status.sealed && status.key_place ? (
            <p className="faces-carry">
              🔒 Face templates are stored encrypted. Their key is kept in {status.key_place}, apart from the
              library, and is destroyed first when you turn faces off — so no copy of the database can be read
              for them after that.
            </p>
          ) : null}
          {status.earlier.waiting > 0 ? (
            <p className="faces-carry">
              Finding faces again with a new detector. Everyone you named, every face you confirmed
              and every “not them” is kept — {status.earlier.waiting.toLocaleString()}{' '}
              {status.earlier.waiting === 1 ? 'face waits' : 'faces wait'} for it to reach their photos,
              and shares by person send what they sent before meanwhile.
            </p>
          ) : null}
          {status.earlier.not_found > 0 ? (
            <p className="faces-carry">
              {status.earlier.not_found.toLocaleString()}{' '}
              {status.earlier.not_found === 1 ? 'face' : 'faces'} the earlier detector found, this one did
              not. They stay with their people, marked “earlier detector” on each person’s page, for you
              to keep or take out.
            </p>
          ) : null}
        </div>
      ) : status.off !== null ? (
        <div className="faces-state">
          <strong>Faces are off</strong> — since {when(status.off)}. No face is looked for, and none is kept.
          {status.available ? (
            <div className="faces-actions">
              <button type="button" disabled={busy} onClick={turnOn}>
                {turnOnLabel}
              </button>
            </div>
          ) : null}
        </div>
      ) : (
        <div className="faces-state paused">
          <strong>{status.paused === 'loading' ? 'Faces are on.' : 'Faces are paused.'}</strong>{' '}
          {PAUSED[status.paused ?? 'not_loaded']}
          {status.paused === 'not_built' && !status.kept ? (
            <>
              {' '}
              Rebuild the daemon with <code>--features faces</code> to run one.
            </>
          ) : null}
          {status.kept && status.paused !== 'loading' ? (
            <>
              {' '}
              Kept meanwhile: {status.faces.toLocaleString()} {status.faces === 1 ? 'face' : 'faces'} and{' '}
              {status.people.toLocaleString()} {status.people === 1 ? 'person' : 'people'}. Nothing new is
              scanned; turning faces off deletes it all.
            </>
          ) : null}
          {status.paused === 'not_loaded' ? (
            <div className="faces-actions">
              <button type="button" disabled={busy} onClick={turnOn}>
                {busy ? 'Trying…' : 'Try again'}
              </button>
            </div>
          ) : null}
        </div>
      )}

      {deleted ? (
        <p className="faces-done">
          Deleted {deleted.faces.toLocaleString()} face {deleted.faces === 1 ? 'template' : 'templates'} and{' '}
          {deleted.names.toLocaleString()} {deleted.names === 1 ? 'name' : 'names'}. Your photos are untouched.{' '}
          {deleted.scrubbed
            ? 'The database was rewritten, so nothing deleted is left in it.'
            : 'Another program has the database open, so it could not be rewritten yet; Tessera finishes that the next time it starts.'}{' '}
          {deleted.key_destroyed
            ? 'Their key was destroyed first, so no copy of the database anywhere can be read for them.'
            : 'Their key could not be taken out of the keychain yet (is it locked?); Tessera destroys it the next time it starts.'}{' '}
          Faces stay off until you turn them on again.
        </p>
      ) : null}

      {error ? <p className="faces-error">{error}</p> : null}

      <article className="faces-text">
        <Paragraphs text={status.notice} />
      </article>

      {status.off === null ? (
        <section className="faces-sharing">
          <h3>Sharing people</h3>
          {status.agreed ? (
            <>
              <p>
                You agreed on {when(status.agreed.at)} to share people: a share or space can take in photos of
                someone, and agents you grant the face tools can be told about people. It stands until you turn
                faces off.
              </p>
              <details>
                <summary>What you agreed to</summary>
                <article className="faces-text">
                  <Paragraphs text={status.text} />
                </article>
              </details>
            </>
          ) : (
            <ShareAgreement
              status={status}
              onAgreed={setStatus}
              why="Nothing about people has left this computer. Before a share takes someone in, or an agent you grant the face tools is told about people, Tessera asks you this — once. You can agree now, or when you first share."
            />
          )}
        </section>
      ) : null}

      {status.off === null ? (
        confirmOff ? (
          <div className="faces-actions">
            <p>
              This deletes {status.faces.toLocaleString()} face templates and every name you have given a
              person, now and for good. Photos stay. Faces then stay off until you turn them on again.
            </p>
            {status.person_shares.taking_in > 0 ? (
              <p className="faces-warn">
                {status.person_shares.taking_in === 1
                  ? '1 share sends photos of someone; it will stop sending them.'
                  : `${status.person_shares.taking_in} shares send photos of someone; they will stop sending them.`}
              </p>
            ) : null}
            {status.person_shares.leaving_out > 0 ? (
              <p className="faces-warn">
                {status.person_shares.leaving_out === 1
                  ? '1 share leaves someone out; it will send nothing at all, since nothing can tell who is in what.'
                  : `${status.person_shares.leaving_out} shares leave someone out; they will send nothing at all, since nothing can tell who is in what.`}{' '}
                Share again after turning faces back on.
              </p>
            ) : null}
            <button type="button" className="danger" disabled={busy} onClick={turnOff}>
              {busy ? 'Deleting…' : 'Turn off and delete'}
            </button>{' '}
            <button type="button" disabled={busy} onClick={() => setConfirmOff(false)}>
              Keep faces on
            </button>
          </div>
        ) : (
          <div className="faces-actions">
            <button type="button" onClick={() => setConfirmOff(true)}>
              Turn faces off and delete…
            </button>
          </div>
        )
      ) : null}
    </div>
  );
}
