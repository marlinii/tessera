import { useCallback, useEffect, useRef, useState } from 'react';

import { api } from '../api';
import type {
  BrainApp,
  BrainFamily,
  BrainInfo,
  BrainProvider,
  BrainWarning,
  BrainsOverview,
  Capability,
  CapabilityState,
  Locality,
  OllamaModel,
} from '../types';

const CAPABILITIES: Record<Capability, { name: string; what: string }> = {
  descriptions: { name: 'Descriptions', what: 'a sentence or two saying what each photo shows' },
  text: { name: 'Reading text', what: 'signs, tags, papers — anything written in a photo, made searchable' },
  tags: { name: 'Tags', what: 'what is in each photo: a dog, a beach, a utility pole' },
  search: {
    name: 'Search by meaning',
    what: '“a red truck at a job site”, not just the words in a file — by a picture model on this computer, or by a service’s embedding model over each photo’s description, tags and text',
  },
  faces: { name: 'Faces', what: 'finding faces and telling people apart — only ever on this computer' },
  painting: { name: 'Painted styles', what: 'Studio redrawing a photo as watercolour, oil, pencil' },
};

const WHERE: Record<Locality, string> = {
  this_computer: 'on this computer',
  this_network: 'on your network',
  internet: 'on the internet',
};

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

/**
 * A subscription: sign in to the provider's own app from here, into a store
 * only Tessera uses. The owner goes to the provider's page in their browser;
 * Tessera relays the address and the code, and never sees a password.
 */
function PlanSignIn({ provider, onAdded }: { provider: BrainProvider; onAdded: (b: BrainInfo) => void }) {
  const [app, setApp] = useState<BrainApp | null>(null);
  const [code, setCode] = useState('');
  const [model, setModel] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = provider.endpoint;

  const load = useCallback((): void => {
    api
      .brainApps()
      .then((all) => setApp(all.find((a) => a.id === id) ?? null))
      .catch((e: Error) => setError(e.message));
  }, [id]);
  useEffect(load, [load]);
  // While a sign-in is under way, watch for it finishing.
  useEffect(() => {
    if (!app?.pending) return;
    const t = window.setTimeout(load, 2500);
    return () => window.clearTimeout(t);
  }, [app, load]);

  const act = (what: Promise<BrainApp>): void => {
    setBusy(true);
    setError(null);
    what
      .then(setApp)
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };
  const add = (): void => {
    setBusy(true);
    setError(null);
    api
      .addBrain({ api: 'app', endpoint: id, model: model || undefined })
      .then(onAdded)
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };

  if (!app) return <p className="brains-muted">{error ?? 'Looking for the app…'}</p>;
  return (
    <div className="plan-sign-in">
      {!app.installed ? (
        <p className="faces-warn">
          The provider’s app is not installed on this computer.{' '}
          <a href={provider.key_page} target="_blank" rel="noreferrer">
            Get it
          </a>
          , then come back.
        </p>
      ) : app.signed_in ? (
        <>
          <p className="faces-done">
            ✓ Signed in with {app.signed_in}, in a store only Tessera uses.{' '}
            {app.confined
              ? 'Each photo is handed over inside a sandbox: the model can see that one picture and nothing else on this computer.'
              : 'This system has no sandbox to confine it with, so only Claude Code — held to the one picture by its own rule — can be used.'}
          </p>
          <label>
            Model{' '}
            <input value={model} onChange={(e) => setModel(e.target.value)} placeholder="leave empty to use the app’s own" />
          </label>
          <button type="button" className="primary" disabled={busy} onClick={add}>
            Add this brain
          </button>{' '}
          <button type="button" disabled={busy} onClick={() => act(api.appSignOut(id))}>
            Sign out here
          </button>
        </>
      ) : app.pending ? (
        <div className="faces-state on">
          <p>
            <strong>1.</strong> Open{' '}
            <a href={app.pending.url ?? '#'} target="_blank" rel="noreferrer">
              the provider’s sign-in page
            </a>{' '}
            and sign in with your plan.
          </p>
          {app.takes_a_code ? (
            <p>
              <strong>2.</strong> It shows you a code. Paste it here:{' '}
              <input value={code} onChange={(e) => setCode(e.target.value)} autoComplete="off" />{' '}
              <button type="button" disabled={busy || !code.trim()} onClick={() => act(api.appCode(id, code))}>
                Finish signing in
              </button>
            </p>
          ) : (
            <p>
              <strong>2.</strong> Enter this one-time code there: <code className="plan-code">{app.pending.code ?? '…'}</code>
              <br />
              <span className="brains-muted">
                Only on the provider’s own page, opened from the link above. Never give it to anyone.
              </span>
            </p>
          )}
          <p className="brains-muted">Waiting for you to finish…</p>
          <button type="button" disabled={busy} onClick={() => act(api.appSignOut(id))}>
            Cancel
          </button>
        </div>
      ) : (
        <>
          <button type="button" className="primary" disabled={busy} onClick={() => act(api.appSignIn(id))}>
            {busy ? 'Starting…' : 'Sign in with your plan'}
          </button>
          {app.failed ? <p className="faces-warn">{app.failed} — try again.</p> : null}
        </>
      )}
      {error ? <p className="faces-error">{error}</p> : null}
    </div>
  );
}

/** What Ollama says a model does, in a few words for the model list. */
function modelNote(about: OllamaModel | undefined): string {
  if (!about) return '';
  if (about.retired) return ' — retired';
  const does = [about.sees_pictures ? 'sees pictures' : null, about.embeds ? 'search by meaning' : null].filter(
    Boolean,
  );
  return does.length ? ` — ${does.join(', ')}` : ' — text only';
}

/** Models that can do Tessera's work first, retired ones last. */
function byUse(models: string[], about: Record<string, OllamaModel>): string[] {
  const rank = (m: string): number => {
    const a = about[m];
    if (!a) return 1;
    if (a.retired) return 3;
    return a.sees_pictures || a.embeds ? 0 : 2;
  };
  return [...models].sort((x, y) => rank(x) - rank(y));
}

/**
 * Sign in to a provider and pick one of its models. Signing in sends the
 * key to the provider to be checked, and nothing else; no photo goes
 * anywhere until the brain is given something to do — and, off this
 * computer, not until the warning is accepted.
 */
function AddService({
  providers,
  brains,
  onAdded,
}: {
  providers: BrainProvider[];
  brains: BrainInfo[];
  onAdded: (b: BrainInfo) => void;
}) {
  const [id, setId] = useState(providers[0]?.id ?? '');
  const chosen = providers.find((p) => p.id === id) ?? providers[0];
  const [endpoint, setEndpoint] = useState(chosen?.endpoint ?? '');
  const [model, setModel] = useState(chosen?.model ?? '');
  const [key, setKey] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [signedIn, setSignedIn] = useState<{
    models: string[];
    key_checked: boolean;
    about: Record<string, OllamaModel>;
    used_kept_key: boolean;
    locality: Locality;
    destination: string;
  } | null>(
    null,
  );
  if (!chosen) return null;

  const pick = (next: string): void => {
    const p = providers.find((x) => x.id === next);
    setId(next);
    setEndpoint(p?.endpoint ?? '');
    setModel(p?.model ?? '');
    setKey('');
    setSignedIn(null);
    setError(null);
  };
  const unfilled = endpoint.includes('{');
  // A key already given for this provider serves every brain there.
  const kept = brains.some((b) => b.has_key && b.endpoint === endpoint.trim().replace(/\/+$/, ''));
  // A subscription: the provider's own app on this computer holds the
  // sign-in, so there is no address and no key to give.
  const viaApp = chosen.api === 'app';
  const signIn = (): void => {
    setBusy(true);
    setError(null);
    setSignedIn(null);
    api
      .signInToProvider({ api: chosen.api, endpoint, key: key || undefined })
      .then((r) => {
        setSignedIn(r);
        const usable = (m: string): boolean => r.models.includes(m) && !r.about[m]?.retired;
        if (!usable(model)) setModel(usable(chosen.model) ? chosen.model : '');
      })
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };
  const add = (): void => {
    setBusy(true);
    setError(null);
    api
      .addBrain({ api: chosen.api, endpoint, model, key: key || undefined, name: name || undefined })
      .then((b) => {
        setKey('');
        setSignedIn(null);
        onAdded(b);
      })
      .catch((e: Error) => setError(e.message))
      .finally(() => setBusy(false));
  };
  return (
    <div className="brain-form">
      <label>
        Provider{' '}
        <select value={id} onChange={(e) => pick(e.target.value)}>
          {providers.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
      </label>
      {chosen.note ? <p className="brains-muted">{chosen.note}</p> : null}
      {viaApp ? <PlanSignIn key={chosen.id} provider={chosen} onAdded={onAdded} /> : null}
      <label hidden={viaApp}>
        Address{' '}
        <input
          value={endpoint}
          onChange={(e) => {
            setEndpoint(e.target.value);
            setSignedIn(null);
          }}
          placeholder="https://…/v1"
        />
      </label>
      <label hidden={viaApp}>
        API key{' '}
        <input
          type="password"
          autoComplete="off"
          value={key}
          onChange={(e) => {
            setKey(e.target.value);
            setSignedIn(null);
          }}
          placeholder={
            kept
              ? 'leave empty to use the key you already gave'
              : chosen.key
                ? 'your key from this provider'
                : 'only if it needs one'
          }
        />
        {chosen.key_page ? (
          <>
            {' '}
            <a href={chosen.key_page} target="_blank" rel="noreferrer">
              Get a key
            </a>
          </>
        ) : null}
      </label>
      <button
        type="button"
        hidden={viaApp}
        disabled={busy || !endpoint || unfilled || (chosen.key && !key && !kept)}
        onClick={signIn}
      >
        {busy && !signedIn ? 'Signing in…' : 'Sign in'}
      </button>
      {unfilled ? <span className="brains-muted"> Fill in the part of the address in braces.</span> : null}
      {signedIn ? (
        <>
          <p className="faces-done">
            {viaApp
              ? '✓ The app is installed and signed in with your plan.'
              : signedIn.key_checked || (!key && !signedIn.used_kept_key)
              ? `✓ Signed in — ${signedIn.models.length.toLocaleString()} models.`
              : `${signedIn.models.length.toLocaleString()} models listed — but this provider shows its list to anyone, so your key is not checked yet. Use “Test it” after adding the brain.`}{' '}
            This runs{' '}
            {signedIn.locality === 'this_computer' ? 'on this computer' : `off this computer, at ${signedIn.destination}`}.
          </p>
          <label>
            Model{' '}
            {signedIn.models.length > 0 ? (
              <select value={model} onChange={(e) => setModel(e.target.value)}>
                <option value="">Choose a model — one that sees pictures, or an embedding model for search…</option>
                {byUse(signedIn.models, signedIn.about).map((m) => (
                  <option key={m} value={m} disabled={!!signedIn.about[m]?.retired}>
                    {m}
                    {modelNote(signedIn.about[m])}
                  </option>
                ))}
              </select>
            ) : (
              <input
                value={model}
                onChange={(e) => setModel(e.target.value)}
                placeholder={viaApp ? 'leave empty to use the app’s own' : 'its model name'}
              />
            )}
          </label>
          {signedIn.about[model] && !signedIn.about[model].sees_pictures && !signedIn.about[model].embeds ? (
            <p className="brains-muted">
              Ollama says {model} cannot see pictures and makes no embeddings, so it can do none of Tessera’s work.
              Choose one marked “sees pictures”.
            </p>
          ) : null}
          {Object.values(signedIn.about).some((a) => a.retired) ? (
            <p className="brains-muted">
              Ollama has retired the models marked “retired”; they no longer answer. You can remove them from Ollama
              with <code>ollama rm</code>.
            </p>
          ) : null}
          <label>
            Call it <input value={name} onChange={(e) => setName(e.target.value)} placeholder="optional" />
          </label>
          <button type="button" className="primary" disabled={busy || (!model && !viaApp)} onClick={add}>
            Add this brain
          </button>
        </>
      ) : viaApp ? null : (
        <p className="brains-muted">
          Or, if the provider does not list its models:{' '}
          <input value={model} onChange={(e) => setModel(e.target.value)} placeholder="type the model’s name" />{' '}
          <button type="button" disabled={busy || !endpoint || unfilled || !model} onClick={add}>
            Add without signing in
          </button>
        </p>
      )}
      <p className="brains-muted">
        With an API key: signing in sends your key to the provider to be checked, and nothing else; the key is
        then kept in your system keychain, never in the library. With a plan: you sign in on the provider’s own
        page, into a store only Tessera uses; Tessera never sees your password. Either way, no photo goes
        anywhere until you give the brain something to do, and off this computer not until you have read and
        accepted the warning.
      </p>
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
          [b.id]: r.answer
            ? `It answered: “${r.answer}”`
            : r.embeds
              ? `It makes embeddings (${r.embeds} numbers) — usable for search by meaning, not for looking at photos.`
              : r.ok
                ? 'Its files are here.'
                : 'Its files are not here.',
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
            A provider or service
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
            providers={overview.providers}
            brains={overview.brains}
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
