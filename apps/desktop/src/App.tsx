import { useCallback, useEffect, useState, type FormEvent } from 'react';

import { api } from './api';
import type { Album, Overview, ServerEvent, TilePhoto } from './types';
import { PhotoGrid } from './components/PhotoGrid';
import { PhotoDetail } from './components/PhotoDetail';
import { AlbumsPanel } from './components/Albums';

type View =
  | { kind: 'timeline' }
  | { kind: 'search'; query: string }
  | { kind: 'album'; album: Album };

interface ScanState {
  active: boolean;
  text: string;
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] ?? path;
}

export default function App() {
  const [overview, setOverview] = useState<Overview>({ photos: 0, albums: 0 });
  const [albums, setAlbums] = useState<Album[]>([]);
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
    showTimeline();
  }, [refreshOverview, loadAlbums, showTimeline]);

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
      }
    });
    return () => es.close();
  }, [refreshOverview, loadAlbums, showTimeline]);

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
          {overview.photos} photos · {overview.albums} albums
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
          activeId={view.kind === 'album' ? view.album.id : null}
          isTimeline={view.kind !== 'album'}
          onTimeline={showTimeline}
          onOpen={openAlbum}
          onCreate={createAlbum}
        />
        <main className="content">
          <h2 className="viewtitle">{heading}</h2>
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
