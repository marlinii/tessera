import type {
  Album,
  BrainEvent,
  BrainEventDetails,
  ColorCount,
  Overview,
  Person,
  PhotoDetails,
  PhotoSummary,
  Rollup,
  ServerEvent,
} from './types';

const BASE: string = import.meta.env.VITE_TESSERA_API ?? 'http://127.0.0.1:4321';

async function getJson<T>(path: string): Promise<T> {
  const res = await fetch(`${BASE}${path}`);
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

/** Typed client for the tessera-server HTTP API + SSE event stream. */
export const api = {
  base: BASE,
  overview: (): Promise<Overview> => getJson('/api/overview'),
  timeline: (limit = 500): Promise<PhotoSummary[]> => getJson(`/api/timeline?limit=${limit}`),
  search: (q: string, limit = 200, semantic = false): Promise<PhotoSummary[]> =>
    getJson(
      `/api/search?q=${encodeURIComponent(q)}&limit=${limit}${semantic ? '&mode=semantic' : ''}`,
    ),
  highlights: (limit = 60): Promise<PhotoSummary[]> => getJson(`/api/highlights?limit=${limit}`),
  colors: (limit = 12): Promise<ColorCount[]> => getJson(`/api/colors?limit=${limit}`),
  photo: (id: number): Promise<PhotoDetails> => getJson(`/api/photos/${id}`),
  fileUrl: (id: number): string => `${BASE}/api/photos/${id}/file`,
  thumbUrl: (id: number): string => `${BASE}/api/photos/${id}/thumb`,
  albums: (): Promise<Album[]> => getJson('/api/albums'),
  album: (id: number): Promise<{ album: Album; photo_ids: number[] }> =>
    getJson(`/api/albums/${id}`),
  createAlbum: (name: string): Promise<{ id: number }> => postJson('/api/albums', { name }),
  addToAlbum: (albumId: number, photoId: number): Promise<{ status: string }> =>
    postJson(`/api/albums/${albumId}/photos`, { photo_id: photoId }),
  editDraftUrl: (token: string): string => `${BASE}/api/edits/${token}`,
  keepEdit: (token: string): Promise<{ photo_id: number; file_path: string }> =>
    postJson(`/api/edits/${token}/commit`, {}),
  discardEdit: (token: string): Promise<{ discarded: boolean }> =>
    fetch(`${BASE}/api/edits/${token}`, { method: 'DELETE' }).then((r) => r.json()),
  startScan: (path: string): Promise<{ status: string }> => postJson('/api/scan', { path }),
  brainEvents: (): Promise<BrainEvent[]> => getJson('/api/brain/events'),
  brainEvent: (id: number): Promise<BrainEventDetails> => getJson(`/api/brain/events/${id}`),
  rollups: (scope: string): Promise<Rollup[]> =>
    getJson(`/api/brain/rollups/${encodeURIComponent(scope)}`),
  rebuildBrain: (): Promise<{ entities: number; events: number; rollups: number }> =>
    postJson('/api/brain/rebuild', {}),
  people: (): Promise<{ people: Person[] }> => getJson('/api/people'),
  person: (id: number): Promise<{ person: Person; photo_ids: number[] }> =>
    getJson(`/api/people/${id}`),
  namePerson: (id: number, name: string): Promise<{ status: string }> =>
    postJson(`/api/people/${id}/name`, { name }),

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
