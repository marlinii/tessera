import { useEffect, useState } from 'react';

import { api } from '../api';
import type { FacesStatus } from '../types';

/** Why faces are paused, in the owner's words. */
const PAUSED: Record<NonNullable<FacesStatus['paused']>, string> = {
  wording: 'The wording below changed since you agreed, so nothing new happens until you read it again.',
  key_unavailable:
    'The key the face templates are sealed under could not be read from the system keychain — is it locked? Faces stay paused until it can; restart Tessera once it is unlocked.',
  not_loaded: 'The face detector did not load when Tessera started (see its log); agreeing again tries once more.',
  not_built: 'This build of Tessera has no face detector, so none runs.',
  no_consent: 'There is no agreement on record for the face data this library holds.',
};

function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { dateStyle: 'long', timeStyle: 'short' });
}

/**
 * Faces, on and off (Design Law 7). Off until the owner has read the consent
 * text and agreed to it; the version agreed to is recorded with the time.
 * Turning them off destroys every face template and name at once — and says
 * so before, and what went after.
 *
 * The text is the daemon's, not this screen's: what is shown is exactly what
 * the recorded version names.
 */
export function Faces({ onChanged }: { onChanged: () => void }) {
  const [status, setStatus] = useState<FacesStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [agreed, setAgreed] = useState(false);
  const [confirmOff, setConfirmOff] = useState(false);
  const [deleted, setDeleted] = useState<FacesStatus['deleted'] | null>(null);

  useEffect(() => {
    api
      .faces()
      .then(setStatus)
      .catch((e: Error) => setError(e.message));
  }, []);

  // While faces are on, the counts climb as the pass works through the
  // library; keep them current rather than showing the moment it started.
  const on = status?.on ?? false;
  useEffect(() => {
    if (!on) return;
    const timer = window.setInterval(() => {
      api
        .faces()
        .then(setStatus)
        .catch(() => undefined);
    }, 4000);
    return () => window.clearInterval(timer);
  }, [on]);

  if (error && !status) return <p className="empty">Could not read the face settings: {error}</p>;
  if (!status) return <p className="empty">Loading…</p>;

  const paragraphs = status.text.split(/\n\s*\n/).map((p) => p.trim()).filter(Boolean);
  const draft = paragraphs[0]?.startsWith('DRAFT') ? paragraphs.shift() : null;

  const turnOn = (): void => {
    setBusy(true);
    setError(null);
    api
      .facesOn(status.version)
      .then((s) => {
        setStatus(s);
        setDeleted(null);
        onChanged();
      })
      .catch((e: Error) => setError(e.message))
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
        setAgreed(false);
        onChanged();
      })
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };

  return (
    <div className="faces">
      {status.on ? (
        <div className="faces-state on">
          <strong>Faces are on.</strong> {status.faces.toLocaleString()} faces found,{' '}
          {status.people.toLocaleString()} {status.people === 1 ? 'person' : 'people'} so far
          {status.consent ? <> · you agreed on {when(status.consent.at)}</> : null}.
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
      ) : status.kept ? (
        <div className="faces-state paused">
          <strong>Faces are paused.</strong> {PAUSED[status.paused ?? 'no_consent']}{' '}
          {status.consent && status.paused === 'wording' ? <>You agreed on {when(status.consent.at)}. </> : null}
          Kept meanwhile: {status.faces.toLocaleString()} {status.faces === 1 ? 'face' : 'faces'} and{' '}
          {status.people.toLocaleString()} {status.people === 1 ? 'person' : 'people'}. Nothing new is scanned,
          no new share chooses photos by person, and agents are told nothing about people; shares you
          already made go on as they are. Turning faces off deletes it all.
        </div>
      ) : (
        <div className="faces-state">
          <strong>Faces are off.</strong> No face is looked for, and none is kept.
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
            : 'Their key could not be taken out of the keychain yet (is it locked?); Tessera destroys it the next time it starts.'}
        </p>
      ) : null}

      {draft ? <p className="faces-draft">{draft}</p> : null}

      <article className="faces-text">
        {paragraphs.map((p, i) => {
          const [first, ...rest] = p.split(/(?<=\.)\s/);
          // A paragraph that opens with a short heading sentence ("Why.")
          // shows it in bold, so the text can be scanned.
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
        <p className="faces-version">Consent text version {status.version}</p>
      </article>

      {error ? <p className="faces-error">{error}</p> : null}

      {status.available && !status.on ? (
        <div className="faces-actions">
          <label className="faces-agree">
            <input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} /> I have read
            this and agree.
          </label>
          <button type="button" disabled={!agreed || busy} onClick={turnOn}>
            {busy
              ? 'Turning on — the first time downloads the models (about 39 MB)…'
              : status.kept
                ? 'Agree and turn faces back on'
                : 'Turn faces on'}
          </button>
        </div>
      ) : null}
      {!status.available && !status.kept ? (
        <p className="empty">
          This build of Tessera has no face detector. Rebuild the daemon with <code>--features faces</code> to
          offer it.
        </p>
      ) : null}

      {status.on || status.kept ? (
        confirmOff ? (
          <div className="faces-actions">
            <p>
              This deletes {status.faces.toLocaleString()} face templates and every name you have given a
              person, now and for good. Photos stay.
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
              {status.on ? 'Keep faces on' : 'Keep them'}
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
