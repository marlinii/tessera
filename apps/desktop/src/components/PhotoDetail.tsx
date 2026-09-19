import { useEffect, useMemo, useState } from 'react';

import { api } from '../api';
import type { Album, PhotoDetails } from '../types';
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
}: {
  id: number;
  albums: Album[];
  onClose: () => void;
  onChanged: () => void;
}) {
  const [details, setDetails] = useState<PhotoDetails | null>(null);
  const [addTo, setAddTo] = useState<number | ''>('');
  const [allText, setAllText] = useState(false);
  const [saving, setSaving] = useState(false);
  const [newAsset, setNewAsset] = useState('');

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
    if (!details) return;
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
        <img className="detail-img" src={api.fileUrl(id)} alt="" />
        <div className="detail-side">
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
                    : `1 of ${details.group.size} in this burst`}
                </span>
              ) : null}
              {details.derived_from ? (
                <p className="derived">
                  Made from photo #{details.derived_from.source_id} by{' '}
                  {details.derived_from.created_by} — the original is unchanged.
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
                      disabled={saving}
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
                    disabled={saving}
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
                    <dd>
                      {details.location.place_name}
                      {details.location.country ? `, ${details.location.country}` : ''}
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
