import { useCallback, useEffect, useState, type FormEvent } from 'react';

import { api } from './api';
import type {
  Album,
  BrainEvent,
  Overview,
  Rollup,
  ServerEvent,
  TilePhoto,
} from './types';
import { PhotoGrid } from './components/PhotoGrid';
import { PhotoDetail } from './components/PhotoDetail';
import { AlbumsPanel } from './components/Albums';

type View =
  | { kind: 'timeline' }
  | { kind: 'search'; query: string }
  | { kind: 'album'; album: Album }
  | { kind: 'event'; event: BrainEvent; rollup: Rollup | null };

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
  });
  const [albums, setAlbums] = useState<Album[]>([]);
  const [events, setEvents] = useState<BrainEvent[]>([]);
  const [photos, setPhotos] = useState<TilePhoto[]>([]);
  const [view, setView] = useState<View>({ kind: 'timeline' });
  const [selected, setSelected] = useState<number | null>(null);
  const [scan, setScan] = useState<ScanState | null>(null);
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

  const showTimeline = useCallback((): void => {
    api
      .timeline()
      .then((p) => {
        setPhotos(p);
        setView({ kind: 'timeline' });
      })
      .catch(() => undefined);
  }, []);

  const runSearch = useCallback((query: string, useSemantic: boolean): void => {
    api
      .search(query, 200, useSemantic)
      .then((p) => {
        setPhotos(p);
        setView({ kind: 'search', query });
      })
      .catch(() => undefined);
  }, []);

  const openAlbum = useCallback((album: Album): void => {
    api
      .album(album.id)
      .then((res) => {
        setPhotos(res.photo_ids.map((id) => ({ id })));
        setView({ kind: 'album', album });
      })
      .catch(() => undefined);
  }, []);

  const openEvent = useCallback((event: BrainEvent): void => {
    api
      .brainEvent(event.id)
      .then((res) => {
        setPhotos(res.photo_ids.map((id) => ({ id })));
        setView({ kind: 'event', event: res.event, rollup: res.rollup });
      })
      .catch(() => undefined);
  }, []);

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
    showTimeline();
  }, [refreshOverview, loadAlbums, loadEvents, showTimeline]);

  useEffect(() => {
    const es = api.subscribe((e: ServerEvent) => {
      if (e.type === 'scan_started') {
        setScan({ active: true, text: `Scanning ${e.root}…` });
      } else if (e.type === 'photo_imported') {
        setScan({ active: true, text: `Imported ${basename(e.path)}` });
      } else if (e.type === 'scan_complete') {
        setScan({
          active: false,
          text: `Scan complete — ${e.imported} imported, ${e.skipped} skipped, ${e.failed} failed`,
        });
        refreshOverview();
        loadAlbums();
        showTimeline();
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'ocr_started') {
        setScan({ active: true, text: `Reading text in ${e.pending} photos…` });
      } else if (e.type === 'photo_text_found') {
        setScan({ active: true, text: `Found text — “${e.text}”` });
      } else if (e.type === 'ocr_complete') {
        setScan({
          active: false,
          text:
            `Text pass done — ${e.with_text} of ${e.scanned} photos have text` +
            (e.tiered_sensitive > 0 ? `, ${e.tiered_sensitive} marked sensitive` : ''),
        });
        window.setTimeout(() => setScan(null), 5000);
      } else if (e.type === 'caption_started') {
        setScan({ active: true, text: `Describing ${e.pending} photos…` });
      } else if (e.type === 'photo_captioned') {
        setScan({ active: true, text: `Described — “${e.caption}”` });
      } else if (e.type === 'caption_complete') {
        setScan({
          active: false,
          text: `Descriptions ready — ${e.captioned} photos captioned`,
        });
        window.setTimeout(() => setScan(null), 5000);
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
  }, [refreshOverview, loadAlbums, loadEvents, showTimeline]);

  const onSubmitSearch = (e: FormEvent): void => {
    e.preventDefault();
    const q = queryInput.trim();
    if (q) runSearch(q, semantic);
    else showTimeline();
  };

  const onSubmitScan = (e: FormEvent): void => {
    e.preventDefault();
    const p = scanPath.trim();
    if (p) api.startScan(p).catch(() => undefined);
  };

  const heading =
    view.kind === 'timeline'
      ? 'Timeline'
      : view.kind === 'search'
        ? `Search: “${view.query}”`
        : view.kind === 'event'
          ? view.event.title
          : view.album.name;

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
          <button type="submit">Scan</button>
        </form>
        <div className="stats">
          {overview.photos} photos · {overview.albums} albums · {overview.events} events
        </div>
      </header>

      {scan ? (
        <div className={`activity ${scan.active ? 'busy' : ''}`}>
          <span className="dot" /> {scan.text}
        </div>
      ) : null}

      <div className="body">
        <AlbumsPanel
          albums={albums}
          events={events}
          activeId={view.kind === 'album' ? view.album.id : null}
          activeEventId={view.kind === 'event' ? view.event.id : null}
          isTimeline={view.kind === 'timeline' || view.kind === 'search'}
          onTimeline={showTimeline}
          onOpen={openAlbum}
          onOpenEvent={openEvent}
          onCreate={createAlbum}
        />
        <main className="content">
          <h2 className="viewtitle">{heading}</h2>
          {view.kind === 'event' && view.rollup ? (
            <p className="event-summary">{view.rollup.summary_text}</p>
          ) : null}
          <PhotoGrid photos={photos} onSelect={setSelected} />
        </main>
      </div>

      {selected !== null ? (
        <PhotoDetail
          id={selected}
          albums={albums}
          onClose={() => setSelected(null)}
          onChanged={() => {
            refreshOverview();
            loadAlbums();
          }}
        />
      ) : null}
    </div>
  );
}
