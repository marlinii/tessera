import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import { ShareAgreement, useFaces } from './Faces';
import type { AgentInfo, AuditEntry, Correction, GrantInfo, ToolInfo, Vault } from '../types';

const CATEGORY_ORDER: ToolInfo['category'][] = [
  'read',
  'presentation',
  'edit',
  'studio',
  'write',
  'peers',
  'faces',
];

const CATEGORY_LABEL: Record<ToolInfo['category'], string> = {
  read: 'Reading your library',
  presentation: 'Driving your screen',
  edit: 'Composing edits',
  studio: 'Studio: making new pictures from your photos (refused unless you allow them)',
  write: 'Changing your library',
  peers: 'Asking what other hubs share with you (what it asks is sent to them)',
  faces: 'People in your photos (refused unless you allow them)',
};

function when(ms: number | null): string {
  if (ms === null) return 'never';
  const delta = Date.now() - ms;
  if (delta < 60_000) return 'just now';
  if (delta < 3_600_000) return `${Math.floor(delta / 60_000)}m ago`;
  if (delta < 86_400_000) return `${Math.floor(delta / 3_600_000)}h ago`;
  return new Date(ms).toLocaleDateString();
}

/**
 * The owner's control room (spec §8, §8.7). Every tool an agent could call,
 * what it is allowed to do right now, and everything it has already done.
 *
 * The rule this view exists to make visible: permission is per agent, and the
 * owner's explicit choice always overrides the built-in default.
 */
/**
 * Each agent's own sign-in for MCP over HTTP. The token makes a harness
 * that agent, whatever it calls itself, and opens `/mcp` only — so the
 * grants below cannot be borrowed by another harness. Shown once; the
 * library keeps only a hash of it.
 */
function SignIns({ onChanged }: { onChanged: () => void }) {
  const [signed, setSigned] = useState<{ agent: string; created_at: number }[]>([]);
  const [name, setName] = useState('');
  const [made, setMade] = useState<{ agent: string; token: string } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const load = useCallback((): void => {
    api
      .agentSignIns()
      .then((r) => setSigned(r.tokens))
      .catch(() => undefined);
  }, []);
  useEffect(load, [load]);
  const endpoint = `${window.location.origin}/mcp`;

  return (
    <section className="agent-signins">
      <h3>Agents over HTTP</h3>
      <p className="agent-signins-note">
        An agent harness that speaks MCP over HTTP signs in at <code>{endpoint}</code> with a token of its own.
        The token makes it that agent and no other, and reaches nothing but MCP — so what you allow each agent
        below holds. (A harness that runs <code>tessera mcp --agent NAME</code> needs none.)
      </p>
      <form
        className="agent-signins-new"
        onSubmit={(e) => {
          e.preventDefault();
          setFailed(null);
          api
            .signAgentIn(name.trim())
            .then((r) => {
              setMade(r);
              setName('');
              load();
              onChanged();
            })
            .catch((err: Error) => setFailed(err.message));
        }}
      >
        <input placeholder="Agent’s name, e.g. claude-desktop" value={name} onChange={(e) => setName(e.target.value)} />
        <button type="submit" disabled={name.trim() === ''}>
          Make its sign-in
        </button>
        {failed ? <span className="share-failed">{failed}</span> : null}
      </form>
      {made ? (
        <div className="agent-signins-made">
          <p>
            <strong>{made.agent}</strong>’s token — shown only now; Tessera keeps a hash of it. Put it in the
            harness’s MCP settings:
          </p>
          <pre>{`URL:    ${endpoint}
Header: Authorization: Bearer ${made.token}`}</pre>
          <button
            type="button"
            onClick={() => {
              navigator.clipboard?.writeText(made.token).catch(() => undefined);
            }}
          >
            Copy the token
          </button>{' '}
          <button type="button" onClick={() => setMade(null)}>
            Done
          </button>
        </div>
      ) : null}
      {signed.length > 0 ? (
        <ul className="agent-signins-list">
          {signed.map((s) => (
            <li key={s.agent}>
              <strong>{s.agent}</strong> <span className="agent-meta">signed in since {when(s.created_at)}</span>{' '}
              <button
                type="button"
                onClick={() => {
                  api
                    .signAgentOut(s.agent)
                    .then(() => {
                      load();
                      onChanged();
                    })
                    .catch(() => undefined);
                }}
              >
                Sign out
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

export function Agents() {
  const [tools, setTools] = useState<ToolInfo[]>([]);
  const [agents, setAgents] = useState<AgentInfo[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [grants, setGrants] = useState<GrantInfo[]>([]);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [corrections, setCorrections] = useState<Correction[]>([]);
  const [vaults, setVaults] = useState<Vault[]>([]);

  const loadAgents = useCallback((): void => {
    api
      .mcpAgents()
      .then((r) => {
        setAgents(r.agents);
        setSelected((current) => current ?? r.agents[0]?.agent ?? null);
      })
      .catch(() => undefined);
  }, []);

  const loadAgentDetail = useCallback((agent: string): void => {
    api
      .mcpGrants(agent)
      .then((r) => setGrants(r.grants))
      .catch(() => undefined);
    api
      .audit(agent)
      .then((r) => setAudit(r.entries))
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    api
      .mcpTools()
      .then((r) => setTools(r.tools))
      .catch(() => undefined);
    api
      .corrections()
      .then((r) => setCorrections(r.corrections))
      .catch(() => undefined);
    api
      .vaults()
      .then((r) => setVaults(r.vaults))
      .catch(() => undefined);
    loadAgents();
  }, [loadAgents]);

  useEffect(() => {
    if (selected) loadAgentDetail(selected);
  }, [selected, loadAgentDetail]);

  const [faces, setFaces] = useFaces(false);

  const explicit = (tool: string): boolean | null =>
    grants.find((g) => g.tool === tool)?.allowed ?? null;

  const setRule = (tool: string, allowed: boolean | null): void => {
    if (!selected) return;
    const done = (): void => {
      loadAgentDetail(selected);
      loadAgents();
    };
    if (allowed === null) api.clearGrant(selected, tool).then(done).catch(() => undefined);
    else api.setGrant(selected, tool, allowed).then(done).catch(() => undefined);
  };

  if (agents.length === 0) {
    return (
      <>
        <SignIns onChanged={loadAgents} />
        <p className="empty">
          No agent has connected yet. When one does — over stdio or at{' '}
          <code>/mcp</code> — it appears here with everything it is allowed to do
          and everything it has done.
        </p>
      </>
    );
  }

  return (
    <>
      <SignIns onChanged={loadAgents} />
      <div className="agents">
        <div className="agent-list">
          {agents.map((a) => (
            <button
              key={a.agent}
              className={`navitem ${selected === a.agent ? 'active' : ''}`}
              onClick={() => setSelected(a.agent)}
            >
              <span className={`live ${a.connected ? 'on' : ''}`} />
              {a.agent}
              <span className="agent-meta">
                {a.calls} calls{a.denied > 0 ? ` · ${a.denied} refused` : ''} · {when(a.last_seen)}
              </span>
            </button>
          ))}
        </div>

        {selected ? (
          <div className="agent-detail">
            <div className="agent-head">
              <h3>{selected}</h3>
              <button
                onClick={() => {
                  api
                    .clearAgentGrants(selected)
                    .then(() => {
                      loadAgentDetail(selected);
                      loadAgents();
                    })
                    .catch(() => undefined);
                }}
              >
                Reset to defaults
              </button>
            </div>

            {CATEGORY_ORDER.map((category) => {
              const inCategory = tools.filter((t) => t.category === category);
              if (inCategory.length === 0) return null;
              return (
                <section key={category} className="tool-group">
                  <div className="side-h">{CATEGORY_LABEL[category]}</div>
                  {inCategory.map((t) => {
                    const rule = explicit(t.name);
                    const effective = rule ?? t.default_granted;
                    return (
                      <div className="tool-row" key={t.name}>
                        <div className="tool-name">
                          <code>{t.name}</code>
                          <span className={`state ${effective ? 'allowed' : 'refused'}`}>
                            {effective ? 'allowed' : 'refused'}
                          </span>
                          <span className="source">
                            {rule === null
                              ? `default${t.default_granted ? '' : ' — off unless you allow it'}`
                              : 'your choice'}
                          </span>
                        </div>
                        <p className="tool-desc">{t.description}</p>
                        <div className="tool-actions">
                          <button
                            className={rule === true ? 'on' : ''}
                            onClick={() => setRule(t.name, true)}
                          >
                            Allow
                          </button>
                          <button
                            className={rule === false ? 'on' : ''}
                            onClick={() => setRule(t.name, false)}
                          >
                            Refuse
                          </button>
                          <button disabled={rule === null} onClick={() => setRule(t.name, null)}>
                            Default
                          </button>
                        </div>
                      </div>
                    );
                  })}
                  {category === 'faces' && faces ? (
                    faces.off !== null ? (
                      <p className="tool-desc">Faces are off in this library, so these tell nothing.</p>
                    ) : faces.agreed !== null ? null : inCategory.some(
                        (t) => explicit(t.name) ?? t.default_granted,
                      ) ? (
                      <ShareAgreement
                        status={faces}
                        onAgreed={setFaces}
                        why="What an agent is told goes wherever it runs. Allowed or not, these tell nothing until you agree to share people — Tessera asks you this once."
                      />
                    ) : (
                      <p className="tool-desc">
                        Allowed, these still tell nothing until you agree to share people. Tessera asks you once — here
                        when you allow one, or under Faces.
                      </p>
                    )
                  ) : null}
                </section>
              );
            })}

            {vaults.length > 0 ? (
              <section className="tool-group">
                <div className="side-h">Your vaults</div>
                <p className="tool-desc">
                  Hidden from every agent unless you let this one in — and even then only
                  while the vault is unlocked. Letting it in means it can find and read those
                  photos; it still cannot change them, edit them or put them on your screen.
                </p>
                {vaults.map((v) => {
                  const tool = `vault:${v.id}`;
                  const letIn = explicit(tool) === true;
                  return (
                    <div className="tool-row" key={v.id}>
                      <div className="tool-name">
                        <code>{v.name}</code>
                        <span className={`state ${letIn && v.unlocked ? 'allowed' : 'refused'}`}>
                          {letIn ? (v.unlocked ? 'can see in' : 'let in — vault locked') : 'hidden'}
                        </span>
                      </div>
                      <div className="tool-actions">
                        <button className={letIn ? 'on' : ''} onClick={() => setRule(tool, true)}>
                          Let in
                        </button>
                        <button className={letIn ? '' : 'on'} onClick={() => setRule(tool, null)}>
                          Hidden
                        </button>
                      </div>
                    </div>
                  );
                })}
              </section>
            ) : null}

            <div className="side-h">What {selected} has done</div>
            {audit.length === 0 ? (
              <p className="empty">Nothing yet.</p>
            ) : (
              <table className="audit">
                <tbody>
                  {audit.map((e) => (
                    <tr key={e.id} className={e.allowed ? '' : 'denied'}>
                      <td>{new Date(e.created_at).toLocaleString()}</td>
                      <td>
                        <code>{e.tool}</code>
                      </td>
                      <td className="args">{e.args_json.slice(0, 80)}</td>
                      <td>{e.allowed ? (e.ok ? 'ok' : 'failed') : 'refused'}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}

            {corrections.length > 0 ? (
              <>
                <div className="side-h">Corrections folded into your library</div>
                <table className="audit">
                  <tbody>
                    {corrections.map((c) => (
                      <tr key={c.id}>
                        <td>{new Date(c.created_at).toLocaleString()}</td>
                        <td>
                          <code>{c.target}</code>
                        </td>
                        <td className="args">{c.after_json.slice(0, 60)}</td>
                        <td>{c.user}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </>
            ) : null}
          </div>
        ) : null}
      </div>
    </>
  );
}
