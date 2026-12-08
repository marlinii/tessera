import type {
  AgentInfo,
  Album,
  AuditEntry,
  BrainEvent,
  BrainEventDetails,
  Circles,
  ColorCount,
  ContentLevel,
  Correction,
  EnrichmentStatus,
  Entity,
  FacesStatus,
  SecurityStatus,
  BrainInfo,
  BrainWarning,
  BrainApp,
  BrainsOverview,
  Locality,
  OllamaModel,
  Capability,
  NewBrain,
  DraftAbout,
  PhotoProvenance,
  StudioDraft,
  StudioInfo,
  StudioOp,
  ExportChecked,
  ExportList,
  ExportMade,
  ExportOptions,
  PhotoReceipt,
  ReceiptTally,
  Gem,
  GrantInfo,
  MemoryLevel,
  NamedPerson,
  Overview,
  Peer,
  PeerAuditEntry,
  PeopleNote,
  Person,
  PersonFace,
  PhotoDetails,
  PhotoSummary,
  Reached,
  Kept,
  RefusedRemoval,
  RelayStatus,
  RemotePhoto,
  RemoteShare,
  Rescuable,
  Rollup,
  Scope,
  ServerEvent,
  ShareRole,
  SharingOverview,
  SourceFolder,
  Story,
  StoryKind,
  Suggestion,
  TimelinePage,
  ToolInfo,
  UnreadableFile,
  Vault,
  VaultContents,
  YouStats,
  PairedHub,
  PhoneInvite,
  PhoneList,
} from './types';

// Same origin by default: the daemon serves this app, so the API is wherever
// the app was loaded from. `VITE_TESSERA_API` overrides that for anyone
// pointing a separately-hosted UI at a daemon elsewhere; the dev server
// proxies `/api` and `/mcp` so this works there too.
const BASE: string = import.meta.env.VITE_TESSERA_API ?? '';

async function getJson<T>(path: string): Promise<T> {
  const res = await fetch(`${BASE}${path}`);
  if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
  return (await res.json()) as T;
}

async function patchJson<T>(path: string, body: unknown): Promise<T> {
  const res = await fetch(`${BASE}${path}`, {
    method: 'PATCH',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
  return (await res.json()) as T;
}

async function postJson<T>(path: string, body: unknown): Promise<T> {
  const res = await fetch(`${BASE}${path}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
  return (await res.json()) as T;
}

/**
 * A request whose refusal matters to the owner in its own words.
 *
 * Sharing answers come from *another* hub, decided by its owner: "no such
 * share" after a revocation, "this share carries previews only". A bare
 * "403 Forbidden" would throw that away.
 */
async function sendJson<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`${BASE}${path}`, {
    method,
    headers: body === undefined ? undefined : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = (await res.json().catch(() => ({}))) as { error?: string };
  if (!res.ok) throw new Error(json.error ?? `${res.status} ${res.statusText}`);
  return json as T;
}

/** Typed client for the tessera-server HTTP API + SSE event stream. */
export const api = {
  base: BASE,
  overview: (): Promise<Overview> => getJson('/api/overview'),
  timeline: (
    limit = 120,
    cursor?: { before_ts: number; before_id: number } | null,
  ): Promise<TimelinePage> =>
    getJson(
      `/api/timeline?limit=${limit}` +
        (cursor ? `&before_ts=${cursor.before_ts}&before_id=${cursor.before_id}` : ''),
    ),
  search: (q: string, limit = 200, semantic = false): Promise<PhotoSummary[]> =>
    getJson(
      `/api/search?q=${encodeURIComponent(q)}&limit=${limit}${semantic ? '&mode=semantic' : ''}`,
    ),
  highlights: (limit = 60): Promise<PhotoSummary[]> => getJson(`/api/highlights?limit=${limit}`),
  colors: (limit = 12): Promise<ColorCount[]> => getJson(`/api/colors?limit=${limit}`),
  photo: (id: number): Promise<PhotoDetails> => getJson(`/api/photos/${id}`),
  /**
   * Every frame of one burst, in capture order, with the keeper marked.
   *
   * The timeline shows a burst as a single tile and the modal opens on one
   * frame; this is what both of them are standing in front of. The count
   * comes from here rather than from whatever the page happened to hold,
   * because a burst straddles a page boundary often enough to matter.
   */
  group: (group: string): Promise<{ photos: PhotoSummary[] }> =>
    getJson(`/api/groups/${encodeURIComponent(group)}`),
  fileUrl: (id: number): string => `${BASE}/api/photos/${id}/file`,
  forgottenGems: (date: string): Promise<{ gems: Gem[] }> =>
    getJson(`/api/forgotten-gems?date=${date}`),
  /** What the library thinks is worth gathering into an album (spec §10.4). */
  suggestions: (): Promise<{ suggestions: Suggestion[] }> => getJson('/api/suggestions'),
  /** Yes makes the album; no puts the suggestion away. */
  answerSuggestion: (key: string, yes: boolean): Promise<{ album?: number }> =>
    sendJson('POST', '/api/suggestions/answer', { key, yes }),
  /** Screenshots holding a photograph still to decide (spec §10.4). */
  rescued: (): Promise<{ items: Rescuable[]; total: number }> => getJson('/api/rescued'),
  /** The photograph alone, cut from its screenshot. */
  rescuedPreviewUrl: (screenshot: number): string => `${BASE}/api/rescued/${screenshot}/preview`,
  /** Keep it: cut out and added to the library as a photo of its own. */
  keepRescued: (screenshot: number): Promise<{ photo: number }> =>
    sendJson('POST', `/api/rescued/${screenshot}`, {}),
  /** Not a photo: not offered again. */
  notAPhoto: (screenshot: number): Promise<{ photo?: number }> =>
    sendJson('DELETE', `/api/rescued/${screenshot}`),
  /** The owner opened a photo; it is no longer forgotten. */
  markViewed: (id: number): Promise<unknown> => sendJson('POST', `/api/photos/${id}/viewed`, {}),
  onThisDay: (date: string): Promise<{ years: { year: number; photos: PhotoSummary[] }[] }> =>
    getJson(`/api/on-this-day?date=${date}`),
  thumbUrl: (id: number): string => `${BASE}/api/photos/${id}/thumb`,
  albums: (): Promise<Album[]> => getJson('/api/albums'),
  album: (id: number): Promise<{ album: Album; photo_ids: number[] }> =>
    getJson(`/api/albums/${id}`),
  createAlbum: (name: string): Promise<{ id: number }> => postJson('/api/albums', { name }),
  addToAlbum: (albumId: number, photoId: number): Promise<{ status: string }> =>
    postJson(`/api/albums/${albumId}/photos`, { photo_id: photoId }),
  editDraftUrl: (token: string): string => `${BASE}/api/edits/${token}`,
  aboutDraft: (token: string): Promise<DraftAbout> => getJson(`/api/edits/${token}/about`),
  studio: (): Promise<StudioInfo> => getJson('/api/studio'),
  studioDraft: (photo: number, op: StudioOp): Promise<StudioDraft> =>
    sendJson('POST', '/api/studio/draft', { photo, op }),
  provenance: (photo: number): Promise<PhotoProvenance> => getJson(`/api/photos/${photo}/provenance`),
  keepEdit: (token: string): Promise<{ photo_id: number; file_path: string }> =>
    postJson(`/api/edits/${token}/commit`, {}),
  discardEdit: (token: string): Promise<{ discarded: boolean }> =>
    fetch(`${BASE}/api/edits/${token}`, { method: 'DELETE' }).then((r) => r.json()),
  startScan: (path: string): Promise<{ status: string }> => postJson('/api/scan', { path }),
  // Watched folders: the library keeps itself current from these (spec §5.1).
  sources: (): Promise<{ sources: SourceFolder[] }> => getJson('/api/sources'),
  enrichment: (): Promise<EnrichmentStatus> => getJson('/api/enrichment'),
  /** What is in the library that this build cannot read, and why. */
  unreadable: (limit = 200): Promise<{ files: UnreadableFile[]; decoder_version: number }> =>
    getJson(`/api/unreadable?limit=${limit}`),
  watchFolder: (path: string): Promise<{ status: string; path: string }> =>
    postJson('/api/sources', { path }),
  unwatchFolder: (path: string): Promise<unknown> =>
    fetch(`${BASE}/api/sources/${encodeURIComponent(path)}`, { method: 'DELETE' }).then((r) =>
      r.json(),
    ),
  // Vaults (spec §9.1): the parts of the library the owner has put away.
  vaults: (): Promise<{ vaults: Vault[] }> => getJson('/api/vaults'),
  vault: (id: number): Promise<{ vault: Vault; photos: PhotoSummary[] }> =>
    getJson(`/api/vaults/${id}`),
  createVault: (name: string): Promise<{ id: number }> => postJson('/api/vaults', { name }),
  renameVault: (id: number, name: string): Promise<{ status: string }> =>
    patchJson(`/api/vaults/${id}`, { name }),
  setVaultRelock: (id: number, relock: boolean): Promise<{ status: string }> =>
    patchJson(`/api/vaults/${id}`, { relock_on_restart: relock }),
  unlockVault: (id: number): Promise<{ status: string }> =>
    postJson(`/api/vaults/${id}/unlock`, {}),
  lockVault: (id: number): Promise<{ status: string }> => postJson(`/api/vaults/${id}/lock`, {}),
  /** Seal everything — the one button for "I am done looking". */
  lockAllVaults: (): Promise<{ status: string }> => postJson('/api/vaults/lock', {}),
  /** The owner's word on a photo's tier — kept against every later pass. */
  setSensitivity: (photoId: number, tier: string): Promise<{ tier: string; changed: boolean }> =>
    sendJson('PUT', `/api/photos/${photoId}/sensitivity`, { tier }),
  putInVault: (id: number, photoId: number): Promise<{ status: string }> =>
    postJson(`/api/vaults/${id}/photos`, { photo_id: photoId }),
  takeOutOfVault: (id: number, photoId: number): Promise<unknown> =>
    fetch(`${BASE}/api/vaults/${id}/photos/${photoId}`, { method: 'DELETE' }).then((r) => r.json()),
  /**
   * Delete a vault, saying what becomes of its photos.
   *
   * The disposition is not optional, here or in the daemon: "delete this
   * vault" reads two opposite ways, and the library does not get to pick one
   * on the owner's behalf.
   */
  deleteVault: (id: number, contents: VaultContents): Promise<{ photos: number }> => {
    const params = new URLSearchParams({ contents: contents.contents });
    if (contents.contents === 'move_to') params.set('to', String(contents.to));
    return fetch(`${BASE}/api/vaults/${id}?${params.toString()}`, { method: 'DELETE' }).then(
      (r) => {
        if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
        return r.json() as Promise<{ photos: number }>;
      },
    );
  },

  brainEvents: (): Promise<BrainEvent[]> => getJson('/api/brain/events'),
  brainEvent: (id: number): Promise<BrainEventDetails> => getJson(`/api/brain/events/${id}`),
  rollups: (scope: string): Promise<Rollup[]> =>
    getJson(`/api/brain/rollups/${encodeURIComponent(scope)}`),
  rebuildBrain: (): Promise<{ entities: number; events: number; rollups: number }> =>
    postJson('/api/brain/rebuild', {}),
  // The things the library learned it has photos of (spec §6 Pass 4). Agents
  // have been able to ask for these since the brain existed; so can the owner.
  entities: (kind?: string, q?: string, limit = 400): Promise<{ entities: Entity[] }> =>
    getJson(
      `/api/entities?limit=${limit}` +
        (kind ? `&kind=${encodeURIComponent(kind)}` : '') +
        (q ? `&q=${encodeURIComponent(q)}` : ''),
    ),
  entity: (id: number): Promise<{ entity: Entity; photos: PhotoSummary[] }> =>
    getJson(`/api/entities/${id}`),
  people: (): Promise<{ people: Person[] }> => getJson('/api/people'),
  person: (id: number): Promise<{ person: Person; photo_ids: number[]; hubs?: PairedHub[] }> =>
    getJson(`/api/people/${id}`),
  /** Say whose a paired hub is: a named person's key, or `null` for none of them. */
  anchorPeer: (peer: number, person: string | null): Promise<unknown> =>
    sendJson('PUT', `/api/share/peers/${peer}/person`, { person }),
  /** Forget whose a paired hub is, so it is asked again. */
  unanchorPeer: (peer: number): Promise<unknown> =>
    sendJson('DELETE', `/api/share/peers/${peer}/person`),
  circles: (): Promise<Circles> => getJson('/api/circles'),
  you: (): Promise<YouStats> => getJson('/api/you'),
  faces: (): Promise<FacesStatus> => getJson('/api/faces'),
  security: (): Promise<SecurityStatus> => getJson('/api/security'),
  brains: (): Promise<BrainsOverview> => getJson('/api/brains'),
  addBrain: (brain: NewBrain): Promise<BrainInfo> => sendJson('POST', '/api/brains', brain),
  signInToProvider: (p: {
    api: 'openai' | 'anthropic' | 'app';
    endpoint: string;
    key?: string;
  }): Promise<{
    models: string[];
    key_checked: boolean;
    about: Record<string, OllamaModel>;
    used_kept_key: boolean;
    locality: Locality;
    destination: string;
  }> =>
    sendJson('POST', '/api/brains/sign-in', p),
  brainApps: (): Promise<BrainApp[]> => getJson('/api/brains/apps'),
  appSignIn: (app: string): Promise<BrainApp> => sendJson('POST', `/api/brains/apps/${app}`),
  appCode: (app: string, code: string): Promise<BrainApp> =>
    sendJson('POST', `/api/brains/apps/${app}/code`, { code }),
  appSignOut: (app: string): Promise<BrainApp> => sendJson('DELETE', `/api/brains/apps/${app}`),
  removeBrain: (id: number): Promise<unknown> => sendJson('DELETE', `/api/brains/${id}`),
  testBrain: (id: number): Promise<{ ok: boolean | null; answer?: string; embeds?: number }> =>
    sendJson('POST', `/api/brains/${id}/test`),
  brainWarning: (id: number): Promise<BrainWarning> => getJson(`/api/brains/${id}/warning`),
  fetchBrain: (family: string): Promise<unknown> => sendJson('POST', `/api/brains/fetch/${family}`),
  assignBrain: (a: {
    capability: Capability;
    brain: number;
    sensitive?: boolean;
    vaulted?: boolean;
    accepted_warning?: string;
  }): Promise<unknown> => sendJson('PUT', '/api/brains/assign', a),
  unassignBrain: (capability: Capability): Promise<unknown> =>
    sendJson('DELETE', `/api/brains/assign/${capability}`),
  exports: (): Promise<ExportList> => getJson('/api/exports'),
  phones: (): Promise<PhoneList> => sendJson('GET', '/api/phones'),
  phoneInvite: (): Promise<PhoneInvite> => sendJson('POST', '/api/phones/invite'),
  unpairPhone: (id: number): Promise<{ unpaired: number }> =>
    sendJson('DELETE', `/api/phones/${id}`),
  makeExport: (options: ExportOptions): Promise<ExportMade> => sendJson('POST', '/api/exports', options),
  checkExport: (name: string): Promise<ExportChecked> => getJson(`/api/exports/${name}`),
  deleteExport: (name: string): Promise<unknown> => sendJson('DELETE', `/api/exports/${name}`),
  receipts: (): Promise<ReceiptTally> => getJson('/api/receipts'),
  receipt: (photo: number): Promise<PhotoReceipt> => getJson(`/api/photos/${photo}/receipt`),
  recoveryWords: (): Promise<{ words: string[]; check: number[] }> => getJson('/api/security/words'),
  confirmWords: (answers: Record<number, string>): Promise<SecurityStatus> =>
    sendJson('POST', '/api/security/words/confirmed', { answers }),
  facesOn: (): Promise<FacesStatus> => sendJson('POST', '/api/faces'),
  facesAgree: (version: string): Promise<FacesStatus> =>
    sendJson('POST', '/api/faces/consent', { version }),
  facesOff: (): Promise<FacesStatus> => sendJson('DELETE', '/api/faces'),
  facesRegion: (region: string): Promise<FacesStatus> => sendJson('POST', '/api/faces/region', { region }),
  facesResponsible: (version: string): Promise<FacesStatus> =>
    sendJson('POST', '/api/faces/responsible', { version }),
  facesRetention: (years: number): Promise<FacesStatus> => sendJson('POST', '/api/faces/retention', { years }),
  forgetPerson: (cluster: number): Promise<{ forgotten: { templates: number; anchors: number } }> =>
    sendJson('POST', `/api/people/${cluster}/forget`),
  personExportUrl: (cluster: number): string => `${BASE}/api/people/${cluster}/export`,
  together: (a: number, b: number): Promise<{ photo_ids: number[] }> =>
    getJson(`/api/people/${a}/with/${b}`),
  /**
   * Name a person. When someone else already has the name, nothing changes
   * and the answer is `same_name` — unless `merge` says whether they are
   * the same person (`true`: fold this one into them) or not.
   */
  namePerson: (
    id: number,
    name: string,
    merge?: boolean,
  ): Promise<{
    status: 'ok' | 'merged' | 'same_name';
    into?: number;
    other?: { cluster_id: number; name: string | null; photos: number | null };
  }> => sendJson('POST', `/api/people/${id}/name`, merge === undefined ? { name } : { name, merge }),
  personFaces: (id: number): Promise<{ faces: PersonFace[]; confirmed: number; unconfirmed: number }> =>
    getJson(`/api/people/${id}/faces`),
  /** "It is them": these faces, or every one still waiting. */
  confirmFaces: (id: number, faces?: number[]): Promise<{ confirmed: number }> =>
    sendJson('POST', `/api/people/${id}/confirm`, faces ? { faces } : {}),
  notThem: (face: number): Promise<{ cluster: number }> => sendJson('POST', `/api/faces/${face}/not-them`),
  faceCropUrl: (face: number): string => `${BASE}/api/faces/${face}/crop`,
  sharePeople: (): Promise<{ people: NamedPerson[] }> => getJson('/api/share/people'),

  // The owner's control surface over connected agents (spec §8, §8.7).
  mcpTools: (): Promise<{ tools: ToolInfo[] }> => getJson('/api/mcp/tools'),
  mcpAgents: (): Promise<{ agents: AgentInfo[] }> => getJson('/api/mcp/agents'),
  /** Agents with a sign-in of their own for MCP over HTTP — names, never tokens. */
  agentSignIns: (): Promise<{ tokens: { agent: string; created_at: number }[] }> =>
    getJson('/api/mcp/tokens'),
  /** A new sign-in for an agent: its token, shown this once. */
  signAgentIn: (agent: string): Promise<{ agent: string; token: string }> =>
    sendJson('POST', '/api/mcp/tokens', { agent }),
  signAgentOut: (agent: string): Promise<{ revoked: boolean }> =>
    sendJson('DELETE', `/api/mcp/tokens/${encodeURIComponent(agent)}`),
  mcpGrants: (agent: string): Promise<{ grants: GrantInfo[] }> =>
    getJson(`/api/mcp/grants/${encodeURIComponent(agent)}`),
  setGrant: (agent: string, tool: string, allowed: boolean): Promise<{ status: string }> =>
    postJson('/api/mcp/grants', { agent, tool, allowed }),
  clearGrant: (agent: string, tool: string): Promise<unknown> =>
    fetch(`${BASE}/api/mcp/grants/${encodeURIComponent(agent)}/${encodeURIComponent(tool)}`, {
      method: 'DELETE',
    }).then((r) => r.json()),
  clearAgentGrants: (agent: string): Promise<{ cleared: number }> =>
    fetch(`${BASE}/api/mcp/grants/${encodeURIComponent(agent)}`, { method: 'DELETE' }).then((r) =>
      r.json(),
    ),
  audit: (agent?: string, limit = 100): Promise<{ entries: AuditEntry[] }> =>
    getJson(`/api/mcp/audit?limit=${limit}${agent ? `&agent=${encodeURIComponent(agent)}` : ''}`),
  corrections: (limit = 50): Promise<{ corrections: Correction[] }> =>
    getJson(`/api/corrections?limit=${limit}`),
  /**
   * Put the owner's word on the record and rebuild so it takes effect at
   * once. Corrections are durable: every later rebuild re-applies them
   * (Design Law 10).
   */
  correct: (target: string, after: unknown, before?: unknown): Promise<{ status: string }> =>
    postJson('/api/corrections', { target, after, before }),
  /** "This photo is of these things" — replaces what was read off it. */
  correctPhotoAssets: (photoId: number, labels: string[]): Promise<{ status: string }> =>
    postJson('/api/corrections', {
      target: `asset-photo:${photoId}`,
      after: { assets: labels },
    }),
  /**
   * Take a correction back.
   *
   * What the library believed before the owner said anything comes back by
   * itself: the corrections that remain are folded from scratch on the
   * rebuild this triggers, so withdrawing one is deleting a sentence rather
   * than writing a second one to argue with the first.
   */
  undoCorrection: (id: number): Promise<{ status: string }> =>
    fetch(`${BASE}/api/corrections/${id}`, { method: 'DELETE' }).then((r) => {
      if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
      return r.json() as Promise<{ status: string }>;
    }),
  /** "This thing is called that" — and merges it into that thing if it exists. */
  renameAsset: (label: string, to: string): Promise<{ status: string }> =>
    postJson('/api/corrections', {
      target: `asset:${label}`,
      before: { label },
      after: { label: to },
    }),

  // Sharing between hubs (spec §9.2–§9.3).
  sharing: (): Promise<SharingOverview> => sendJson('GET', '/api/share'),
  createInvite: (minutes = 10): Promise<{ invite: string; minutes: number }> =>
    sendJson('POST', '/api/share/invites', { minutes }),
  /** An invite, or the four words of a pairing code: the server tells them apart. */
  pair: (invite: string): Promise<{ peer: Peer }> =>
    sendJson('POST', '/api/share/pair', { invite }),
  /** Four words that hand over `invite` — the same invite, so it still works once. */
  createCode: (invite: string, minutes = 10): Promise<{ code: string; minutes: number }> =>
    sendJson('POST', '/api/share/invites/code', { invite, minutes }),
  /** `text` drawn as a QR code (SVG), on this machine; an object URL to show it by. */
  qrCode: async (text: string): Promise<string> => {
    const res = await fetch(`${BASE}/api/share/qr`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ text }),
    });
    if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
    return URL.createObjectURL(await res.blob());
  },
  /** The text of the QR code in a picture — a camera frame or a file — read on this machine. */
  readQr: (picture: Blob): Promise<{ text: string | null }> =>
    fetch(`${BASE}/api/share/qr/read`, { method: 'POST', body: picture }).then(async (res) => {
      const json = (await res.json().catch(() => ({}))) as { text?: string | null; error?: string };
      if (!res.ok) throw new Error(json.error ?? `${res.status} ${res.statusText}`);
      return { text: json.text ?? null };
    }),
  unpair: (peer: number): Promise<unknown> => sendJson('DELETE', `/api/share/peers/${peer}`),
  peerAudit: (peer: number): Promise<{ entries: PeerAuditEntry[] }> =>
    sendJson('GET', `/api/share/peers/${peer}/audit`),
  share: (share: {
    scope: Scope;
    name?: string;
    peer: number;
    role: ShareRole;
    content: ContentLevel;
    memory: MemoryLevel;
    agents?: boolean;
    /** Originals keep where they were taken; they leave without it unless this is set. */
    keep_location?: boolean;
  }): Promise<{ share: number }> => sendJson('POST', '/api/share/shares', share),
  setShareAgents: (share: number, allowed: boolean): Promise<{ agents: boolean }> =>
    sendJson('PUT', `/api/share/shares/${share}/agents`, { allowed }),
  setShareLocation: (share: number, keep: boolean): Promise<{ keep_location: boolean }> =>
    sendJson('PUT', `/api/share/shares/${share}/location`, { keep }),
  previewShare: (
    scope: Scope,
    /** A live share the scope would replace: the answer then says what its peer gains and loses. */
    share?: number,
  ): Promise<{
    photos: number;
    sealed: number;
    sample: number[];
    name: string;
    people: PeopleNote | null;
    /** Sensitive photos it takes in and holds back, for the owner to send anyway. */
    sensitive_held: number[];
    change: { before: number; after: number; gained: number; lost: number } | null;
  }> => sendJson('POST', '/api/share/preview', share === undefined ? { scope } : { scope, share }),
  /** Change what a live share holds, and what it is called. */
  editShare: (
    share: number,
    edit: { scope: Scope; name?: string },
  ): Promise<{ change: { before: number; after: number; gained: number; lost: number } }> =>
    sendJson('PUT', `/api/share/shares/${share}/scope`, edit),
  tags: (limit = 300): Promise<{ tags: { tag: string; photos: number }[] }> =>
    getJson(`/api/tags?limit=${limit}`),
  revokeShare: (share: number): Promise<unknown> =>
    sendJson('DELETE', `/api/share/shares/${share}`),
  remoteShares: (peer: number): Promise<{ shares: RemoteShare[]; kept?: Record<string, Kept> } & Reached> =>
    sendJson('GET', `/api/share/peers/${peer}/remote`),
  /** Keep a peer's share here to look through offline — originals collected ahead — or stop. */
  keepOffline: (peer: number, share: number, keep: boolean): Promise<{ share: number; kept: Kept }> =>
    sendJson('PUT', `/api/share/peers/${peer}/remote/${share}/offline`, { keep }),
  remotePhotos: (
    peer: number,
    share: number,
  ): Promise<{ photos: RemotePhoto[]; not_removed?: RefusedRemoval[] } & Reached> =>
    sendJson('GET', `/api/share/peers/${peer}/remote/${share}`),
  /** The story of a space this library owns. */
  spaceStory: (space: number, kind: StoryKind): Promise<{ story: Story }> =>
    sendJson('GET', `/api/share/spaces/${space}/story?kind=${kind}`),
  spaceStoryPage: (space: number, kind: StoryKind): string =>
    `${BASE}/api/share/spaces/${space}/story.html?kind=${kind}`,
  /** The story of a peer's space this library is in, as its share shows it. */
  memberStory: (peer: number, share: number, kind: StoryKind): Promise<{ story: Story }> =>
    sendJson('GET', `/api/share/peers/${peer}/remote/${share}/story?kind=${kind}`),
  memberStoryPage: (peer: number, share: number, kind: StoryKind): string =>
    `${BASE}/api/share/peers/${peer}/remote/${share}/story.html?kind=${kind}`,
  /** Put away a refusal of a removal asked while the owner was away. */
  forgetRemoval: (peer: number, share: number, photo: string): Promise<unknown> =>
    sendJson('DELETE', `/api/share/peers/${peer}/remote/${share}/pending/${photo}`),
  remotePhotoUrl: (peer: number, share: number, photo: string, size: 'thumb' | 'full'): string =>
    `${BASE}/api/share/peers/${peer}/remote/${share}/photos/${photo}?size=${size}`,
  setRelay: (addr: string | null): Promise<{ addr: string | null }> =>
    sendJson('PUT', '/api/share/relay', { addr }),
  syncRelay: (): Promise<RelayStatus> => sendJson('POST', '/api/share/relay/sync'),
  contribute: (
    peer: number,
    share: number,
    photo: number,
  ): Promise<{ photo: string; queued: boolean }> =>
    sendJson('POST', `/api/share/peers/${peer}/remote/${share}/contribute`, { photo }),
  /** Take a photo out of a peer's space; theirs to allow, live. */
  removeFromRemote: (peer: number, share: number, photo: string): Promise<{ queued: boolean }> =>
    sendJson('POST', `/api/share/peers/${peer}/remote/${share}/remove`, { photo }),
  /** A space of an existing album, or of a new one named `name`. */
  createSpace: (space: {
    album?: number;
    name?: string;
    /** A space of someone: their sharing key. */
    person?: string;
    content: ContentLevel;
    memory: MemoryLevel;
    agents: boolean;
    keep_location?: boolean;
  }): Promise<{ space: number; album: number }> => sendJson('POST', '/api/share/spaces', space),
  /** What a space's members see: its album, and the photos of whom it is of. */
  spacePhotos: (space: number): Promise<{ photo_ids: number[] }> =>
    sendJson('GET', `/api/share/spaces/${space}/photos`),
  /** Take a photo out of a space (never out of the library). */
  spaceTakeOut: (space: number, photo: number): Promise<unknown> =>
    sendJson('DELETE', `/api/share/spaces/${space}/photos/${photo}`),
  closeSpace: (space: number): Promise<unknown> =>
    sendJson('DELETE', `/api/share/spaces/${space}`),
  setSpaceAgents: (space: number, allowed: boolean): Promise<unknown> =>
    sendJson('PUT', `/api/share/spaces/${space}/agents`, { allowed }),
  setSpaceLocation: (space: number, keep: boolean): Promise<unknown> =>
    sendJson('PUT', `/api/share/spaces/${space}/location`, { keep }),
  addSpaceMember: (space: number, peer: number, role: ShareRole): Promise<{ share: number }> =>
    sendJson('POST', `/api/share/spaces/${space}/members`, { peer, role }),
  setMemberRole: (share: number, role: ShareRole): Promise<unknown> =>
    sendJson('PUT', `/api/share/shares/${share}/role`, { role }),
  /** Take a photo out of an album — or out of the space it is. */
  removeFromAlbum: (album: number, photo: number): Promise<unknown> =>
    sendJson('DELETE', `/api/albums/${album}/photos/${photo}`),

  /** Subscribe to the live event stream; returns the `EventSource` to close. */
  subscribe: (onEvent: (e: ServerEvent) => void): EventSource => {
    const es = new EventSource(`${BASE}/api/events`);
    es.onmessage = (m: MessageEvent<string>) => {
      try {
        onEvent(JSON.parse(m.data) as ServerEvent);
      } catch {
        /* ignore malformed events */
      }
    };
    return es;
  },
};
