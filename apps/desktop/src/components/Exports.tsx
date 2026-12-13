import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import type {
  ExportChecked,
  ExportEntry,
  ExportKind,
  ExportList,
  ExportMade,
  ExportUsage,
  ReceiptTally,
} from '../types';

const KINDS: { kind: ExportKind; name: string; what: string }[] = [
  {
    kind: 'captions',
    name: 'Photos and their descriptions',
    what: 'one photo and its description a line, for tuning a vision model',
  },
  {
    kind: 'graph',
    name: 'The knowledge graph',
    what: 'places, things, events and months, and the photos each holds, for search and other tools',
  },
  {
    kind: 'questions',
    name: 'Questions and answers',
    what: 'written from the graph in the library’s own words, for teaching a small model to know your photos',
  },
  {
    kind: 'corrections',
    name: 'What you put right',
    what: 'place names and event titles you corrected, for retraining',
  },
  {
    kind: 'receipts',
    name: 'Receipts',
    what: 'this library’s signed word for when each photo was taken in',
  },
];

/** Why a dataset can have nothing in it yet. */
const NOT_YET: Record<ExportKind, string> = {
  captions: 'no photo has a description yet; they come from the description model, which this build may not have',
  graph: 'there are no photos to draw on',
  questions: 'the library has not yet summed up any event, place or month, and no photo has a description',
  corrections: 'you have not corrected a place name or an event title',
  receipts: 'no photo has a receipt yet',
};

const USAGE: { usage: ExportUsage; says: string }[] = [
  { usage: 'owner-only', says: 'For me alone' },
  { usage: 'family-use', says: 'For my family’s own use' },
  { usage: 'view-only', says: 'May be looked at, nothing more' },
  { usage: 'no-training', says: 'May be used, but not to train a model' },
];

function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function made(at: string): string {
  const date = new Date(at);
  return Number.isNaN(date.getTime()) ? at : date.toLocaleString();
}

function usageSays(usage: ExportUsage): string {
  return USAGE.find((u) => u.usage === usage)?.says ?? usage;
}

/**
 * Exports (spec §13.2): what the library knows, written out as files the
 * owner can train on or load elsewhere, signed by the library. They are
 * written beside the library and go nowhere unless the owner moves them.
 */
export function Exports() {
  const [list, setList] = useState<ExportList | null>(null);
  const [tally, setTally] = useState<ReceiptTally | null>(null);
  const [kinds, setKinds] = useState<ExportKind[]>(KINDS.map((k) => k.kind));
  const [sensitive, setSensitive] = useState(false);
  const [pictures, setPictures] = useState(false);
  const [usage, setUsage] = useState<ExportUsage>('owner-only');
  const [busy, setBusy] = useState(false);
  const [last, setLast] = useState<ExportMade | null>(null);
  const [checked, setChecked] = useState<Record<string, ExportChecked>>({});
  const [error, setError] = useState<string | null>(null);

  const load = useCallback((): void => {
    api
      .exports()
      .then(setList)
      .catch((e: Error) => setError(e.message));
    api
      .receipts()
      .then(setTally)
      .catch(() => undefined);
  }, []);
  useEffect(load, [load]);

  const toggle = (kind: ExportKind): void =>
    setKinds(kinds.includes(kind) ? kinds.filter((k) => k !== kind) : [...kinds, kind]);

  const make = (): void => {
    setBusy(true);
    setError(null);
    setLast(null);
    api
      .makeExport({ kinds, include_sensitive: sensitive, pictures, usage })
      .then((m) => {
        setLast(m);
        load();
      })
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };

  const check = (name: string): void => {
    api
      .checkExport(name)
      .then((c) => setChecked((was) => ({ ...was, [name]: c })))
      .catch((e: Error) => setError(e.message));
  };

  const remove = (entry: ExportEntry): void => {
    if (!window.confirm(`Delete the export ${entry.name}? Your library is not touched.`)) return;
    api
      .deleteExport(entry.name)
      .then(load)
      .catch((e: Error) => setError(e.message));
  };

  return (
    <div className="exports">
      <p className="exports-lead">
        An export is what your library knows, written out as plain files you can train a model on or load into
        other tools. It is written into a folder beside your library and goes nowhere unless you move it. Nothing
        in a vault is ever exported, and nothing about people: no faces, no names.
      </p>

      <section className="exports-new">
        <h3>Make an export</h3>
        <ul className="exports-kinds">
          {KINDS.map((k) => (
            <li key={k.kind}>
              <label>
                <input type="checkbox" checked={kinds.includes(k.kind)} onChange={() => toggle(k.kind)} />{' '}
                <strong>{k.name}</strong> <span className="exports-muted">({k.what})</span>
              </label>
            </li>
          ))}
        </ul>
        <label className="exports-option">
          <input type="checkbox" checked={pictures} onChange={(e) => setPictures(e.target.checked)} /> Copy the
          original photos that have descriptions into the export{' '}
          <span className="exports-muted">(it can get large)</span>
        </label>
        <label className="exports-option">
          <input type="checkbox" checked={sensitive} onChange={(e) => setSensitive(e.target.checked)} /> Include
          photos marked sensitive{' '}
          <span className="exports-muted">
            (left out unless you tick this, along with any summary written over them)
          </span>
        </label>
        <label className="exports-option">
          Allowed use{' '}
          <select value={usage} onChange={(e) => setUsage(e.target.value as ExportUsage)}>
            {USAGE.map((u) => (
              <option key={u.usage} value={u.usage}>
                {u.says}
              </option>
            ))}
          </select>{' '}
          <span className="exports-muted">(signed into the export, so it travels with it)</span>
        </label>
        <p className="exports-muted">
          Your library is encrypted where it lies; an export is not. It is plain files only you can open on this
          computer.
        </p>
        <button type="button" disabled={busy || kinds.length === 0} onClick={make}>
          {busy ? 'Writing…' : 'Make the export'}
        </button>
        {error ? <p className="faces-error">{error}</p> : null}
        {last ? (
          <div className="faces-state on">
            <strong>Written and signed.</strong> {last.report.manifest.photos} photos drawn on
            {last.report.manifest.pictures > 0 ? `, ${last.report.manifest.pictures} originals copied` : ''}. It is
            in <code>{last.path}</code>.
            {last.report.sensitive_held_back > 0 ? (
              <p className="faces-carry">
                {last.report.sensitive_held_back} sensitive photos were left out
                {last.report.summaries_held_back > 0
                  ? `, and ${last.report.summaries_held_back} summaries written over them`
                  : ''}
                .
              </p>
            ) : null}
            {last.report.empty.map((kind) => (
              <p className="faces-carry" key={kind}>
                Not written ({KINDS.find((k) => k.kind === kind)?.name.toLowerCase()}): {NOT_YET[kind]}.
              </p>
            ))}
            {last.report.pictures_missing > 0 ? (
              <p className="faces-carry">
                {last.report.pictures_missing} originals could not be copied: the file is gone, or is no longer
                the file that was imported.
              </p>
            ) : null}
          </div>
        ) : null}
      </section>

      <section className="exports-made">
        <h3>Exports beside your library</h3>
        {list === null ? (
          <p className="empty">Loading…</p>
        ) : list.exports.length === 0 ? (
          <p className="exports-muted">None yet. They are kept in {list.root}.</p>
        ) : (
          <ul className="exports-list">
            {list.exports.map((entry) => {
              const result = checked[entry.name];
              return (
                <li key={entry.name}>
                  {entry.manifest ? (
                    <>
                      <div>
                        <strong>{made(entry.manifest.made_at)}</strong> · {entry.manifest.photos} photos ·{' '}
                        {usageSays(entry.manifest.usage)}
                        {entry.manifest.includes_sensitive ? ' · includes sensitive photos' : ''}
                        {entry.by_this_hub ? '' : ' · signed by another library'}
                      </div>
                      <div className="exports-muted">
                        {entry.manifest.files
                          .map((f) => `${f.name} (${f.records} records, ${size(f.bytes)})`)
                          .join(' · ')}
                        {entry.manifest.pictures > 0 ? ` · ${entry.manifest.pictures} originals` : ''}
                      </div>
                    </>
                  ) : (
                    <div>
                      <strong>{entry.name}</strong>: {entry.problem}
                    </div>
                  )}
                  <div className="exports-muted">
                    <code>{entry.path}</code>
                  </div>
                  <div className="exports-actions">
                    {entry.manifest ? (
                      <button type="button" onClick={() => check(entry.name)}>
                        Check it
                      </button>
                    ) : null}{' '}
                    <button type="button" onClick={() => remove(entry)}>
                      Delete
                    </button>{' '}
                    {result ? (
                      result.ok ? (
                        <span className="faces-done">
                          ✓ Exactly what {result.by_this_hub ? 'this library' : 'its library'} signed.
                        </span>
                      ) : (
                        <span className="faces-warn">
                          ⚠ Not what was signed: {result.problems.join('; ')}
                        </span>
                      )
                    ) : null}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {tally ? (
        <section className="exports-receipts">
          <h3>Receipts</h3>
          <p>
            For every photo, this library signs a receipt: this exact file was taken in at this time.{' '}
            {tally.hub === null
              ? 'They start once the library has its own key, which is made when sharing first starts.'
              : `${tally.receipts.toLocaleString()} photos have one${
                  tally.owed > 0 ? `, ${tally.owed.toLocaleString()} are waiting` : ''
                }.`}
          </p>
          {tally.root ? (
            <p className="exports-muted">
              One number stands for all of them. Written down anywhere dated, it fixes every receipt in time
              without saying anything about any photo:
              <br />
              <code className="exports-root">{tally.root}</code>
            </p>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}
