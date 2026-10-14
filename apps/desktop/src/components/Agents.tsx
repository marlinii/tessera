import { useCallback, useEffect, useState } from 'react';

import { api } from '../api';
import type { AgentInfo, AuditEntry, Correction, GrantInfo, ToolInfo, Vault } from '../types';

const CATEGORY_ORDER: ToolInfo['category'][] = [
  'read',
  'presentation',
  'edit',
  'write',
  'peers',
  'faces',
];

const CATEGORY_LABEL: Record<ToolInfo['category'], string> = {
  read: 'Reading your library',
  presentation: 'Driving your screen',
  edit: 'Composing edits',
  write: 'Changing your library',
  peers: 'Asking what other hubs share with you (what it asks is sent to them)',
  faces: 'Faces (off unless you enable them)',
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
      <p className="empty">
        No agent has connected yet. When one does — over stdio or at{' '}
        <code>/mcp</code> — it appears here with everything it is allowed to do
        and everything it has done.
      </p>
    );
  }

  return (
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
  );
}
