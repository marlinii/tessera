import { useCallback, useEffect, useRef, useState } from 'react';

import { api } from '../api';
import type {
  BrainFamily,
  BrainInfo,
  BrainWarning,
  BrainsOverview,
  Capability,
  CapabilityState,
  Locality,
  NewBrain,
} from '../types';

const CAPABILITIES: Record<Capability, { name: string; what: string }> = {
  descriptions: { name: 'Descriptions', what: 'a sentence or two saying what each photo shows' },
  text: { name: 'Reading text', what: 'signs, tags, papers — anything written in a photo, made searchable' },
  tags: { name: 'Tags', what: 'what is in each photo: a dog, a beach, a utility pole' },
  search: { name: 'Search by meaning', what: '“a red truck at a job site”, not just the words in a file' },
  faces: { name: 'Faces', what: 'finding faces and telling people apart — only ever on this computer' },
  painting: { name: 'Painted styles', what: 'Studio redrawing a photo as watercolour, oil, pencil' },
};

const WHERE: Record<Locality, string> = {
  this_computer: 'on this computer',
  this_network: 'on your network',
  internet: 'on the internet',
};

/** Ready-made answers for the most common services. */
const PRESETS: { label: string; brain: NewBrain; needsKey: boolean; modelHint: string }[] = [
  {
    label: 'llama.cpp on this computer',
    brain: { api: 'openai', endpoint: 'http://127.0.0.1:8080/v1' },
    needsKey: false,
    modelHint: 'the model or alias it serves',
  },
  {
    label: 'LM Studio on this computer',
    brain: { api: 'openai', endpoint: 'http://127.0.0.1:1234/v1' },
    needsKey: false,
    modelHint: 'a vision model you loaded',
  },
  {
    label: 'Ollama',
    brain: { api: 'openai', endpoint: 'http://127.0.0.1:11434/v1' },
    needsKey: false,
    modelHint: 'e.g. qwen2.5vl — a “-cloud” model runs on Ollama’s servers',
  },
  {
    label: 'Anthropic (Claude)',
    brain: { api: 'anthropic', endpoint: 'https://api.anthropic.com', model: 'claude-opus-5-5' },
    needsKey: true,
    modelHint: 'claude-opus-5-5',
  },
  {
    label: 'OpenAI',
    brain: { api: 'openai', endpoint: 'https://api.openai.com/v1' },
    needsKey: true,
    modelHint: 'a vision-capable model',
  },
  {
    label: 'Another OpenAI-compatible service',
    brain: { api: 'openai', endpoint: '' },
    needsKey: false,
    modelHint: 'its model name',
  },
];

function Where({ brain }: { brain: BrainInfo }) {
  return (
    <span className={`where ${brain.locality}`}>
      {brain.locality === 'this_computer' ? '● ' : '☁ '}
      {WHERE[brain.locality]}
      {brain.locality === 'this_computer' ? '' : ` — ${brain.destination}`}
    </span>
  );
}

/**
 * The warning, before any photo leaves this computer. The owner may send
 * photos anywhere they choose; this is where they are told, plainly, what
 * that means — and where sensitive photos and vaults are separate choices.
 */
function CloudWarning({
  brain,
  capability,
  warning,
  current,
  onAccept,
  onCancel,
}: {
  brain: BrainInfo;
  capability: Capability;
  warning: BrainWarning;
  current: CapabilityState | undefined;
  onAccept: (sensitive: boolean, vaulted: boolean) => void;
  onCancel: () => void;
}) {
  const [sensitive, setSensitive] = useState(current?.reach?.sensitive ?? false);
  const [vaulted, setVaulted] = useState(current?.reach?.vaulted ?? false);
  const [understood, setUnderstood] = useState(false);
  const paragraphs = warning.text.split('\n\n');
  return (
    <div className="modal-backdrop" onClick={onCancel}>
      <div className="modal cloud-warning" onClick={(e) => e.stopPropagation()} role="alertdialog">
        <h2>⚠ {paragraphs[0]}</h2>
        <p className="cloud-what">
          You are about to let <strong>{brain.name}</strong> do <strong>{CAPABILITIES[capability].name.toLowerCase()}</strong>{' '}
          for your library. It runs {WHERE[brain.locality]}: <strong>{warning.destination}</strong>.
        </p>
        {paragraphs.slice(1).map((p, i) => (
          <p key={i}>{p}</p>
        ))}
        <p className="cloud-count">
          With nothing ticked below, <strong>{warning.held.ordinary.toLocaleString()}</strong>{' '}
          {warning.held.ordinary === 1 ? 'photo goes' : 'photos go'} now, and every ordinary photo you add later.
        </p>
        <label className="cloud-tick">
          <input type="checkbox" checked={sensitive} onChange={(e) => setSensitive(e.target.checked)} />{' '}
          <span>
            <strong>Also send photos marked sensitive, screenshots and documents</strong>
            {' — '}
            {(warning.held.sensitive + warning.held.screenshots_and_documents).toLocaleString()} now. IDs, bank
            letters, conversations, medical papers: what the library itself kept back from sharing.
          </span>
        </label>
        <label className="cloud-tick vault">
          <input type="checkbox" checked={vaulted} onChange={(e) => setVaulted(e.target.checked)} />{' '}
          <span>
            <strong>Also send photos in my vaults</strong> — {warning.held.vaulted.toLocaleString()} now, and only
            while their vault is open. You put these away so that nobody would see them. Sending them means
            whoever runs {warning.destination} can.
          </span>
        </label>
        <label className="cloud-tick understood">
          <input type="checkbox" checked={understood} onChange={(e) => setUnderstood(e.target.checked)} />{' '}
          <span>
            I understand that these photos leave this computer for {warning.destination}, and that Tessera
            cannot take them back.
          </span>
        </label>
        <div className="cloud-actions">
          <button type="button" className="danger" disabled={!understood} onClick={() => onAccept(sensitive, vaulted)}>
            Send my photos to {warning.destination}
          </button>{' '}
          <button type="button" className="primary" onClick={onCancel}>
            Keep them on this computer
          </button>
        </div>
      </div>
    </div>
  );
}

function AddService({ onAdded }: { onAdded: (b: BrainInfo) => void }) {
  const [preset, setPreset] = useState(0);
  const [endpoint, setEndpoint] = useState(PRESETS[0].brain.endpoint ?? '');
  const [model, setModel] = useState(PRESETS[0].brain.model ?? '');
  const [key, setKey] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const chosen = PRESETS[preset];

  const pick = (i: number): void => {
    setPreset(i);
    setEndpoint(PRESETS[i].brain.endpoint ?? '');
    setModel(PRESETS[i].brain.model ?? '');
    setError(null);
  };
  const add = (): void => {
    setBusy(true);
    setError(null);
    api
      .addBrain({ api: chosen.brain.api, endpoint, model, key: key || undefined, name: name || undefined })
      .then((b) => {
        setKey('');
        onAdded(b);
      })
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };
  return (
    <div className="brain-form">
      <label>
        Service{' '}
        <select value={preset} onChange={(e) => pick(Number(e.target.value))}>
          {PRESETS.map((p, i) => (
            <option key={p.label} value={i}>
              {p.label}
            </option>
          ))}
        </select>
      </label>
      <label>
        Address <input value={endpoint} onChange={(e) => setEndpoint(e.target.value)} placeholder="https://…/v1" />
      </label>
      <label>
        Model <input value={model} onChange={(e) => setModel(e.target.value)} placeholder={chosen.modelHint} />
      </label>
      <label>
        API key{' '}
        <input
          type="password"
          autoComplete="off"
          value={key}
          onChange={(e) => setKey(e.target.value)}
          placeholder={chosen.needsKey ? 'needed' : 'if it needs one'}
        />
      </label>
      <label>
        Call it <input value={name} onChange={(e) => setName(e.target.value)} placeholder="optional" />
      </label>
      <p className="brains-muted">
        The key is kept in your system keychain, never in the library. Adding a service sends nothing: Tessera
        only finds out where it really runs. You choose what it does next, and anything that would send photos off
        this computer asks you first.
      </p>
      <button type="button" disabled={busy || !endpoint || !model} onClick={add}>
        {busy ? 'Adding…' : 'Add this service'}
      </button>
      {error ? <p className="faces-error">{error}</p> : null}
    </div>
  );
}

function LocalModel({ family, onChanged }: { family: BrainFamily; onChanged: () => void }) {
  const [error, setError] = useState<string | null>(null);
  const [asked, setAsked] = useState(false);
  const get = (): void => {
    setError(null);
    api
      .addBrain({ family: family.id })
      .then(() => api.fetchBrain(family.id))
      .then(onChanged)
      .catch((e: Error) => setError(e.message));
  };
  const use = (): void => {
    api
      .addBrain({ family: family.id })
      .then(onChanged)
      .catch((e: Error) => setError(e.message));
  };
  return (
    <li className="brain-family">
      <div>
        <strong>{family.name}</strong> <span className="brains-muted">by {family.publisher}</span>
      </div>
      <div className="brains-muted">
        {family.does.map((c) => CAPABILITIES[c].name).join(', ')} · {family.size} · licence: {family.licence} ·{' '}
        <a href={family.page} target="_blank" rel="noreferrer">
          its page
        </a>
      </div>
      <div className="brain-actions">
        {!family.built ? (
          <span className="brains-muted">This build of Tessera cannot run it.</span>
        ) : family.present ? (
          <>
            <span className="where this_computer">● on this computer</span>{' '}
            <button type="button" onClick={use}>
              Use it
            </button>
          </>
        ) : family.fetching ? (
          <span>Getting it from its publisher…</span>
        ) : asked ? (
          <>
            <span>
              Download {family.size} from {family.publisher}, under its licence ({family.licence})?
            </span>{' '}
            <button type="button" className="primary" onClick={get}>
              Yes, get it
            </button>{' '}
            <button type="button" onClick={() => setAsked(false)}>
              No
            </button>
          </>
        ) : (
          <button type="button" onClick={() => setAsked(true)}>
            Get it…
          </button>
        )}
      </div>
      {family.fetch_failed ? <p className="faces-error">It could not be fetched: {family.fetch_failed}</p> : null}
      {error ? <p className="faces-error">{error}</p> : null}
    </li>
  );
}

/**
 * Brains: Tessera ships with no AI. Each thing it can do — describe, read,
 * tag, search by meaning, find faces, paint — is off until the owner adds a
 * brain for it: a model on this computer, or a service they connect.
 */
export function Brains({ onChanged }: { onChanged: () => void }) {
  const [overview, setOverview] = useState<BrainsOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tested, setTested] = useState<Record<number, string>>({});
  const [asking, setAsking] = useState<{
    capability: Capability;
    brain: BrainInfo;
    warning: BrainWarning;
  } | null>(null);
  const [tab, setTab] = useState<'local' | 'service'>('local');

  // The header says whether there is any brain, and whether photos leave:
  // it hears of every change made here. Held in a ref so a new callback
  // from the parent does not make this screen load again.
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const load = useCallback((): void => {
    api
      .brains()
      .then((o) => {
        setOverview(o);
        changed.current();
      })
      .catch((e: Error) => setError(e.message));
  }, []);
  useEffect(load, [load]);
  // While something is loading or being fetched, look again shortly.
  useEffect(() => {
    if (!overview) return;
    const busy =
      overview.capabilities.some((c) => c.status === 'loading') || overview.families.some((f) => f.fetching);
    if (!busy) return;
    const t = window.setTimeout(load, 2000);
    return () => window.clearTimeout(t);
  }, [overview, load]);

  if (!overview) return <p className="empty">{error ?? 'Loading…'}</p>;
  const byId = new Map(overview.brains.map((b) => [b.id, b]));

  const choose = (capability: Capability, id: number): void => {
    const brain = byId.get(id);
    if (!brain) return;
    setError(null);
    if (brain.locality === 'this_computer') {
      api
        .assignBrain({ capability, brain: id })
        .then(load)
        .catch((e: Error) => setError(e.message));
      return;
    }
    api
      .brainWarning(id)
      .then((warning) => setAsking({ capability, brain, warning }))
      .catch((e: Error) => setError(e.message));
  };
  const accept = (sensitive: boolean, vaulted: boolean): void => {
    if (!asking) return;
    api
      .assignBrain({
        capability: asking.capability,
        brain: asking.brain.id,
        sensitive,
        vaulted,
        accepted_warning: asking.warning.version,
      })
      .then(() => {
        setAsking(null);
        load();
      })
      .catch((e: Error) => setError(e.message));
  };
  const stop = (capability: Capability): void => {
    api
      .unassignBrain(capability)
      .then(load)
      .catch((e: Error) => setError(e.message));
  };
  const test = (b: BrainInfo): void => {
    setTested((t) => ({ ...t, [b.id]: 'Asking it about a picture Tessera drew (red and blue)…' }));
    api
      .testBrain(b.id)
      .then((r) =>
        setTested((t) => ({
          ...t,
          [b.id]: r.answer ? `It answered: “${r.answer}”` : r.ok ? 'Its files are here.' : 'Its files are not here.',
        })),
      )
      .catch((e: Error) => setTested((t) => ({ ...t, [b.id]: `⚠ ${e.message}` })));
  };
  const remove = (b: BrainInfo): void => {
    if (!window.confirm(`Remove ${b.name}? What it already did stays; it does nothing more.`)) return;
    api
      .removeBrain(b.id)
      .then(load)
      .catch((e: Error) => setError(e.message));
  };

  return (
    <div className="brains">
      <p className="brains-lead">
        Tessera has no AI of its own. Your timeline, places, albums, sharing, Studio’s plain styles and exports work
        without any. For the rest, add a <strong>brain</strong>: a model that runs on this computer, or a service you
        connect — on this computer, or on the internet with your own key. It is your choice for each capability, and
        anything that would send photos off this computer asks you first.
      </p>
      {overview.off_this_computer ? (
        <p className="security-banner warn">
          ☁ Some of your photos are being sent off this computer. Each one is recorded below.
        </p>
      ) : null}
      {error ? <p className="faces-error">{error}</p> : null}

      <section>
        <h3>What your library can do</h3>
        <ul className="capabilities">
          {overview.capabilities.map((c) => {
            const brain = c.brain === null ? undefined : byId.get(c.brain);
            const can = overview.brains.filter((b) => b.does.includes(c.capability));
            return (
              <li key={c.capability} className={brain ? 'on' : 'off'}>
                <div className="cap-head">
                  <strong>{CAPABILITIES[c.capability].name}</strong>
                  <span className="brains-muted"> — {CAPABILITIES[c.capability].what}</span>
                </div>
                {brain ? (
                  <div>
                    {brain.name} · <Where brain={brain} />
                    {c.status && c.status !== 'ready' ? (
                      <span className={`cap-status ${c.status}`}>
                        {' · '}
                        {c.status === 'loading'
                          ? 'loading…'
                          : c.status === 'missing'
                            ? 'its files are not on this computer — get it again below'
                            : 'not working'}
                      </span>
                    ) : null}
                    {c.problem ? <div className="faces-error">{c.problem}</div> : null}
                    {brain.locality !== 'this_computer' ? (
                      <div className="brains-muted">
                        {c.reach?.sensitive ? 'Sensitive photos, screenshots and documents go too. ' : ''}
                        {c.reach?.vaulted ? 'Photos in open vaults go too. ' : ''}
                        {c.held_back > 0
                          ? `${c.held_back.toLocaleString()} ${c.held_back === 1 ? 'photo is' : 'photos are'} kept back. `
                          : ''}
                        <button
                          type="button"
                          className="linklike"
                          onClick={() => choose(c.capability, brain.id)}
                        >
                          Change what it is sent
                        </button>
                      </div>
                    ) : null}
                  </div>
                ) : (
                  <div className="brains-muted">Off — no brain.</div>
                )}
                <div className="cap-actions">
                  {can.length > 0 ? (
                    <select
                      value=""
                      onChange={(e) => e.target.value && choose(c.capability, Number(e.target.value))}
                    >
                      <option value="">{brain ? 'Use another brain…' : 'Use a brain…'}</option>
                      {can
                        .filter((b) => b.id !== brain?.id)
                        .map((b) => (
                          <option key={b.id} value={b.id}>
                            {b.name} ({WHERE[b.locality]})
                          </option>
                        ))}
                    </select>
                  ) : (
                    <span className="brains-muted">
                      {c.by_service ? 'Add a model or a service below.' : 'Add a model below — this one runs only on this computer.'}
                    </span>
                  )}{' '}
                  {brain ? (
                    <button type="button" onClick={() => stop(c.capability)}>
                      Turn off
                    </button>
                  ) : null}
                </div>
              </li>
            );
          })}
        </ul>
      </section>

      <section>
        <h3>Add a brain</h3>
        <div className="tabs">
          <button type="button" className={tab === 'local' ? 'on' : ''} onClick={() => setTab('local')}>
            A model on this computer
          </button>
          <button type="button" className={tab === 'service' ? 'on' : ''} onClick={() => setTab('service')}>
            A service
          </button>
        </div>
        {tab === 'local' ? (
          <>
            <p className="brains-muted">
              Runs here; photos never leave. Nothing is downloaded unless you say so, and then only from its
              publisher.
            </p>
            <ul className="brain-families">
              {overview.families.map((f) => (
                <LocalModel key={f.id} family={f} onChanged={load} />
              ))}
            </ul>
          </>
        ) : (
          <AddService
            onAdded={() => {
              load();
            }}
          />
        )}
      </section>

      {overview.brains.length > 0 ? (
        <section>
          <h3>Your brains</h3>
          <ul className="brain-list">
            {overview.brains.map((b) => (
              <li key={b.id}>
                <div>
                  <strong>{b.name}</strong> · <Where brain={b} />
                  {b.model ? <span className="brains-muted"> · {b.model}</span> : null}
                  {b.has_key ? <span className="brains-muted"> · key in {overview.keys_place ?? 'the keychain'}</span> : null}
                </div>
                {b.problem ? <div className="faces-error">{b.problem}</div> : null}
                <div className="brain-actions">
                  <button type="button" onClick={() => test(b)}>
                    Test it
                  </button>{' '}
                  <button type="button" onClick={() => remove(b)}>
                    Remove
                  </button>{' '}
                  {tested[b.id] ? <span className="brains-muted">{tested[b.id]}</span> : null}
                </div>
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      <section>
        <h3>Photos sent off this computer</h3>
        {overview.sent.length === 0 ? (
          <p className="brains-muted">None. Every photo ever sent to a brain off this computer is listed here.</p>
        ) : (
          <ul className="brain-list">
            {overview.sent.map((s, i) => (
              <li key={i}>
                <strong>{s.photos.toLocaleString()}</strong> {s.photos === 1 ? 'photo' : 'photos'} to{' '}
                <strong>{s.destination}</strong> for {CAPABILITIES[s.capability].name.toLowerCase()} ({s.brain}) · last{' '}
                {new Date(s.last).toLocaleString()}
              </li>
            ))}
          </ul>
        )}
      </section>

      {asking ? (
        <CloudWarning
          brain={asking.brain}
          capability={asking.capability}
          warning={asking.warning}
          current={overview.capabilities.find(
            (c) => c.capability === asking.capability && c.brain === asking.brain.id,
          )}
          onAccept={accept}
          onCancel={() => setAsking(null)}
        />
      ) : null}
    </div>
  );
}
