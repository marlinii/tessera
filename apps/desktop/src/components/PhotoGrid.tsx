import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { api } from '../api';
import type { TilePhoto } from '../types';

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] ?? path;
}

/** How tall a row of photos wants to be, before it is fitted to the width. */
const TARGET_ROW_HEIGHT = 230;
/** A last row with one wide photo in it must not become a billboard. */
const MAX_ROW_HEIGHT = TARGET_ROW_HEIGHT * 1.6;
const GAP = 8;
/** Portrait, because a phone photo with no recorded size is probably one. */
const FALLBACK_ASPECT = 3 / 4;

function aspect(p: TilePhoto): number {
  if (!p.width || !p.height) return FALLBACK_ASPECT;
  return p.width / p.height;
}

/** One tile: a photo, plus the burst it stands for if it stands for one. */
interface Tile {
  photo: TilePhoto;
  /** Frames in the burst this tile represents, 1 if it is just a photo. */
  count: number;
  group: string | null;
}

/**
 * Collapse runs of frames from the same burst down to the frame worth keeping.
 *
 * A day of field work shot five times at each pole is five photos of each
 * pole; the library already knows which one is sharpest (`group_best`), and
 * showing all five buries the day's actual content. Runs, not a global
 * grouping — the timeline is in capture order, so a burst is contiguous, and
 * keeping it that way means a tile never jumps to a different date.
 */
function collapseBursts(photos: TilePhoto[], expanded: Set<string>): Tile[] {
  const tiles: Tile[] = [];
  for (let i = 0; i < photos.length; ) {
    const group = photos[i].group ?? null;
    if (!group || expanded.has(group)) {
      tiles.push({ photo: photos[i], count: 1, group });
      i += 1;
      continue;
    }
    let end = i;
    while (end < photos.length && photos[end].group === group) end += 1;
    const run = photos.slice(i, end);
    // The keeper if this page has it; otherwise the first frame, which the
    // next page may replace. Better a frame of the right burst than a gap.
    const keeper = run.find((p) => p.group_best) ?? run[0];
    tiles.push({ photo: keeper, count: keeper.group_size ?? run.length, group });
    i = end;
  }
  return tiles;
}

/** A row of the grid, and where it sits in the scroll. */
interface Row {
  tiles: Tile[];
  height: number;
  /** Distance from the top of the grid, so a row can be placed without
      laying out any of the rows above it. */
  offset: number;
}

/** How much to draw beyond the viewport, so scrolling never shows a gap. */
const OVERSCAN = 900;

/** Fit tiles into rows of near-equal height, each photo its own shape. */
function intoRows(tiles: Tile[], width: number): Row[] {
  if (width <= 0) return [];
  const rows: Row[] = [];
  let row: Tile[] = [];
  let ratios = 0;
  for (const tile of tiles) {
    row.push(tile);
    ratios += aspect(tile.photo);
    const available = width - GAP * (row.length - 1);
    const height = available / ratios;
    if (height <= TARGET_ROW_HEIGHT) {
      rows.push({ tiles: row, height, offset: 0 });
      row = [];
      ratios = 0;
    }
  }
  if (row.length > 0) {
    const available = width - GAP * (row.length - 1);
    rows.push({
      tiles: row,
      height: Math.min(available / ratios, MAX_ROW_HEIGHT),
      offset: 0,
    });
  }
  let offset = 0;
  for (const r of rows) {
    r.offset = offset;
    offset += r.height + GAP;
  }
  return rows;
}

/** The nearest ancestor that scrolls — what the owner is actually moving. */
function scrollParent(node: HTMLElement | null): HTMLElement | null {
  let el = node?.parentElement ?? null;
  while (el) {
    const overflow = getComputedStyle(el).overflowY;
    if (overflow === 'auto' || overflow === 'scroll') return el;
    el = el.parentElement;
  }
  return null;
}

export function PhotoGrid({
  photos,
  onSelect,
  onReachEnd,
  empty = 'No photos here yet — watch a folder to begin.',
}: {
  photos: TilePhoto[];
  onSelect: (id: number) => void;
  /** What to say when there is nothing to show. */
  empty?: string;
  /** Called when the bottom comes into view — the timeline reads further back. */
  onReachEnd?: () => void;
}) {
  const sentinel = useRef<HTMLDivElement | null>(null);
  const observer = useRef<ResizeObserver | null>(null);
  const node = useRef<HTMLDivElement | null>(null);
  const detach = useRef<(() => void) | null>(null);
  const [width, setWidth] = useState(0);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  // Which slice of the grid is worth drawing: everything on screen, plus a
  // screen's worth either side so scrolling never outruns it.
  const [window_, setWindow] = useState({ top: 0, height: 0 });

  // A callback ref, not an effect: the grid is not mounted at all while the
  // view is empty, so an effect keyed on mount would measure once, against
  // nothing, and leave every row zero-height when the photos arrived.
  const container = useCallback((el: HTMLDivElement | null) => {
    observer.current?.disconnect();
    detach.current?.();
    node.current = el;
    if (!el) return;
    setWidth(el.clientWidth);
    observer.current = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.current.observe(el);

    const parent = scrollParent(el);
    const measure = (): void => {
      const grid = node.current;
      if (!grid) return;
      const rect = grid.getBoundingClientRect();
      const view = parent
        ? parent.getBoundingClientRect()
        : { top: 0, height: window.innerHeight };
      setWindow({ top: Math.max(0, view.top - rect.top), height: view.height });
    };
    measure();
    const target: HTMLElement | Window = parent ?? window;
    target.addEventListener('scroll', measure, { passive: true });
    window.addEventListener('resize', measure);
    detach.current = () => {
      target.removeEventListener('scroll', measure);
      window.removeEventListener('resize', measure);
    };
  }, []);

  useEffect(
    () => () => {
      observer.current?.disconnect();
      detach.current?.();
    },
    [],
  );

  useEffect(() => {
    const node = sentinel.current;
    if (!node || !onReachEnd) return;
    // Watching the end of the list, rather than the scroll position, means
    // the next page is already arriving by the time the owner gets there.
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) onReachEnd();
      },
      { rootMargin: '600px' },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [onReachEnd, photos.length]);

  const rows = useMemo(
    () => intoRows(collapseBursts(photos, expanded), width),
    [photos, expanded, width],
  );
  const total = rows.length > 0 ? rows[rows.length - 1].offset + rows[rows.length - 1].height : 0;
  // Only the rows the owner can see exist as elements. A library of fifty
  // thousand photos is a hundred thousand DOM nodes if every tile is drawn,
  // and the browser pays for all of them on every layout — while the owner
  // is looking at twenty.
  const visible = useMemo(() => {
    const from = window_.top - OVERSCAN;
    const to = window_.top + window_.height + OVERSCAN;
    return rows.filter((r) => r.offset + r.height >= from && r.offset <= to);
  }, [rows, window_.top, window_.height]);

  function toggleBurst(group: string) {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(group)) next.delete(group);
      else next.add(group);
      return next;
    });
  }

  if (photos.length === 0) {
    return <div className="empty">{empty}</div>;
  }
  return (
    <>
      <div className="grid" ref={container} style={{ height: `${total}px` }}>
        {visible.map((row) => (
          <div
            className="grid-row"
            key={row.offset}
            style={{ height: `${row.height}px`, transform: `translateY(${row.offset}px)` }}
          >
            {row.tiles.map((tile) => (
              <button
                key={tile.photo.id}
                className="tile"
                style={{ width: `${aspect(tile.photo) * row.height}px` }}
                onClick={() => onSelect(tile.photo.id)}
                title={tile.photo.file_path ?? String(tile.photo.id)}
              >
                {/* Unreadable only when the library says so: no size *recorded*.
                    A list handed over as bare ids — an album, a person, an
                    agent's results — has no sizes yet, and its photos are
                    perfectly readable. */}
                {tile.photo.width !== null && tile.photo.height !== null ? (
                  <img
                    loading="lazy"
                    src={api.thumbUrl(tile.photo.id)}
                    alt={
                      tile.photo.file_path ? basename(tile.photo.file_path) : String(tile.photo.id)
                    }
                  />
                ) : (
                  // No pixels were ever read from this file, so there is no
                  // thumbnail to show and a broken image icon would be the
                  // interface guessing. It is still the owner's photo, and it
                  // still takes its place in the timeline.
                  <span className="unreadable-tile">
                    <span className="unreadable-mark">?</span>
                    <span className="unreadable-name">
                      {tile.photo.file_path ? basename(tile.photo.file_path) : tile.photo.id}
                    </span>
                    <span className="unreadable-why">could not be read</span>
                  </span>
                )}
                {tile.photo.made ? (
                  <span
                    className={`madebadge ${tile.photo.made}`}
                    title={
                      tile.photo.made === 'generated'
                        ? 'a model generated this picture'
                        : 'made from one of your photos, by editing it'
                    }
                  >
                    {tile.photo.made === 'generated' ? '✦ generated' : 'edited'}
                  </span>
                ) : null}
                {tile.count > 1 && tile.group ? (
                  <span
                    className="badge burst"
                    role="button"
                    title={`${tile.count - 1} more frames of this — click to show them`}
                    onClick={(e) => {
                      // Opening the burst is not opening the photo.
                      e.stopPropagation();
                      toggleBurst(tile.group!);
                    }}
                  >
                    +{tile.count - 1}
                  </span>
                ) : null}
                {tile.count === 1 && tile.group && expanded.has(tile.group) ? (
                  <span
                    className={`badge frame${tile.photo.group_best ? ' keeper' : ''}`}
                    role="button"
                    title={
                      tile.photo.group_best
                        ? 'the sharpest frame of this burst — click to collapse'
                        : 'one frame of a burst — click to collapse'
                    }
                    onClick={(e) => {
                      e.stopPropagation();
                      toggleBurst(tile.group!);
                    }}
                  >
                    {tile.photo.group_best ? '★ burst' : 'burst'}
                  </span>
                ) : null}
              </button>
            ))}
          </div>
        ))}
      </div>
      {onReachEnd ? <div ref={sentinel} className="more" /> : null}
    </>
  );
}
