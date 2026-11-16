import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { api } from '../api';
import type { Album, EditDraft, PhotoDetails, PhotoProvenance, PhotoReceipt, PhotoSummary, Vault } from '../types';
import { Studio } from './Studio';
import { href } from '../route';
import { Link } from './Link';

function formatTime(ms: number | null): string {
  if (ms === null) return 'Unknown date';
  return new Date(ms).toLocaleString();
}

/**
 * Whether a recognised line reads like something a person wrote.
 *
 * The recogniser returns a confidence of exactly 1.0 for everything —
 * measured on a real library — so confidence cannot rank anything. What does
 * separate the two, on burnt-in overlays, is case and digits: real lines carry
 * lower-case letters or numbers ("Index number: 985", "Marble Hill", "452"),
 * while misread foliage comes back as runs of capitals ("TEADAEAE", "HNEEWD").
 *
 * This only decides what to show first. The rest is one click away, because a
 * sign that really is all capitals is not noise, and the library should not
 * decide it never saw it.
 */
function readable(text: string): boolean {
  return /[a-z0-9]/.test(text);
}

export function PhotoDetail({
  id,
  albums,
  onClose,
  onChanged,
  onOpen,
  vaults,
  onVaulted,
  onDraft,
}: {
  /** Show a Studio draft for the owner to keep or discard. */
  onDraft: (draft: EditDraft) => void;
  id: number;
  albums: Album[];
  onClose: () => void;
  onChanged: () => void;
  /** Open a different photo in place — the burst's other frames. */
  onOpen: (id: number) => void;
  /** The vaults this photo could be put away in (spec §9.1). */
  vaults: Vault[];
  /** Called after it is put away or taken back out. */
  onVaulted: () => void;
}) {
  const [details, setDetails] = useState<PhotoDetails | null>(null);
  const [addTo, setAddTo] = useState<number | ''>('');
  const [allText, setAllText] = useState(false);
  const [saving, setSaving] = useState(false);
  const [newAsset, setNewAsset] = useState('');
  // The frames of the burst this photo is one of, kept beside the details
  // rather than inside them: stepping to the next frame reloads the details,
  // and the strip the owner is clicking through must not blink out each time.
  const [burst, setBurst] = useState<{ group: string; frames: PhotoSummary[] } | null>(null);
  const here = useRef<HTMLButtonElement | null>(null);

  // A caption from the stand-in captioner describes nothing — it is what the
  // library says when no describer is installed, and showing it as a
  // description would be the library claiming to have looked.
  const caption = useMemo(
    () => details?.captions.find((c) => !c.model.startsWith('mock')) ?? null,
    [details],
  );
  // Places come from coordinates and are corrected by renaming the place;
  // what is correctable here is what was read off the photograph.
  const assets = useMemo(
    () => (details?.entities ?? []).filter((e) => e.kind !== 'place'),
    [details],
  );
  const unreadableLines = useMemo(
    () => (details?.ocr ?? []).filter((r) => !readable(r.text)).length,
    [details],
  );

  // Opening a photo is looking at it: it is no longer a forgotten gem.
  useEffect(() => {
    api.markViewed(id).catch(() => undefined);
  }, [id]);

  // The content credential inside the file itself, whoever wrote it.
  const [provenance, setProvenance] = useState<PhotoProvenance | null>(null);
  useEffect(() => {
    let live = true;
    setProvenance(null);
    api
      .provenance(id)
      .then((p) => {
        if (live) setProvenance(p);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [id]);

  // The library's signed word for this file, checked against the file now.
  const [receipt, setReceipt] = useState<PhotoReceipt | null>(null);
  useEffect(() => {
    let live = true;
    setReceipt(null);
    api
      .receipt(id)
      .then((r) => {
        if (live) setReceipt(r);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [id]);

  useEffect(() => {
    let live = true;
    api
      .photo(id)
      .then((d) => {
        if (live) setDetails(d);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [id]);

  // Whether what is on screen describes the photo on screen. The details of
  // the frame just left stay up while the next frame's arrive — a blank panel
  // on every arrow press would be worse — but they are the wrong photo's
  // facts for a moment, so nothing may be written from them.
  const fresh = details !== null && details.photo.id === id;

  // Which burst to fetch. Keyed on the burst rather than the photo, so
  // stepping within one asks the daemon nothing.
  const groupId = details?.group && details.group.size > 1 ? details.group.id : null;

  useEffect(() => {
    if (groupId === null) {
      setBurst(null);
      return;
    }
    let live = true;
    api
      .group(groupId)
      .then((r) => {
        if (live) setBurst({ group: groupId, frames: r.photos });
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [groupId]);

  const frames = burst?.group === groupId ? burst.frames : [];
  const at = frames.findIndex((f) => f.id === id);

  const step = useCallback(
    (delta: number): void => {
      if (at < 0) return;
      const next = frames[at + delta];
      if (next) onOpen(next.id);
    },
    [at, frames, onOpen],
  );

  // Escape closes; the arrows walk the burst. Both are ignored while the
  // owner is in a text box, where an arrow key means "move the cursor" and
  // taking it would make the correction field unusable.
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') {
        onClose();
        return;
      }
      const tag = (e.target as HTMLElement | null)?.tagName ?? '';
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if (frames.length < 2) return;
      if (e.key === 'ArrowLeft') {
        e.preventDefault();
        step(-1);
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        step(1);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [frames.length, step, onClose]);

  // A burst of forty frames is wider than the strip; the frame being looked
  // at should be the one in view.
  useEffect(() => {
    here.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }, [id, frames.length]);

  const onAdd = (): void => {
    if (addTo === '') return;
    api
      .addToAlbum(addTo, id)
      .then(() => onChanged())
      .catch(() => undefined);
  };

  /**
   * Say what this photo is actually of.
   *
   * An index number is read off a photograph, and about one in sixteen is
   * read wrong — a 213 seen as a 273 — which files the photo under a pole
   * that does not exist. This is the sentence that fixes it, and it outlives
   * every later rebuild: recognition does not get to overrule the owner.
   */
  const setAssets = (labels: string[]): void => {
    if (!details || !fresh) return;
    setSaving(true);
    api
      .correctPhotoAssets(id, labels)
      .then(() => api.photo(id))
      .then((d) => {
        setDetails(d);
        onChanged();
      })
      .catch(() => undefined)
      .finally(() => setSaving(false));
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="detail-main">
          <img className="detail-img" src={api.fileUrl(id)} alt="" />
          {frames.length > 1 ? (
            <div className="burststrip">
              <button
                className="burstnav"
                onClick={() => step(-1)}
                disabled={at <= 0}
                title="Previous frame (←)"
                aria-label="Previous frame"
              >
                ‹
              </button>
              <div className="burstframes">
                {frames.map((f, i) => (
                  <button
                    key={f.id}
                    ref={f.id === id ? here : null}
                    className={`burstframe${f.id === id ? ' here' : ''}${
                      f.group_best ? ' keeper' : ''
                    }`}
                    onClick={() => onOpen(f.id)}
                    aria-current={f.id === id}
                    title={
                      f.group_best
                        ? `Frame ${i + 1} — the sharpest of this burst`
                        : `Frame ${i + 1}`
                    }
                  >
                    <img loading="lazy" src={api.thumbUrl(f.id)} alt="" />
                  </button>
                ))}
              </div>
              <button
                className="burstnav"
                onClick={() => step(1)}
                disabled={at < 0 || at >= frames.length - 1}
                title="Next frame (→)"
                aria-label="Next frame"
              >
                ›
              </button>
              <span className="burstcount">
                {at >= 0 ? `${at + 1} / ${frames.length}` : `${frames.length} frames`}
              </span>
            </div>
          ) : null}
        </div>
        <div className={`detail-side${fresh ? '' : ' stale'}`}>
          <button className="close" onClick={onClose} aria-label="Close">
            ×
          </button>
          {details ? (
            <>
              <div className="detail-path">{details.photo.file_path}</div>
              {details.group && details.group.size > 1 ? (
                <span className={`kindbadge ${details.group.best_id === id ? 'best' : ''}`}>
                  {details.group.best_id === id
                    ? `sharpest of ${details.group.size}`
                    : at >= 0
                      ? `frame ${at + 1} of ${details.group.size}`
                      : `one of ${details.group.size} in this burst`}
                </span>
              ) : null}
              {details.derived_from ? (
                <>
                  <span className={`kindbadge made ${details.derived_from.generated ? 'generated' : ''}`}>
                    {details.derived_from.generated ? 'generated by a model' : 'edited'}
                  </span>
                  <p className="derived">
                    {details.derived_from.generated
                      ? 'A model generated this picture — it is not a photograph of anything that happened. '
                      : ''}
                    Made from{' '}
                    <a
                      href="#"
                      onClick={(e) => {
                        e.preventDefault();
                        onOpen(details.derived_from!.source_id);
                      }}
                    >
                      photo #{details.derived_from.source_id}
                    </a>{' '}
                    by {details.derived_from.created_by}
                    {details.derived_from.model ? `, with ${details.derived_from.model}` : ''} — the original is
                    unchanged.
                  </p>
                </>
              ) : null}
              {provenance?.credential ? (
                <p className={`receipt ${provenance.credential.intact ? '' : 'warn'}`}>
                  {provenance.credential.intact
                    ? `✓ Carries a content credential signed by ${
                        provenance.by_this_hub
                          ? 'this library'
                          : provenance.by_peer
                            ? `${provenance.by_peer}’s library`
                            : (provenance.credential.signed_by ?? 'someone this library does not know')
                      }${provenance.credential.generated ? ', saying a model generated it' : ''}.`
                    : '⚠ Carries a content credential that no longer matches the picture — it was changed after signing.'}
                  {provenance.credential.generated && !details.derived_from?.generated
                    ? ' ⚠ Its credential says a model generated it.'
                    : ''}
                </p>
              ) : null}
              {(details.sent ?? []).length > 0 ? (
                <p className="sent-note">
                  ☁ Sent off this computer:{' '}
                  {(details.sent ?? [])
                    .map((s) => `to ${s.destination} for ${s.capability} on ${new Date(s.at).toLocaleDateString()}`)
                    .join('; ')}
                  .
                </p>
              ) : null}
              {receipt?.receipt ? (
                <p className={`receipt ${receipt.file === 'same' && receipt.signed ? '' : 'warn'}`}>
                  {!receipt.signed
                    ? '⚠ This photo’s receipt does not carry its library’s signature.'
                    : receipt.file === 'same'
                      ? `✓ The file taken in on ${new Date(receipt.receipt.received_at).toLocaleDateString()}, unchanged — signed by ${
                          receipt.by_this_hub ? 'this library' : 'another library'
                        }.`
                      : receipt.file === 'changed'
                        ? `⚠ The file on disk is no longer the one taken in on ${new Date(
                            receipt.receipt.received_at,
                          ).toLocaleDateString()}.`
                        : 'The file is not where it was; its receipt is kept.'}
                </p>
              ) : null}
              {details.appearance && details.appearance.kind !== 'photo' ? (
                <span className={`kindbadge ${details.appearance.kind}`}>
                  {details.appearance.kind}
                </span>
              ) : null}
              {caption ? (
                <p className="caption" title={caption.model}>
                  {caption.text}
                </p>
              ) : null}
              {details.tags.length > 0 ? (
                <div className="ocr">
                  <div className="ocr-h">Tags</div>
                  {details.tags.map((t) => (
                    <span
                      className={`ocr-chip ${t.source === 'user' ? 'tag-user' : ''}`}
                      key={`${t.tag}-${t.source}`}
                      title={t.source}
                    >
                      {t.tag}
                    </span>
                  ))}
                </div>
              ) : null}
              <div className="ocr">
                <div className="ocr-h">This photo is of</div>
                {assets.map((e) => (
                  <span className="assetchip" key={e.id}>
                    <Link to={href({ kind: 'asset', id: e.id })}>{e.label}</Link>
                    <button
                      className="assetdrop"
                      disabled={saving || !fresh}
                      title={`Not ${e.label} — remove it from this photo`}
                      aria-label={`Remove ${e.label}`}
                      onClick={() =>
                        setAssets(assets.filter((a) => a.id !== e.id).map((a) => a.label))
                      }
                    >
                      ×
                    </button>
                  </span>
                ))}
                <form
                  className="assetadd"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const label = newAsset.trim();
                    if (!label) return;
                    setAssets([...assets.map((a) => a.label), label]);
                    setNewAsset('');
                  }}
                >
                  <input
                    value={newAsset}
                    onChange={(e) => setNewAsset(e.target.value)}
                    placeholder={assets.length > 0 ? 'and also…' : 'pole 4471…'}
                    disabled={saving || !fresh}
                  />
                </form>
              </div>
              {details.appearance && details.appearance.colors.length > 0 ? (
                <div className="ocr">
                  <div className="ocr-h">Colors</div>
                  {details.appearance.colors.map((c) => (
                    <span className="colorchip" key={c.name}>
                      <i style={{ background: c.hex }} />
                      {c.name} · {Math.round(c.fraction * 100)}%
                    </span>
                  ))}
                </div>
              ) : null}
              {details.ocr.length > 0 ? (
                <div className="ocr">
                  <div className="ocr-h">Text in photo</div>
                  {(allText ? details.ocr : details.ocr.filter((r) => readable(r.text))).map(
                    (r, i) => (
                      <span className="ocr-chip" key={`${r.text}-${i}`}>
                        {r.text}
                      </span>
                    ),
                  )}
                  {unreadableLines > 0 ? (
                    <button className="ocr-more" onClick={() => setAllText(!allText)}>
                      {allText
                        ? 'hide unreadable fragments'
                        : `+${unreadableLines} unreadable ${
                            unreadableLines === 1 ? 'fragment' : 'fragments'
                          }`}
                    </button>
                  ) : null}
                </div>
              ) : null}
              <dl className="facts">
                <dt>Taken</dt>
                <dd>{formatTime(details.photo.taken_at)}</dd>
                {details.photo.width && details.photo.height ? (
                  <>
                    <dt>Size</dt>
                    <dd>
                      {details.photo.width} × {details.photo.height}
                    </dd>
                  </>
                ) : null}
                {details.location?.place_name ? (
                  <>
                    <dt>Place</dt>
                    <dd
                      title={
                        details.location.place_source === 'photo'
                          ? 'Read off the photo itself — the address the capture app burnt into the frame'
                          : details.location.place_source === 'geocoder'
                            ? 'Looked up from the coordinates, in a dataset of cities of 15,000 and up'
                            : undefined
                      }
                    >
                      {details.location.place_name}
                      {details.location.admin_area ? `, ${details.location.admin_area}` : ''}
                      {/*
                        * Which source named it. The two are good in different
                        * places — the dataset has never heard of the villages
                        * this library is full of, and the stamp is read by a
                        * recogniser — so the owner should be able to weigh
                        * the name rather than take it.
                        */}
                      {details.location.place_source === 'photo' ? (
                        <span className="placesrc">read off the photo</span>
                      ) : null}
                    </dd>
                  </>
                ) : null}
                <dt>Type</dt>
                <dd>{details.photo.mime}</dd>
                {details.quality ? (
                  <>
                    <dt>Sharpness</dt>
                    <dd title="measured at import — focus, exposure, resolution">
                      {Math.round(details.quality.sharpness * 100)} · exposure{' '}
                      {Math.round(details.quality.exposure * 100)}
                    </dd>
                  </>
                ) : null}
                {details.appearance ? (
                  <>
                    <dt>Aesthetic</dt>
                    <dd>{Math.round(details.appearance.aesthetic * 100)}</dd>
                  </>
                ) : null}
              </dl>

              {/*
                * Sensitivity is set automatically and overridden here (spec
                * §9.1). Sensitive is held back from every share unless the
                * owner sends it through one; the owner's word holds against
                * every later pass. A vaulted photo keeps the vault's rules.
                */}
              {details.photo.vault == null ? (
                <div className="addrow">
                  <select
                    value={details.photo.sensitivity_tier}
                    disabled={!fresh}
                    title="Sensitive photos are held back from every share unless you choose one for a share"
                    onChange={(e) => {
                      const tier = e.target.value;
                      api
                        .setSensitivity(id, tier)
                        .then(() => api.photo(id))
                        .then(setDetails)
                        .catch(() => undefined);
                    }}
                  >
                    <option value="public-ish">Not sensitive — fine to share widely</option>
                    <option value="personal">Personal — shared only where you share it</option>
                    <option value="sensitive">🔒 Sensitive — held back from every share</option>
                  </select>
                </div>
              ) : null}

              {/*
                * Putting a photo away is one control, not a menu of them:
                * which vault, or none. A photo can only be put into a vault
                * that is open — putting it somewhere sealed would mean
                * watching it vanish with no way to check it landed.
                */}
              {vaults.length > 0 ? (
                <div className="addrow">
                  <select
                    value={details.photo.vault ?? ''}
                    disabled={!fresh}
                    onChange={(e) => {
                      const to = e.target.value === '' ? null : Number(e.target.value);
                      const was = details.photo.vault ?? null;
                      const done = (): void => {
                        onVaulted();
                        if (to !== null) onClose();
                      };
                      const call =
                        to === null
                          ? api.takeOutOfVault(was ?? 0, id)
                          : api.putInVault(to, id);
                      call.then(done).catch(() => undefined);
                    }}
                  >
                    <option value="">Not put away</option>
                    {vaults
                      .filter((v) => v.unlocked || v.id === details.photo.vault)
                      .map((v) => (
                        <option key={v.id} value={v.id}>
                          Put away in {v.name}
                        </option>
                      ))}
                  </select>
                </div>
              ) : null}

              <div className="addrow">
                <select
                  value={addTo}
                  onChange={(e) => setAddTo(e.target.value === '' ? '' : Number(e.target.value))}
                >
                  <option value="">Add to album…</option>
                  {albums.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </select>
                <button onClick={onAdd} disabled={addTo === ''}>
                  Add
                </button>
              </div>

              <Studio photo={id} onDraft={onDraft} />

              {details.exif.length > 0 ? (
                <details className="exif">
                  <summary>EXIF ({details.exif.length})</summary>
                  <table>
                    <tbody>
                      {details.exif.map((x, i) => (
                        <tr key={`${x.key}-${i}`}>
                          <td>{x.key}</td>
                          <td>{x.value}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </details>
              ) : null}
            </>
          ) : (
            <p>Loading…</p>
          )}
        </div>
      </div>
    </div>
  );
}
