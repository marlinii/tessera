import { useEffect, useMemo, useState } from 'react';

import { api } from '../api';
import { go, href } from '../route';
import { Link } from './Link';
import type {
  CircleHub,
  CirclePerson,
  CircleTie,
  Circles as CirclesData,
  YearCount,
} from '../types';

const WIDTH = 760;
const HEIGHT = 540;
const PAD = 48;
const STEP_MS = 1100;

function nameOf(p: CirclePerson): string {
  return p.display_name ?? `Person ${p.cluster_id}`;
}

function countIn(years: YearCount[], year: number | null, total: number): number {
  if (year === null) return total;
  return years.find((y) => y.year === year)?.photos ?? 0;
}

interface Point {
  x: number;
  y: number;
}

function yearOf(ms: number): number {
  return new Date(ms).getUTCFullYear();
}

function hubTitle(h: CircleHub): string {
  const shares = h.shares === 0 ? 'nothing shared with it' : `${h.shares} ${h.shares === 1 ? 'share' : 'shares'}`;
  return `${h.name} — a paired hub, ${shares}`;
}

/** Why a paired hub is listed rather than drawn on someone's circle. */
function whyAside(h: CircleHub, inCircles: boolean): string {
  if (h.person === undefined) return 'not said whose';
  if (h.person === null) return 'no one in your photos';
  return inCircles ? '' : 'their person is not in the circles';
}

/**
 * Lay the people out once, from every year together, so the scrubber moves
 * sizes and lines and never positions: a person stays where the owner last
 * saw them while their ties bloom and fade around them.
 *
 * A small force simulation, run to rest before anything is drawn — springs
 * along the ties (stronger for more shared photos), every pair pushing apart,
 * and a pull to the middle. Deterministic, so the same library draws the same
 * picture every time it is opened.
 */
function layout(people: CirclePerson[], ties: CircleTie[], radius: (p: CirclePerson) => number) {
  const n = people.length;
  const index = new Map(people.map((p, i) => [p.cluster_id, i]));
  // Most-photographed in the middle, the rest spiralling out.
  const pos: Point[] = people.map((_, i) => {
    const angle = i * 2.399963;
    const r = 30 * Math.sqrt(i);
    return { x: Math.cos(angle) * r, y: Math.sin(angle) * r };
  });
  const maxTie = Math.max(1, ...ties.map((t) => t.photos));
  const springs = ties.flatMap((t) => {
    const a = index.get(t.a);
    const b = index.get(t.b);
    if (a === undefined || b === undefined) return [];
    // A tie of a photo or two is drawn but does not pull: otherwise every
    // chance meeting drags groups into one ball and nothing clusters.
    const w = t.photos / maxTie;
    return w < 0.08 ? [] : [{ a, b, w }];
  });
  const radii = people.map(radius);

  for (let step = 0; step < 500; step++) {
    const cool = 1 - step / 500;
    const force: Point[] = pos.map(() => ({ x: 0, y: 0 }));
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        const dx = pos[j].x - pos[i].x;
        const dy = pos[j].y - pos[i].y;
        const d = Math.max(1, Math.hypot(dx, dy));
        const room = radii[i] + radii[j] + 26;
        const push = (room * room) / (d * d) * 6;
        force[i].x -= (dx / d) * push;
        force[i].y -= (dy / d) * push;
        force[j].x += (dx / d) * push;
        force[j].y += (dy / d) * push;
      }
    }
    for (const s of springs) {
      const dx = pos[s.b].x - pos[s.a].x;
      const dy = pos[s.b].y - pos[s.a].y;
      const d = Math.max(1, Math.hypot(dx, dy));
      const rest = radii[s.a] + radii[s.b] + 30 + 90 * (1 - s.w);
      const pull = (d - rest) * 0.08 * s.w;
      force[s.a].x += (dx / d) * pull;
      force[s.a].y += (dy / d) * pull;
      force[s.b].x -= (dx / d) * pull;
      force[s.b].y -= (dy / d) * pull;
    }
    for (let i = 0; i < n; i++) {
      force[i].x -= pos[i].x * 0.012;
      force[i].y -= pos[i].y * 0.012;
      const f = Math.hypot(force[i].x, force[i].y);
      const limit = 12 * cool + 0.5;
      const scale = f > limit ? limit / f : 1;
      pos[i].x += force[i].x * scale;
      pos[i].y += force[i].y * scale;
    }
  }

  // Fit what came out into the frame, keeping its proportions.
  const minX = Math.min(...pos.map((p, i) => p.x - radii[i]));
  const maxX = Math.max(...pos.map((p, i) => p.x + radii[i]));
  const minY = Math.min(...pos.map((p, i) => p.y - radii[i]));
  const maxY = Math.max(...pos.map((p, i) => p.y + radii[i] + 18));
  const scale = Math.min(
    1.6,
    (WIDTH - PAD * 2) / Math.max(1, maxX - minX),
    (HEIGHT - PAD * 2) / Math.max(1, maxY - minY),
  );
  const offX = (WIDTH - (maxX - minX) * scale) / 2;
  const offY = (HEIGHT - (maxY - minY) * scale) / 2;
  const placed = new Map<number, Point>();
  people.forEach((p, i) =>
    placed.set(p.cluster_id, {
      x: offX + (pos[i].x - minX) * scale,
      y: offY + (pos[i].y - minY) * scale,
    }),
  );
  return placed;
}

/**
 * The circles (spec §10.3): the people in the library as circles sized by
 * how often they are photographed, joined by how often they are photographed
 * together. Family, crews and friend groups show as clusters; a person who
 * belongs to two of them shows as the bridge between.
 *
 * The scrubber walks the years — each person and each tie drawn as large as
 * that year made them — so the owner can watch people arrive, draw close,
 * and drift. A circle opens the person; a line opens the photos of the two
 * of them together.
 *
 * Built from the owner's own face layer and shown only here: nothing in it
 * is shared with a peer or offered to an agent (Design Law 7).
 */
export function Circles() {
  const [data, setData] = useState<CirclesData | null>(null);
  const [failed, setFailed] = useState(false);
  const [at, setAt] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const [hover, setHover] = useState<number | null>(null);

  useEffect(() => {
    api
      .circles()
      .then(setData)
      .catch(() => setFailed(true));
  }, []);

  const years = useMemo(() => {
    if (!data) return [];
    const all = new Set<number>();
    data.people.forEach((p) => p.years.forEach((y) => all.add(y.year)));
    const sorted = [...all].sort((a, b) => a - b);
    if (sorted.length === 0) return [];
    // Every year from the first to the last, so a quiet year shows as one.
    const out: number[] = [];
    for (let y = sorted[0]; y <= sorted[sorted.length - 1]; y++) out.push(y);
    return out;
  }, [data]);

  const maxAll = useMemo(() => Math.max(1, ...(data?.people ?? []).map((p) => p.photos)), [data]);
  const radiusAll = (photos: number): number => 9 + 27 * Math.sqrt(photos / maxAll);

  // One scale across every year, so a year that was busy looks it.
  const maxYear = useMemo(
    () => Math.max(1, ...(data?.people ?? []).flatMap((p) => p.years.map((y) => y.photos))),
    [data],
  );
  const maxTieAll = useMemo(() => Math.max(1, ...(data?.ties ?? []).map((t) => t.photos)), [data]);
  const maxTieYear = useMemo(
    () => Math.max(1, ...(data?.ties ?? []).flatMap((t) => t.years.map((y) => y.photos))),
    [data],
  );

  const positions = useMemo(
    () => (data ? layout(data.people, data.ties, (p) => radiusAll(p.photos)) : new Map()),
    [data],
  );

  useEffect(() => {
    if (!playing || years.length === 0) return;
    const timer = window.setTimeout(() => {
      if (at === null) setAt(years[0]);
      else if (at >= years[years.length - 1]) {
        setAt(null);
        setPlaying(false);
      } else setAt(at + 1);
    }, at === null ? 0 : STEP_MS);
    return () => window.clearTimeout(timer);
  }, [playing, at, years]);

  if (failed) return <p className="empty">The circles could not be loaded.</p>;
  if (!data) return <p className="empty">Drawing the circles…</p>;
  if (data.people.length < 2) {
    return (
      <p className="empty">
        The circles need at least two people who each appear in more than one photo. Faces are
        off until you turn them on; once the face pass has run, people show here.
      </p>
    );
  }

  const byId = new Map(data.people.map((p) => [p.cluster_id, p]));
  const radius = (p: CirclePerson): number => {
    if (at === null) return radiusAll(p.photos);
    const n = countIn(p.years, at, p.photos);
    return n === 0 ? 5 : 7 + 29 * Math.sqrt(n / maxYear);
  };
  const near = (id: number): boolean =>
    hover === null ||
    id === hover ||
    data.ties.some(
      (t) =>
        countIn(t.years, at, t.photos) > 0 &&
        ((t.a === hover && t.b === id) || (t.b === hover && t.a === id)),
    );

  // Paired hubs hang on the circle of the person the owner said each is,
  // a few degrees apart when one person has several. They do not move the
  // layout: the circles are the owner's people; hubs are a layer on top.
  const hubs = data.hubs ?? [];
  const hubAt = new Map<number, Point>();
  const perPerson = new Map<number, number>();
  for (const h of hubs) {
    if (h.person === undefined || h.person === null) continue;
    const p = byId.get(h.person);
    const pt = positions.get(h.person);
    if (!p || !pt) continue;
    const k = perPerson.get(h.person) ?? 0;
    perPerson.set(h.person, k + 1);
    const angle = -Math.PI / 4 + k * 0.55;
    const d = radius(p) + 14;
    hubAt.set(h.id, { x: pt.x + Math.cos(angle) * d, y: pt.y + Math.sin(angle) * d });
  }
  const hubShown = (h: CircleHub): boolean => at === null || yearOf(h.paired_at) <= at;
  const aside = hubs.filter((h) => !hubAt.has(h.id));
  // A space joins its drawn members, one to the next.
  const spaceLinks = (data.spaces ?? []).flatMap((s) => {
    const drawn = s.members.filter((m) => hubAt.has(m));
    return drawn.slice(1).map((m, i) => ({ space: s, a: drawn[i], b: m }));
  });
  const hubById = new Map(hubs.map((h) => [h.id, h]));

  const sliderMax = years.length; // the last stop is "every year"
  const sliderValue = at === null ? sliderMax : years.indexOf(at);
  const strongest = data.ties
    .filter((t) => countIn(t.years, at, t.photos) > 0)
    .sort((x, y) => countIn(y.years, at, y.photos) - countIn(x.years, at, x.photos))
    .slice(0, 6);

  return (
    <div className="circles">
      <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} role="img" aria-label="People and who they appear with">
        <text className="circles-year" x={WIDTH - 16} y={36} textAnchor="end">
          {at === null ? 'All years' : at}
        </text>
        {data.ties.map((t) => {
          const a = positions.get(t.a);
          const b = positions.get(t.b);
          if (!a || !b) return null;
          const n = countIn(t.years, at, t.photos);
          const max = at === null ? maxTieAll : maxTieYear;
          const lit = hover !== null && (t.a === hover || t.b === hover);
          const pa = byId.get(t.a);
          const pb = byId.get(t.b);
          const label = `${pa ? nameOf(pa) : t.a} and ${pb ? nameOf(pb) : t.b}: ${n} ${
            n === 1 ? 'photo' : 'photos'
          } together`;
          return (
            <g
              key={`${t.a}-${t.b}`}
              className={`circles-tie${lit ? ' lit' : ''}`}
              style={{ opacity: n === 0 ? 0 : hover === null || lit ? 1 : 0.15 }}
              onClick={n === 0 ? undefined : () => go(href({ kind: 'together', a: t.a, b: t.b }))}
              pointerEvents={n === 0 ? 'none' : undefined}
            >
              <title>{label}</title>
              <line
                x1={a.x}
                y1={a.y}
                x2={b.x}
                y2={b.y}
                style={{
                  strokeWidth: 1 + 7 * Math.sqrt(n / max),
                  strokeOpacity: 0.3 + 0.7 * Math.sqrt(n / max),
                }}
              />
              <line className="circles-hit" x1={a.x} y1={a.y} x2={b.x} y2={b.y} />
            </g>
          );
        })}
        {data.people.map((p) => {
          const pt = positions.get(p.cluster_id);
          if (!pt) return null;
          const n = countIn(p.years, at, p.photos);
          const r = radius(p);
          const open = (): void => go(href({ kind: 'person', id: p.cluster_id }));
          return (
            <g
              key={p.cluster_id}
              className={`circles-person${p.display_name ? '' : ' anonymous'}`}
              style={{ opacity: n === 0 ? 0.18 : near(p.cluster_id) ? 1 : 0.3 }}
              tabIndex={0}
              role="link"
              aria-label={`${nameOf(p)}, ${n} ${n === 1 ? 'photo' : 'photos'}`}
              onClick={open}
              onKeyDown={(e) => {
                if (e.key === 'Enter') open();
              }}
              onMouseEnter={() => setHover(p.cluster_id)}
              onMouseLeave={() => setHover(null)}
              onFocus={() => setHover(p.cluster_id)}
              onBlur={() => setHover(null)}
            >
              <title>{`${nameOf(p)} — ${n} ${n === 1 ? 'photo' : 'photos'}`}</title>
              <circle cx={pt.x} cy={pt.y} style={{ r }} r={r} />
              <text className="circles-label" x={pt.x} y={pt.y + r + 14} textAnchor="middle">
                {nameOf(p)}
              </text>
            </g>
          );
        })}
        {spaceLinks.map(({ space, a, b }) => {
          const pa = hubAt.get(a);
          const pb = hubAt.get(b);
          const ha = hubById.get(a);
          const hb = hubById.get(b);
          if (!pa || !pb || !ha || !hb) return null;
          return (
            <line
              key={`space-${space.id}-${a}-${b}`}
              className="circles-space"
              x1={pa.x}
              y1={pa.y}
              x2={pb.x}
              y2={pb.y}
              style={{ opacity: hubShown(ha) && hubShown(hb) ? 1 : 0 }}
            >
              <title>{`${space.name ?? 'A space'} — ${ha.name} and ${hb.name} are both in it`}</title>
            </line>
          );
        })}
        {hubs.map((h) => {
          const pt = hubAt.get(h.id);
          if (!pt || h.person === undefined || h.person === null) return null;
          const shown = hubShown(h);
          const open = (): void => go(href({ kind: 'sharing' }));
          return (
            <g
              key={`hub-${h.id}`}
              className="circles-hub"
              style={{ opacity: shown ? (near(h.person) ? 1 : 0.3) : 0 }}
              pointerEvents={shown ? undefined : 'none'}
              tabIndex={shown ? 0 : -1}
              role="link"
              aria-label={hubTitle(h)}
              onClick={open}
              onKeyDown={(e) => {
                if (e.key === 'Enter') open();
              }}
            >
              <title>{hubTitle(h)}</title>
              <rect x={pt.x - 6} y={pt.y - 6} width={12} height={12} rx={3} />
            </g>
          );
        })}
      </svg>

      {years.length > 0 ? (
        <div className="circles-scrubber">
          <button
            type="button"
            onClick={() => {
              if (playing) setPlaying(false);
              else {
                if (at !== null && at >= years[years.length - 1]) setAt(null);
                setPlaying(true);
              }
            }}
            aria-label={playing ? 'Pause' : 'Play through the years'}
          >
            {playing ? '❚❚' : '▶'}
          </button>
          <span className="circles-edge">{years[0]}</span>
          <input
            type="range"
            min={0}
            max={sliderMax}
            value={sliderValue}
            onChange={(e) => {
              setPlaying(false);
              const i = Number(e.target.value);
              setAt(i >= years.length ? null : years[i]);
            }}
            aria-label="Year"
            aria-valuetext={at === null ? 'All years' : String(at)}
          />
          <span className="circles-edge">All</span>
        </div>
      ) : null}

      {strongest.length > 0 ? (
        <div className="circles-ties">
          <h3>{at === null ? 'Most often together' : `Most often together in ${at}`}</h3>
          <ul>
            {strongest.map((t) => {
              const pa = byId.get(t.a);
              const pb = byId.get(t.b);
              const n = countIn(t.years, at, t.photos);
              return (
                <li key={`${t.a}-${t.b}`}>
                  <Link to={href({ kind: 'together', a: t.a, b: t.b })}>
                    {pa ? nameOf(pa) : t.a} &amp; {pb ? nameOf(pb) : t.b}
                  </Link>{' '}
                  <span className="count">{n}</span>
                </li>
              );
            })}
          </ul>
        </div>
      ) : null}
      {hubs.length > 0 ? (
        <div className="circles-ties">
          <h3>Linked hubs</h3>
          {hubAt.size > 0 ? (
            <p className="circles-note">
              Each small square is a hub you are paired with, on the circle of the person it
              belongs to. Dotted lines join hubs that share a space.
            </p>
          ) : null}
          {aside.length > 0 ? (
            <ul>
              {aside.map((h) => (
                <li key={h.id}>
                  <Link to={href({ kind: 'sharing' })}>{h.name}</Link>{' '}
                  <span className="count">
                    {whyAside(h, h.person != null && byId.has(h.person))}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}
      <p className="circles-note">
        Only on this computer. The circles come from your face layer, which is never shared or
        shown to an agent. Linked hubs are drawn from what this computer knows — nothing is
        asked of them, and their people never reach you.
      </p>
    </div>
  );
}
