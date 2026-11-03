import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import type { PersonFace } from '../types';

const SHOWN = 48;

/**
 * Checking who the library filed under someone (spec §9.2).
 *
 * A share by person sends only the photos confirmed to show them, so this
 * is where a share of "Mom" is decided: each face the library matched to
 * her, cut out so the right face in a crowd is the one being judged, and
 * two answers — her, not her. "Not her" takes the face out of her entirely;
 * both can be taken back from the Corrections screen.
 */
export function PersonFaces({
  cluster,
  name,
  onSelect,
  onChanged,
}: {
  cluster: number;
  name: string | null;
  onSelect: (photo: number) => void;
  onChanged: () => void;
}) {
  const [faces, setFaces] = useState<PersonFace[] | null>(null);
  const [all, setAll] = useState(false);
  const [busy, setBusy] = useState(false);

  const load = useCallback((): void => {
    api
      .personFaces(cluster)
      .then((r) => setFaces(r.faces))
      .catch(() => setFaces([]));
  }, [cluster]);
  useEffect(load, [load]);

  if (!faces) return null;
  if (!name) {
    // Which face this is, before anything else: in a group photo the whole
    // frame does not say who is meant.
    return (
      <section className="person-faces">
        <p className="event-summary">
          Who is this? Name them above to share photos of them — and only photos you then confirm
          show them are ever sent.
        </p>
        <div className="person-faces-grid">
          {faces.slice(0, SHOWN).map((f) => (
            <figure key={f.id} className="person-face">
              <button
                type="button"
                className="person-face-img"
                title="Open the photo"
                onClick={() => onSelect(f.photo_id)}
              >
                <img src={api.faceCropUrl(f.id)} alt="A face the library has not named" loading="lazy" />
              </button>
            </figure>
          ))}
        </div>
      </section>
    );
  }
  const waiting = faces.filter((f) => !f.confirmed);
  const confirmed = faces.length - waiting.length;
  // "Yes to all" means all the owner can see — never faces off the screen.
  const shown = all ? waiting : waiting.slice(0, SHOWN);
  const act = (p: Promise<unknown>): void => {
    setBusy(true);
    p.then(() => {
      load();
      onChanged();
    })
      .catch(() => undefined)
      .finally(() => setBusy(false));
  };

  return (
    <section className="person-faces">
      <p className="event-summary">
        {confirmed} of {faces.length} {faces.length === 1 ? 'face' : 'faces'} confirmed as {name}.
        A share of {name} sends only confirmed photos.
      </p>
      {waiting.length > 0 ? (
        <>
          <div className="person-faces-head">
            <strong>
              {waiting.length} to check — is this {name}?
            </strong>
            <button
              type="button"
              disabled={busy}
              onClick={() => act(api.confirmFaces(cluster, shown.map((f) => f.id)))}
            >
              {shown.length === 1 ? 'Yes, it is' : `Yes, all ${shown.length} shown`}
            </button>
          </div>
          <div className="person-faces-grid">
            {shown.map((f) => (
              <figure key={f.id} className="person-face">
                <button
                  type="button"
                  className="person-face-img"
                  title="Open the photo"
                  onClick={() => onSelect(f.photo_id)}
                >
                  <img src={api.faceCropUrl(f.id)} alt={`A face the library thinks is ${name}`} loading="lazy" />
                  {f.earlier ? (
                    <span
                      className="person-face-earlier"
                      title="Found by the earlier detector; the new one has not found it here. ✓ keeps it, ✗ takes it out."
                    >
                      earlier detector
                    </span>
                  ) : null}
                </button>
                <figcaption>
                  <button
                    type="button"
                    disabled={busy}
                    title={`This is ${name}`}
                    onClick={() => act(api.confirmFaces(cluster, [f.id]))}
                  >
                    ✓
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    title={`This is not ${name} — take it out`}
                    onClick={() => act(api.notThem(f.id))}
                  >
                    ✗
                  </button>
                </figcaption>
              </figure>
            ))}
          </div>
          {waiting.length > SHOWN && !all ? (
            <button type="button" className="more-link" onClick={() => setAll(true)}>
              Show all {waiting.length}
            </button>
          ) : null}
        </>
      ) : faces.length > 0 ? (
        <p className="share-note">Every face here is confirmed.</p>
      ) : null}
    </section>
  );
}
