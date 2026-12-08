/**
 * Which view the URL is asking for.
 *
 * A view that only exists in React state cannot be linked to, cannot be
 * reopened, and cannot be gone back from: the owner opens a pole, follows a
 * photo, presses Back, and lands at the top of the timeline. Every view that
 * can be named by an id is named in the URL instead, and the daemon serves the
 * app for unknown paths, so a link into the library works from anywhere.
 *
 * The photo overlay is a query parameter rather than a path, because it opens
 * *over* whatever view is behind it — `/asset/12?photo=88` is a photo of that
 * pole, and closing it puts the pole back, not the timeline.
 */
export type Route =
  | { kind: 'timeline' }
  | { kind: 'highlights' }
  | { kind: 'agents' }
  | { kind: 'assets' }
  | { kind: 'corrections' }
  | { kind: 'vaults' }
  | { kind: 'sharing' }
  | { kind: 'unreadable' }
  // The circles (spec §10.3), and a tie in them opened: two people together.
  | { kind: 'circles' }
  // The "you" dashboard (spec §10.6).
  | { kind: 'you' }
  // Faces on and off, and the agreement to share people (Design Law 7).
  | { kind: 'faces' }
  // The library's encryption and recovery words.
  | { kind: 'security' }
  // What the library knows, written out and signed (spec §13.2).
  | { kind: 'exports' }
  // The AI brains the owner added, and what each does (no AI ships built in).
  | { kind: 'brains' }
  // The owner's phones, sending their photos (spec §5.3).
  | { kind: 'phones' }
  | { kind: 'together'; a: number; b: number }
  | { kind: 'search'; query: string; semantic: boolean }
  | { kind: 'album'; id: number }
  | { kind: 'event'; id: number }
  | { kind: 'person'; id: number }
  | { kind: 'asset'; id: number };

export interface Place {
  route: Route;
  /** The photo open over this view, if one is. */
  photo: number | null;
}

function id(segment: string | undefined): number | null {
  if (!segment) return null;
  const n = Number(segment);
  return Number.isInteger(n) && n >= 0 ? n : null;
}

/** Read a URL into a place in the app. Anything unrecognised is the timeline. */
export function parse(url: string = window.location.href): Place {
  const u = new URL(url, window.location.origin);
  const [head, tail, third] = u.pathname.replace(/^\/+|\/+$/g, '').split('/');
  const photo = id(u.searchParams.get('photo') ?? undefined);
  const route = ((): Route => {
    switch (head) {
      case '':
        return { kind: 'timeline' };
      case 'highlights':
        return { kind: 'highlights' };
      case 'agents':
        return { kind: 'agents' };
      case 'assets':
        return { kind: 'assets' };
      case 'corrections':
        return { kind: 'corrections' };
      case 'vaults':
        return { kind: 'vaults' };
      case 'sharing':
        return { kind: 'sharing' };
      case 'unreadable':
        return { kind: 'unreadable' };
      case 'circles':
        return { kind: 'circles' };
      case 'you':
        return { kind: 'you' };
      case 'faces':
        return { kind: 'faces' };
      case 'security':
        return { kind: 'security' };
      case 'exports':
        return { kind: 'exports' };
      case 'brains':
        return { kind: 'brains' };
      case 'phones':
        return { kind: 'phones' };
      case 'together': {
        const a = id(tail);
        const b = id(third);
        return a === null || b === null ? { kind: 'circles' } : { kind: 'together', a, b };
      }
      case 'search': {
        const query = u.searchParams.get('q') ?? '';
        return query
          ? { kind: 'search', query, semantic: u.searchParams.get('semantic') === '1' }
          : { kind: 'timeline' };
      }
      case 'album':
      case 'event':
      case 'person':
      case 'asset': {
        const n = id(tail);
        return n === null ? { kind: 'timeline' } : { kind: head, id: n };
      }
      default:
        return { kind: 'timeline' };
    }
  })();
  return { route, photo };
}

/** The URL for a place — the same function the links and the history use. */
export function href(route: Route, photo: number | null = null): string {
  const query = photo === null ? '' : `${route.kind === 'search' ? '&' : '?'}photo=${photo}`;
  switch (route.kind) {
    case 'timeline':
      return `/${query}`;
    case 'search': {
      const params = new URLSearchParams({ q: route.query });
      if (route.semantic) params.set('semantic', '1');
      return `/search?${params.toString()}${query}`;
    }
    case 'album':
    case 'event':
    case 'person':
    case 'asset':
      return `/${route.kind}/${route.id}${query}`;
    case 'together':
      return `/together/${route.a}/${route.b}${query}`;
    default:
      return `/${route.kind}${query}`;
  }
}

/** Whether two routes name the same view (ignoring any open photo). */
export function same(a: Route, b: Route): boolean {
  if (a.kind !== b.kind) return false;
  if ('id' in a && 'id' in b) return a.id === b.id;
  if (a.kind === 'together' && b.kind === 'together') return a.a === b.a && a.b === b.b;
  if (a.kind === 'search' && b.kind === 'search') return a.query === b.query && a.semantic === b.semantic;
  return true;
}

const CHANGED = 'tessera:navigate';

/** Go somewhere, leaving a history entry unless `replace`. */
export function go(to: string, replace = false): void {
  if (to === window.location.pathname + window.location.search) return;
  window.history[replace ? 'replaceState' : 'pushState']({}, '', to);
  window.dispatchEvent(new Event(CHANGED));
}

/** Subscribe to where we are; fires for Back, Forward, and our own links. */
export function onPlaceChange(listener: () => void): () => void {
  window.addEventListener('popstate', listener);
  window.addEventListener(CHANGED, listener);
  return () => {
    window.removeEventListener('popstate', listener);
    window.removeEventListener(CHANGED, listener);
  };
}
