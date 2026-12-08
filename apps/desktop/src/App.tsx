import { useCallback, useEffect, useState, type FormEvent } from 'react';

import { api } from './api';
import type {
  Album,
  BrainEvent,
  ColorCount,
  EditDraft as Draft,
  EnrichmentStatus,
  GraphEdge,
  GraphNode,
  Overview,
  Entity,
  Person,
  PresentView,
  Rollup,
  ServerEvent,
  SourceFolder,
  TilePhoto,
  Vault,
  PairedHub,
} from './types';
import { go, href, onPlaceChange, parse, type Place, type Route } from './route';
import { ForgottenGems } from './components/ForgottenGems';
import { OnThisDay } from './components/OnThisDay';
import { Rescued } from './components/Rescued';
import { Suggestions } from './components/Suggestions';
import { PhotoGrid } from './components/PhotoGrid';
import { Assets } from './components/Assets';
import { Corrections } from './components/Corrections';
import { Sharing } from './components/Sharing';
import { Vaults } from './components/Vaults';
import { Enrichment } from './components/Enrichment';
import { Unreadable } from './components/Unreadable';
import { Link } from './components/Link';
import { PhotoDetail } from './components/PhotoDetail';
import { AlbumsPanel } from './components/Albums';
import { Agents } from './components/Agents';
import { Comparison } from './components/Comparison';
import { EditDraft } from './components/EditDraft';
import { Graph } from './components/Graph';
import { Circles } from './components/Circles';
import { You } from './components/You';
import { Faces, FacesReminder } from './components/Faces';
import { ForgetPerson } from './components/ForgetPerson';
import { Security, WordsReminder } from './components/Security';
import { Exports } from './components/Exports';
import { Brains } from './components/Brains';
import { Phones } from './components/Phones';
import { PersonFaces } from './components/PersonFaces';

type View =
  | { kind: 'timeline' }
  | { kind: 'highlights' }
  | { kind: 'search'; query: string }
  | { kind: 'album'; album: Album }
  | { kind: 'event'; event: BrainEvent; rollup: Rollup | null }
  | { kind: 'person'; person: Person; hubs?: PairedHub[] }
  // The circles (spec §10.3), and a tie in them: two people's photos together.
  | { kind: 'circles' }
  | { kind: 'together'; a: number; b: number }
  // The library read back as a life in numbers (spec §10.6).
  | { kind: 'you' }
  | { kind: 'faces' }
  | { kind: 'security' }
  | { kind: 'exports' }
  | { kind: 'brains' }
  | { kind: 'phones' }
  // A thing the library has photos of: a pole, a place (spec §6 Pass 4).
  | { kind: 'asset'; entity: Entity }
  | { kind: 'assets' }
  // Everything the owner has told the library, and the way to take it back.
  | { kind: 'corrections' }
  // The parts of the library the owner has put away (spec §9.1).
  | { kind: 'vaults' }
  // Sharing with other hubs (spec §9.2–§9.3).
  | { kind: 'sharing' }
  // What the library holds and cannot read (spec §5.1).
  | { kind: 'unreadable' }
  // The owner's control room over connected agents (spec §8.7).
  | { kind: 'agents' }
  // Views an agent can put up (spec §8.3).
  | { kind: 'results'; title: string }
  | { kind: 'comparison'; photoIds: number[] }
  | { kind: 'graph'; focus: number | null; nodes: GraphNode[]; edges: GraphEdge[] };

interface ScanState {
  active: boolean;
  text: string;
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] ?? path;
}

export default function App() {
  const [overview, setOverview] = useState<Overview>({
    photos: 0,
    albums: 0,
    entities: 0,
    events: 0,
    kinds: [],
  });
  const [albums, setAlbums] = useState<Album[]>([]);
  const [events, setEvents] = useState<BrainEvent[]>([]);
  const [people, setPeople] = useState<Person[]>([]);
  const [colors, setColors] = useState<ColorCount[]>([]);
  const [sources, setSources] = useState<SourceFolder[]>([]);
  // Which vaults exist, and which are open. An open vault changes what every
  // other view shows, so the app reloads itself whenever one is toggled.
  const [vaults, setVaults] = useState<Vault[]>([]);
  // Where the timeline has read up to, and whether there is more behind it.
  const [more, setMore] = useState<{ before_ts: number; before_id: number } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  // How much enrichment is still outstanding. Slow work is honest work: the
  // owner should be able to see it rather than wonder.
  const [pending, setPending] = useState(0);
  const [unreadable, setUnreadable] = useState(0);
  const [enrichment, setEnrichment] = useState<EnrichmentStatus | null>(null);
  // Which pass the scheduler last announced. Slow work should look like work.
  const [runningPass, setRunningPass] = useState<keyof EnrichmentStatus['pending'] | null>(null);
  const [showEnrichment, setShowEnrichment] = useState(false);
  const [photos, setPhotos] = useState<TilePhoto[]>([]);
  const [entities, setEntities] = useState<Entity[]>([]);
  const [view, setView] = useState<View>({ kind: 'timeline' });
  // Where the app is, according to the URL — the one source of truth for it.
  const [place, setPlace] = useState<Place>(() => parse());
  const [scan, setScan] = useState<ScanState | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [queryInput, setQueryInput] = useState('');
  const [semantic, setSemantic] = useState(false);
  const [scanPath, setScanPath] = useState('');

  const refreshOverview = useCallback((): void => {
    api.overview().then(setOverview).catch(() => undefined);
  }, []);

  const loadAlbums = useCallback((): void => {
    api.albums().then(setAlbums).catch(() => undefined);
  }, []);

  const loadEvents = useCallback((): void => {
    api.brainEvents().then(setEvents).catch(() => undefined);
  }, []);

  const loadPeople = useCallback((): void => {
    api
      .people()
      .then((r) => setPeople(r.people))
      .catch(() => undefined);
  }, []);

  const loadPending = useCallback((): void => {
    api
      .enrichment()
      .then((s) => {
        setPending(s.total_pending);
        setUnreadable(s.unreadable);
        setEnrichment(s);
      })
      .catch(() => undefined);
  }, []);

  const loadSources = useCallback((): void => {
    api.sources().then((r) => setSources(r.sources)).catch(() => undefined);
  }, []);

  const loadVaults = useCallback((): void => {
    api
      .vaults()
      .then((r) => setVaults(r.vaults))
      .catch(() => undefined);
  }, []);

  const loadEntities = useCallback((): void => {
    api
      .entities()
      .then((r) => setEntities(r.entities))
      .catch(() => undefined);
  }, []);

  const loadColors = useCallback((): void => {
    api.colors().then(setColors).catch(() => undefined);
  }, []);

  const showHighlights = useCallback((): void => {
    api
      .highlights()
      .then((p) => {
        setPhotos(p);
        setMore(null);
        setView({ kind: 'highlights' });
      })
      .catch(() => undefined);
  }, []);

  const showTimeline = useCallback((): void => {
    api
      .timeline()
      .then((page) => {
        setPhotos(page.photos);
        setMore(page.next);
        setView({ kind: 'timeline' });
      })
      .catch(() => undefined);
  }, []);

  /// Read the next page of the past. The cursor comes from the server, so the
  /// client never has to know how the ordering works.
  const loadMore = useCallback((): void => {
    if (!more || loadingMore) return;
    setLoadingMore(true);
    api
      .timeline(120, more)
      .then((page) => {
        setPhotos((current) => [...current, ...page.photos]);
        setMore(page.next);
      })
      .catch(() => undefined)
      .finally(() => setLoadingMore(false));
  }, [more, loadingMore]);

  const runSearch = useCallback((query: string, useSemantic: boolean): void => {
    api
      .search(query, 200, useSemantic)
      .then((p) => {
        setPhotos(p);
        setMore(null);
        setView({ kind: 'search', query });
      })
      .catch(() => undefined);
  }, []);


  const openAlbumById = useCallback((id: number): void => {
    api
      .album(id)
      .then((res) => {
        setPhotos(res.photo_ids.map((pid) => ({ id: pid })));
        setMore(null);
        setView({ kind: 'album', album: res.album });
      })
      .catch(() => undefined);
  }, []);

  const openEventById = useCallback((id: number): void => {
    api
      .brainEvent(id)
      .then((res) => {
        setPhotos(res.photo_ids.map((pid) => ({ id: pid })));
        setMore(null);
        setView({ kind: 'event', event: res.event, rollup: res.rollup });
      })
      .catch(() => undefined);
  }, []);

  const openPersonById = useCallback((id: number): void => {
    api
      .person(id)
      .then((res) => {
        setPhotos(res.photo_ids.map((pid) => ({ id: pid })));
        setMore(null);
        setView({ kind: 'person', person: res.person, hubs: res.hubs });
      })
      .catch(() => undefined);
  }, []);

  /**
   * Put the owner's name on a thing — and, when that name is another thing's
   * name, pour this one's photos into it.
   *
   * A misread index number makes a pole that does not exist. Renaming it to
   * the pole it should have been is the same act as merging them, so it is
   * the same control: one sentence, and the library stops believing in the
   * pole it invented.
   */
  const renameAsset = useCallback((label: string, to: string): void => {
    api
      .renameAsset(label, to)
      .then(() => api.entities())
      .then((r) => {
        setEntities(r.entities);
        const renamed = r.entities.find((e) => e.label === to);
        // Follow the thing to whatever it is now called — including into the
        // asset it was merged with.
        if (renamed) go(href({ kind: 'asset', id: renamed.id }), true);
        else go(href({ kind: 'assets' }), true);
      })
      .catch(() => undefined);
  }, []);

  const openAssetById = useCallback((id: number): void => {
    api
      .entity(id)
      .then((res) => {
        setPhotos(res.photos);
        setMore(null);
        setView({ kind: 'asset', entity: res.entity });
      })
      .catch(() => undefined);
  }, []);


  /**
   * A name someone else already has, waiting on the owner: the same person
   * (merge them) or two people of one name. Asked, never guessed — either
   * guess files someone wrongly, and a share by person follows the files.
   */
  const [nameClash, setNameClash] = useState<{
    person: Person;
    name: string;
    other: { cluster_id: number; name: string | null; photos: number | null };
  } | null>(null);

  const renamePerson = useCallback(
    (person: Person, name: string, merge?: boolean): void => {
      api
        .namePerson(person.cluster_id, name, merge)
        .then((r) => {
          if (r.status === 'same_name' && r.other) {
            setNameClash({ person, name, other: r.other });
            return;
          }
          setNameClash(null);
          loadPeople();
          if (r.status === 'merged' && r.into !== undefined) {
            setScan({ active: false, text: `${person.display_name ?? `Person ${person.cluster_id}`} is now part of ${name}` });
            window.setTimeout(() => setScan(null), 6000);
            go(href({ kind: 'person', id: r.into }));
          } else {
            setView((v) => ({
              kind: 'person',
              person: { ...person, display_name: name },
              hubs: v.kind === 'person' ? v.hubs : undefined,
            }));
          }
        })
        .catch(() => undefined);
    },
    [loadPeople],
  );


  const createAlbum = useCallback(
    (name: string): void => {
      api
        .createAlbum(name)
        .then(() => loadAlbums())
        .catch(() => undefined);
    },
    [loadAlbums],
  );

  useEffect(() => {
    refreshOverview();
    loadAlbums();
    loadEvents();
    loadPeople();
    loadEntities();
    loadColors();
    loadSources();
    loadVaults();
    loadPending();
  }, [
    refreshOverview,
    loadAlbums,
    loadEvents,
    loadPeople,
    loadEntities,
    loadColors,
    loadSources,
    loadVaults,
    loadPending,
  ]);

  // Back, Forward, a pasted link, a link from an agent: all of them arrive
  // here, and all of them are the same thing — a URL to open.
  useEffect(() => onPlaceChange(() => setPlace(parse())), []);

  /** Open what a URL asks for. */
  const openRoute = useCallback(
    (route: Route): void => {
      switch (route.kind) {
        case 'timeline':
          showTimeline();
          break;
        case 'highlights':
          showHighlights();
          break;
        case 'agents':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'agents' });
          break;
        case 'assets':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'assets' });
          loadEntities();
          break;
        case 'corrections':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'corrections' });
          break;
        case 'vaults':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'vaults' });
          loadVaults();
          break;
        case 'sharing':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'sharing' });
          break;
        case 'unreadable':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'unreadable' });
          loadPending();
          break;
        case 'search':
          setQueryInput(route.query);
          setSemantic(route.semantic);
          runSearch(route.query, route.semantic);
          break;
        case 'album':
          openAlbumById(route.id);
          break;
        case 'event':
          openEventById(route.id);
          break;
        case 'person':
          openPersonById(route.id);
          break;
        case 'circles':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'circles' });
          break;
        case 'you':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'you' });
          break;
        case 'faces':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'faces' });
          break;
        case 'security':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'security' });
          break;
        case 'exports':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'exports' });
          break;
        case 'brains':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'brains' });
          break;
        case 'phones':
          setPhotos([]);
          setMore(null);
          setView({ kind: 'phones' });
          break;
        case 'together': {
          const { a, b } = route;
          setPhotos([]);
          setMore(null);
          setView({ kind: 'together', a, b });
          api
            .together(a, b)
            .then((res) => setPhotos(res.photo_ids.map((pid) => ({ id: pid }))))
            .catch(() => undefined);
          break;
        }
        case 'asset':
          openAssetById(route.id);
          break;
      }
    },
    [
      showTimeline,
      showHighlights,
      loadEntities,
      loadVaults,
      loadPending,
      runSearch,
      openAlbumById,
      openEventById,
      openPersonById,
      openAssetById,
    ],
  );

  // Keyed by the route's own URL, so opening a photo over a view — which only
  // changes the query string — does not reload the view behind it.
  const routeKey = href(place.route);
  useEffect(() => {
    openRoute(parse(routeKey).route);
  }, [routeKey, openRoute]);

  /** Open a photo over whatever is showing, as a place that can be linked. */
  const select = useCallback(
    (id: number | null): void => {
      if (id === null) go(href(place.route), true);
      else go(href(place.route, id));
    },
    [place.route],
  );
  const selected = place.photo;

  /** An agent took the wheel (spec §8.3): follow it to whatever it opened. */
  const followAgent = useCallback(
    (agent: string, v: PresentView): void => {
      const say = (what: string): void =>
        setScan({ active: false, text: `${agent} ${what}` });
      switch (v.view) {
        case 'photo':
          select(v.photo_id);
          say(`opened photo ${v.photo_id}`);
          break;
        case 'results':
          setPhotos(v.photo_ids.map((id) => ({ id })));
          setView({ kind: 'results', title: v.title });
          say(`showed ${v.photo_ids.length} photos — “${v.title}”`);
          break;
        case 'comparison':
          setPhotos(v.photo_ids.map((id) => ({ id })));
          setView({ kind: 'comparison', photoIds: v.photo_ids });
          say(`put ${v.photo_ids.length} photos side by side`);
          break;
        case 'album':
          openAlbumById(v.album_id);
          say('opened an album');
          break;
        case 'event':
          openEventById(v.event_id);
          say('opened an event');
          break;
        case 'person':
          openPersonById(v.cluster_id);
          say('opened a person');
          break;
        case 'timeline':
          showTimeline();
          say('went to the timeline');
          break;
        case 'highlights':
          showHighlights();
          say('went to highlights');
          break;
        case 'graph':
          setView({ kind: 'graph', focus: v.focus_entity, nodes: v.nodes, edges: v.edges });
          say(`drew ${v.nodes.length} entities and their connections`);
          break;
        case 'edit_preview':
          // A proposal, not a change: it waits here until the owner decides.
          setDraft({ photo_id: v.photo_id, preview_url: v.preview_url, ops: v.ops });
          say('proposed an edit — nothing is saved yet');
          break;
      }
      window.setTimeout(() => setScan(null), 6000);
    },
    [openAlbumById, openEventById, openPersonById, select, showHighlights, showTimeline],
  );

  useEffect(() => {
    const es = api.subscribe((e: ServerEvent) => {
      if (e.type === 'scan_started') {
        setScan({ active: true, text: `Scanning ${e.root}…` });
      } else if (e.type === 'photo_imported') {
        setScan({ active: true, text: `Imported ${basename(e.path)}` });
      } else if (e.type === 'photo_moved') {
        setScan({ active: true, text: `Followed ${basename(e.path)} to its new home` });
      } else if (e.type === 'photo_unreadable') {
        setScan({
          active: true,
          text: `Kept ${basename(e.path)} — its format cannot be read yet`,
        });
        loadPending();
      } else if (e.type === 'photo_missing') {
        setScan({
          active: false,
          text: `${basename(e.path)} is no longer on disk — kept, marked missing`,
        });
        window.setTimeout(() => setScan(null), 6000);
      } else if (e.type === 'scan_complete') {
        setScan({
          active: false,
          text:
            `Imported ${e.imported}` +
            (e.moved > 0 ? `, ${e.moved} moved` : '') +
            (e.unreadable > 0 ? `, ${e.unreadable} unreadable` : '') +
            (e.skipped > 0 ? `, ${e.skipped} already known` : '') +
            (e.failed > 0 ? `, ${e.failed} failed` : ''),
        });
        refreshOverview();
        loadAlbums();
        showTimeline();
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'ocr_started') {
        setRunningPass('text');
        setScan({ active: true, text: `Reading text in ${e.pending} photos…` });
      } else if (e.type === 'photo_text_found') {
        setScan({ active: true, text: `Found text — “${e.text}”` });
      } else if (e.type === 'ocr_complete') {
        setRunningPass(null);
        loadPending();
        setScan({
          active: false,
          text:
            `Text pass done — ${e.with_text} of ${e.scanned} photos have text` +
            (e.tiered_sensitive > 0 ? `, ${e.tiered_sensitive} marked sensitive` : ''),
        });
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'appearance_started') {
        setRunningPass('appearance');
        setScan({ active: true, text: `Looking at ${e.pending} photos…` });
      } else if (e.type === 'appearance_complete') {
        setRunningPass(null);
        loadPending();
        const strays = e.screenshots + e.documents;
        setScan({
          active: false,
          text:
            `Appearance done — ${e.analyzed} analyzed` +
            (strays > 0 ? `, ${e.screenshots} screenshots, ${e.documents} documents` : '') +
            (e.tiered_sensitive > 0 ? `, ${e.tiered_sensitive} marked sensitive` : ''),
        });
        refreshOverview();
        loadColors();
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'objects_started') {
        setRunningPass('objects');
        setScan({ active: true, text: `Detecting objects in ${e.pending} photos…` });
      } else if (e.type === 'objects_complete') {
        setRunningPass(null);
        loadPending();
        setScan({
          active: false,
          text: `Objects done — ${e.labels} labels across ${e.tagged} photos`,
        });
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'faces_started') {
        setRunningPass('faces');
        setScan({ active: true, text: `Looking for faces in ${e.pending} photos…` });
      } else if (e.type === 'faces_complete') {
        setRunningPass(null);
        loadPending();
        setScan({
          active: false,
          text: `Faces done — ${e.faces} faces across ${e.clusters} people`,
        });
        loadPeople();
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'caption_started') {
        setRunningPass('captions');
        setScan({ active: true, text: `Describing ${e.pending} photos…` });
      } else if (e.type === 'photo_captioned') {
        setScan({ active: true, text: `Described — “${e.caption}”` });
      } else if (e.type === 'caption_complete') {
        setRunningPass(null);
        loadPending();
        setScan({
          active: false,
          text: `Descriptions ready — ${e.captioned} photos captioned`,
        });
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'present') {
        followAgent(e.agent, e.view);
      } else if (e.type === 'embed_complete' || e.type === 'bursts_grouped') {
        loadPending();
      } else if (e.type === 'brain_updated') {
        setScan({
          active: false,
          text: `Memory updated — ${e.events} events, ${e.entities} entities`,
        });
        refreshOverview();
        loadEvents();
        window.setTimeout(() => setScan(null), 5000);
      }
    });
    return () => es.close();
  }, [
    refreshOverview,
    loadAlbums,
    loadEvents,
    loadPeople,
    loadColors,
    loadPending,
    showTimeline,
    followAgent,
  ]);

  // A pass running on a stand-in finds nothing and reports itself done. The
  // owner needs a way in to that fact even when there is no work pending —
  // otherwise an empty library looks finished rather than unequipped.
  const standIns = Object.values(enrichment?.providers ?? {}).filter(
    (p) => p?.stand_in,
  ).length;
  // Tessera ships with no AI: until the owner adds a brain, these passes are
  // off — which an empty library must not be mistaken for.
  const noBrain =
    enrichment !== null &&
    (['captions', 'text', 'objects', 'embedding'] as const).every((k) => enrichment.providers[k] === null);
  // Whether any photos are going off this computer: said on every screen.
  const [cloud, setCloud] = useState(false);
  const loadBrains = useCallback((): void => {
    api
      .brains()
      .then((o) => setCloud(o.off_this_computer))
      .catch(() => undefined);
  }, []);
  useEffect(loadBrains, [view.kind, loadBrains]);

  // Places and things are both entities; the owner thinks of them as two
  // lists, so the sidebar shows them as two.
  // An open vault is showing photos the owner put away, and forgetting that
  // is exactly the failure a vault exists to prevent. So it is said in the
  // header, on every screen, with the way to close it right there.
  const openVaults = vaults.filter((v) => v.unlocked);

  const places = entities.filter((e) => e.kind === 'place');
  const assets = entities.filter((e) => e.kind !== 'place');

  const kindCount = (kind: string): number =>
    overview.kinds.find((k) => k.kind === kind)?.photos ?? 0;
  const screenshots = kindCount('screenshot');
  const documents = kindCount('document');

  const onSubmitSearch = (e: FormEvent): void => {
    e.preventDefault();
    const q = queryInput.trim();
    if (q) runSearch(q, semantic);
    else showTimeline();
  };

  const onSubmitScan = (e: FormEvent): void => {
    e.preventDefault();
    const p = scanPath.trim();
    if (!p) return;
    // Watching a folder also walks it once, so this is "add my photos" and
    // "keep up with them" in one act.
    api
      .watchFolder(p)
      .then(() => {
        setScanPath('');
        loadSources();
      })
      .catch(() => undefined);
  };

  const stopWatching = (path: string): void => {
    api
      .unwatchFolder(path)
      .then(() => loadSources())
      .catch(() => undefined);
  };

  const heading = ((): string => {
    switch (view.kind) {
      case 'timeline':
        return 'Timeline';
      case 'highlights':
        return 'Highlights';
      case 'agents':
        return 'Agents';
      case 'results':
        return view.title;
      case 'comparison':
        return 'Comparison';
      case 'graph':
        return 'Connections';
      case 'search':
        return `Search: “${view.query}”`;
      case 'event':
        return view.event.title;
      case 'person':
        return view.person.display_name ?? `Person ${view.person.cluster_id}`;
      case 'circles':
        return 'Circles';
      case 'you':
        return 'You, in numbers';
      case 'faces':
        return 'Faces';
      case 'security':
        return 'Security';
      case 'exports':
        return 'Exports';
      case 'brains':
        return 'Brains';
      case 'phones':
        return 'Phones';
      case 'together': {
        const name = (id: number): string =>
          people.find((p) => p.cluster_id === id)?.display_name ?? `Person ${id}`;
        return `${name(view.a)} & ${name(view.b)}`;
      }
      case 'album':
        return view.album.name;
      case 'assets':
        return 'Assets';
      case 'corrections':
        return 'What you have told the library';
      case 'vaults':
        return 'Vaults';
      case 'sharing':
        return 'Sharing';
      case 'unreadable':
        return 'Could not be read';
      case 'asset':
        return view.entity.label;
    }
  })();

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">Tessera</div>
        <form className="searchform" onSubmit={onSubmitSearch}>
          <input
            className="search"
            value={queryInput}
            onChange={(e) => setQueryInput(e.target.value)}
            placeholder={
              semantic ? 'Semantic search — “a dog on the beach”…' : 'Search — names, places, text…'
            }
          />
          <label className="semtoggle" title="Semantic (CLIP) search">
            <input
              type="checkbox"
              checked={semantic}
              onChange={(e) => setSemantic(e.target.checked)}
            />
            semantic
          </label>
        </form>
        <form className="scanform" onSubmit={onSubmitScan}>
          <input
            className="scanpath"
            value={scanPath}
            onChange={(e) => setScanPath(e.target.value)}
            placeholder="/path/to/photos"
          />
          <button type="submit">Watch</button>
        </form>
        <div className="stats">
          {overview.photos} photos · {overview.albums} albums · {overview.events} events
          {pending > 0 || standIns > 0 ? (
            <>
              {' · '}
              <button
                className={`statlink ${pending === 0 && standIns > 0 ? 'warn' : ''}`}
                onClick={() => setShowEnrichment(!showEnrichment)}
                title={
                  standIns > 0
                    ? 'Some passes have no real model in this build'
                    : 'What the library is working on'
                }
              >
                {pending > 0
                  ? `${pending} to enrich`
                  : `${standIns} ${standIns === 1 ? 'pass' : 'passes'} without a model`}
              </button>
            </>
          ) : null}
          {cloud ? (
            <>
              {' · '}
              <Link
                to={href({ kind: 'brains' })}
                className="statlink cloud-chip"
                title="Some of your photos are being sent off this computer to a brain"
              >
                ☁ photos leave this computer
              </Link>
            </>
          ) : noBrain && pending === 0 ? (
            <>
              {' · '}
              <Link to={href({ kind: 'brains' })} className="statlink" title="Tessera has no AI of its own">
                no AI brain yet
              </Link>
            </>
          ) : null}
          {unreadable > 0 ? (
            <>
              {' · '}
              <Link to={href({ kind: 'unreadable' })} className="statlink">
                {unreadable} unreadable
              </Link>
            </>
          ) : null}
          {screenshots > 0 ? ` · ${screenshots} screenshots` : ''}
          {documents > 0 ? ` · ${documents} documents` : ''}
          {openVaults.length > 0 ? (
            <>
              {' · '}
              <button
                className="statlink vaultopen"
                title={`Open: ${openVaults
                  .map((v) => v.name)
                  .join(', ')} — click to seal everything`}
                onClick={() => {
                  api
                    .lockAllVaults()
                    .then(() => {
                      loadVaults();
                      refreshOverview();
                      loadEntities();
                      loadColors();
                      openRoute(place.route);
                    })
                    .catch(() => undefined);
                }}
              >
                🔓 {openVaults.length === 1 ? openVaults[0].name : `${openVaults.length} vaults`}{' '}
                open
              </button>
            </>
          ) : null}
        </div>
      </header>

      {showEnrichment && enrichment ? (
        <Enrichment status={enrichment} running={runningPass} photos={overview.photos} />
      ) : null}

      {scan ? (
        <div className={`activity ${scan.active ? 'busy' : ''}`}>
          <span className="dot" /> {scan.text}
        </div>
      ) : null}

      <div className="body">
        <AlbumsPanel
          albums={albums}
          events={events}
          people={people}
          colors={colors}
          sources={sources}
          assets={assets}
          places={places}
          assetCount={assets.length}
          route={place.route}
          onUnwatch={stopWatching}
          onCreate={createAlbum}
          onSearch={setQueryInput}
        />
        <main className="content">
          {view.kind === 'security' ? null : <WordsReminder />}
          {view.kind === 'faces' ? null : <FacesReminder />}
          <h2 className="viewtitle">{heading}</h2>
          {view.kind === 'event' && view.rollup ? (
            <p className="event-summary">{view.rollup.summary_text}</p>
          ) : null}
          {view.kind === 'person' ? (
            <form
              className="personname"
              onSubmit={(e) => {
                e.preventDefault();
                const name = new FormData(e.currentTarget).get('name');
                if (typeof name === 'string' && name.trim())
                  renamePerson(view.person, name.trim());
              }}
            >
              <input
                name="name"
                key={view.person.cluster_id}
                defaultValue={view.person.display_name ?? ''}
                placeholder="Name this person…"
              />
              <button type="submit">Save</button>
            </form>
          ) : null}
          {view.kind === 'person' && nameClash && nameClash.person.cluster_id === view.person.cluster_id ? (
            <div className="name-clash">
              <p>
                You already have someone called <strong>{nameClash.other.name ?? nameClash.name}</strong>
                {nameClash.other.photos
                  ? ` (${nameClash.other.photos} ${nameClash.other.photos === 1 ? 'photo' : 'photos'})`
                  : ''}
                . Is this the same
                person?
              </p>
              <button type="button" onClick={() => renamePerson(nameClash.person, nameClash.name, true)}>
                Same person — merge them
              </button>{' '}
              <button type="button" onClick={() => renamePerson(nameClash.person, nameClash.name, false)}>
                Two different people
              </button>{' '}
              <button type="button" onClick={() => setNameClash(null)}>
                Cancel
              </button>
            </div>
          ) : null}
          {view.kind === 'person' && view.hubs && view.hubs.length > 0 ? (
            <p className="event-summary">
              {view.hubs.length === 1 ? 'Their hub' : 'Their hubs'}:{' '}
              {view.hubs.map((h, i) => (
                <span key={h.id}>
                  {i > 0 ? ', ' : ''}
                  <Link to={href({ kind: 'sharing' })}>{h.name}</Link>
                </span>
              ))}{' '}
              — paired; what you share with them is on the Sharing screen.
            </p>
          ) : null}
          {view.kind === 'person' ? (
            <PersonFaces
              key={view.person.cluster_id}
              cluster={view.person.cluster_id}
              name={view.person.display_name}
              onSelect={select}
              onChanged={() => {
                loadPeople();
                openPersonById(view.person.cluster_id);
              }}
            />
          ) : null}
          {view.kind === 'person' ? (
            <ForgetPerson
              key={`forget-${view.person.cluster_id}`}
              cluster={view.person.cluster_id}
              name={view.person.display_name}
              onForgotten={loadPeople}
            />
          ) : null}
          {view.kind === 'together' ? (
            <p className="event-summary">
              {photos.length} {photos.length === 1 ? 'photo' : 'photos'} of the two of them
              together, newest first. <Link to={href({ kind: 'circles' })}>Back to the circles</Link>
            </p>
          ) : null}
          {view.kind === 'asset' ? (
            <>
              <p className="event-summary">
                {photos.length} {photos.length === 1 ? 'photo' : 'photos'} of this{' '}
                {view.entity.kind === 'place' ? 'place' : 'thing'}, newest first.
              </p>
              {view.entity.kind !== 'place' ? (
                <form
                  className="personname"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const to = String(new FormData(e.currentTarget).get('label') ?? '').trim();
                    if (to && to !== view.entity.label) renameAsset(view.entity.label, to);
                  }}
                >
                  <input
                    name="label"
                    defaultValue={view.entity.label}
                    placeholder="What is this really called?"
                    key={view.entity.id}
                  />
                  <button type="submit">Rename</button>
                </form>
              ) : null}
            </>
          ) : null}
          {view.kind === 'unreadable' ? (
            <Unreadable />
          ) : view.kind === 'sharing' ? (
            <Sharing />
          ) : view.kind === 'vaults' ? (
            <Vaults
              onChanged={() => {
                // Opening or sealing a vault changes what every other view
                // holds, so everything the app is showing is now stale.
                loadVaults();
                refreshOverview();
                loadEntities();
                loadColors();
                openRoute(place.route);
              }}
            />
          ) : view.kind === 'corrections' ? (
            <Corrections
              onChanged={() => {
                refreshOverview();
                loadEntities();
                loadEvents();
              }}
            />
          ) : view.kind === 'assets' ? (
            <Assets entities={entities} />
          ) : view.kind === 'agents' ? (
            <Agents />
          ) : view.kind === 'comparison' ? (
            <Comparison photoIds={view.photoIds} onSelect={select} />
          ) : view.kind === 'circles' ? (
            <Circles />
          ) : view.kind === 'you' ? (
            <You />
          ) : view.kind === 'faces' ? (
            <Faces onChanged={loadPeople} />
          ) : view.kind === 'security' ? (
            <Security />
          ) : view.kind === 'exports' ? (
            <Exports />
          ) : view.kind === 'brains' ? (
            <Brains
              onChanged={() => {
                loadBrains();
                loadPending();
              }}
            />
          ) : view.kind === 'phones' ? (
            <Phones />
          ) : view.kind === 'graph' ? (
            <Graph focus={view.focus} nodes={view.nodes} edges={view.edges} />
          ) : (
            <>
              {view.kind === 'highlights' ? <Suggestions onSelect={select} /> : null}
              {view.kind === 'highlights' ? <OnThisDay onSelect={select} /> : null}
              {view.kind === 'highlights' ? <ForgottenGems onSelect={select} /> : null}
              {view.kind === 'highlights' ? <Rescued onSelect={select} /> : null}
              <PhotoGrid
                photos={photos}
                onSelect={select}
                onReachEnd={view.kind === 'timeline' && more ? loadMore : undefined}
                empty={
                  view.kind === 'highlights' && overview.photos > 0
                    ? 'The best photographs show here once the library has looked at each one.'
                    : undefined
                }
              />
            </>
          )}
        </main>
      </div>

      {selected !== null ? (
        <PhotoDetail
          id={selected}
          albums={albums}
          vaults={vaults}
          onVaulted={() => {
            loadVaults();
            refreshOverview();
            openRoute(place.route);
          }}
          onClose={() => select(null)}
          onOpen={select}
          onDraft={setDraft}
          onChanged={() => {
            refreshOverview();
            loadAlbums();
          }}
        />
      ) : null}

      {/* After the photo panel, so a draft asked for from it is on top of it. */}
      {draft ? (
        <EditDraft
          draft={draft}
          onKeep={() => {
            const token = draft.preview_url.split('/').pop() ?? '';
            api
              .keepEdit(token)
              .then((kept) => {
                setDraft(null);
                refreshOverview();
                showTimeline();
                select(kept.photo_id);
              })
              .catch(() => undefined);
          }}
          onDiscard={() => {
            const token = draft.preview_url.split('/').pop() ?? '';
            api.discardEdit(token).catch(() => undefined);
            setDraft(null);
          }}
        />
      ) : null}
    </div>
  );
}
