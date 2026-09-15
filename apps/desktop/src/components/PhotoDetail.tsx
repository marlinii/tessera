import { useEffect, useState } from 'react';

import { api } from '../api';
import type { Album, PhotoDetails } from '../types';

function formatTime(ms: number | null): string {
  if (ms === null) return 'Unknown date';
  return new Date(ms).toLocaleString();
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
              {details.captions.length > 0 ? (
                <p className="caption" title={details.captions[0].model}>
                  {details.captions[0].text}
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
                  {details.ocr.map((r, i) => (
                    <span className="ocr-chip" key={`${r.text}-${i}`}>
                      {r.text}
                    </span>
                  ))}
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
