import { useEffect, useMemo, useState, type MouseEvent, type ReactNode } from 'react';

import { api } from '../api';
import { href } from '../route';
import type { YouStats } from '../types';
import { Link } from './Link';

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

function year(ms: number | null): number | null {
  return ms === null ? null : new Date(ms).getUTCFullYear();
}

function plural(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString()} ${n === 1 ? one : many}`;
}

function span(first: number | null, last: number | null): string {
  const a = year(first);
  const b = year(last);
  if (a === null || b === null) return '';
  return a === b ? String(a) : `${a}–${b}`;
}

interface Tip {
  x: number;
  y: number;
  text: string;
}

/** A tooltip that follows the pointer inside one chart. */
function useTip() {
  const [tip, setTip] = useState<Tip | null>(null);
  const show = (e: MouseEvent, text: string): void => {
    const box = (e.currentTarget as Element).closest('.you-chart')?.getBoundingClientRect();
    if (!box) return;
    setTip({ x: e.clientX - box.left, y: e.clientY - box.top, text });
  };
  const node: ReactNode = tip ? (
    <div className="you-tip" style={{ left: tip.x, top: tip.y }}>
      {tip.text}
    </div>
  ) : null;
  return { show, hide: () => setTip(null), node };
}

/** Every month from the first to the last, the empty ones as zero. */
function allMonths(months: YouStats['months']): { month: string; photos: number }[] {
  if (months.length === 0) return [];
  const have = new Map(months.map((m) => [m.month, m.photos]));
  const [y0, m0] = months[0].month.split('-').map(Number);
  const [y1, m1] = months[months.length - 1].month.split('-').map(Number);
  const out = [];
  let y = y0;
  let m = m0;
  while (y < y1 || (y === y1 && m <= m1)) {
    const key = `${y}-${String(m).padStart(2, '0')}`;
    out.push({ month: key, photos: have.get(key) ?? 0 });
    m += 1;
    if (m > 12) {
      m = 1;
      y += 1;
    }
  }
  return out;
}

function MonthChart({ months }: { months: YouStats['months'] }) {
  const tip = useTip();
  const rows = useMemo(() => allMonths(months), [months]);
  if (rows.length === 0) return <p className="empty">No photo here says when it was taken.</p>;
  const W = 820;
  const H = 170;
  const top = 18;
  const base = H - 22;
  const max = Math.max(...rows.map((r) => r.photos));
  const step = W / rows.length;
  const gap = step > 6 ? 2 : step > 3 ? 1 : 0;
  const busiest = rows.reduce((a, b) => (b.photos > a.photos ? b : a));
  const label = (m: string): string => {
    const [y, mo] = m.split('-').map(Number);
    return `${MONTHS[mo - 1]} ${y}`;
  };
  // A year label every January — or every few, when there are many.
  const years = rows.length / 12;
  const every = years > 24 ? 5 : years > 12 ? 2 : 1;
  return (
    <div className="you-chart" onMouseLeave={tip.hide}>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`Photos a month; busiest ${label(busiest.month)}`}>
        <line className="you-grid" x1={0} x2={W} y1={top} y2={top} />
        <text className="you-axis" x={0} y={top - 5}>
          {max.toLocaleString()}
        </text>
        {rows.map((r, i) => {
          const h = max === 0 ? 0 : ((base - top) * r.photos) / max;
          const x = i * step;
          const [y, mo] = r.month.split('-').map(Number);
          return (
            <g key={r.month}>
              {r.photos > 0 ? (
                <rect
                  className="you-bar"
                  x={x + gap / 2}
                  y={base - Math.max(h, 1.5)}
                  width={Math.max(step - gap, 1)}
                  height={Math.max(h, 1.5)}
                  rx={Math.min(2, (step - gap) / 2)}
                />
              ) : null}
              {mo === 1 && y % every === 0 ? (
                <text className="you-axis" x={x} y={H - 6}>
                  {y}
                </text>
              ) : null}
              <rect
                className="you-hit"
                x={x}
                y={0}
                width={step}
                height={H}
                onMouseMove={(e) => tip.show(e, `${label(r.month)} — ${plural(r.photos, 'photo')}`)}
              />
            </g>
          );
        })}
        <line className="you-baseline" x1={0} x2={W} y1={base} y2={base} />
      </svg>
      {tip.node}
      <p className="you-caption">
        Busiest: {label(busiest.month)}, {plural(busiest.photos, 'photo')}.
      </p>
    </div>
  );
}

function Places({ places }: { places: YouStats['places'] }) {
  if (places.length === 0) return <p className="empty">No photo here says where it was taken.</p>;
  const max = Math.max(...places.map((p) => p.days));
  return (
    <ul className="you-rows">
      {places.map((p) => {
        const where = [p.place, p.admin_area, p.country].filter(Boolean).join(', ');
        return (
          <li key={where}>
            <Link to={href({ kind: 'search', query: p.place, semantic: false })} title={where}>
              {p.place}
              {p.country ? <span className="you-muted">, {p.country}</span> : null}
            </Link>
            <span className="you-track">
              <span className="you-fill" style={{ width: `${(100 * p.days) / max}%` }} />
            </span>
            <span className="you-num">
              {plural(p.days, 'day')} · {plural(p.photos, 'photo')}
              {p.first ? <span className="you-muted"> · {span(p.first, p.last)}</span> : null}
            </span>
          </li>
        );
      })}
    </ul>
  );
}

function Devices({ devices, first, last }: { devices: YouStats['devices']; first: number | null; last: number | null }) {
  const tip = useTip();
  if (devices.length === 0) return <p className="empty">No photo here says what took it.</p>;
  const lo = year(first) ?? new Date().getUTCFullYear();
  const hi = (year(last) ?? lo) + 1;
  const W = 820;
  const L = 170;
  const R = 110;
  const row = 26;
  const H = devices.length * row + 22;
  const x = (ms: number): number => {
    const d = new Date(ms);
    const t = d.getUTCFullYear() + d.getUTCMonth() / 12;
    return L + ((t - lo) / Math.max(hi - lo, 1)) * (W - L - R);
  };
  const ticks: number[] = [];
  const every = hi - lo > 12 ? 2 : 1;
  for (let y = lo; y <= hi; y += every) ticks.push(y);
  // Ordered by when each arrived, so the rows read as a history.
  const ordered = [...devices].sort((a, b) => (a.first ?? Infinity) - (b.first ?? Infinity));
  return (
    <div className="you-chart" onMouseLeave={tip.hide}>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label="Cameras and phones over the years">
        {ticks.map((y) => {
          const tx = L + ((y - lo) / Math.max(hi - lo, 1)) * (W - L - R);
          return (
            <g key={y}>
              <line className="you-grid" x1={tx} x2={tx} y1={0} y2={H - 18} />
              <text className="you-axis" x={tx} y={H - 4} textAnchor="middle">
                {y}
              </text>
            </g>
          );
        })}
        {ordered.map((d, i) => {
          const y = i * row + 6;
          const a = d.first === null ? L : x(d.first);
          const b = d.last === null ? a : x(d.last);
          const text = `${d.name} — ${plural(d.photos, 'photo')}${
            d.first ? `, ${span(d.first, d.last)}` : ''
          }`;
          return (
            <g key={d.name} onMouseMove={(e) => tip.show(e, text)}>
              <rect className="you-hit" x={0} y={y - 3} width={W} height={row} />
              <text className="you-label" x={L - 10} y={y + 12} textAnchor="end">
                {d.name.length > 24 ? `${d.name.slice(0, 23)}…` : d.name}
              </text>
              <rect className="you-bar" x={a} y={y + 4} width={Math.max(b - a, 6)} height={10} rx={4} />
              <text className="you-axis" x={W - R + 10} y={y + 13}>
                {plural(d.photos, 'photo')}
              </text>
            </g>
          );
        })}
      </svg>
      {tip.node}
    </div>
  );
}

/**
 * Where the photos were taken, a dot a quarter degree, on a plain grid of
 * latitude and longitude fitted to the places themselves. There is no map
 * underneath: the library has no tiles to draw one from, and fetching them
 * would tell a server where the owner has been.
 */
function Travel({ travel, places }: { travel: YouStats['travel']; places: YouStats['places'] }) {
  const tip = useTip();
  if (travel.length === 0) return <p className="empty">No photo here carries GPS coordinates.</p>;
  const W = 820;
  const H = 360;
  const pad = 30;
  const padTop = 8;
  const lats = travel.map((b) => b.lat);
  const lons = travel.map((b) => b.lon);
  let [s, n] = [Math.min(...lats), Math.max(...lats)];
  let [w, e] = [Math.min(...lons), Math.max(...lons)];
  const mid = (s + n) / 2;
  const k = Math.max(Math.cos((mid * Math.PI) / 180), 0.2);
  // At least two degrees across, and the frame's own proportions.
  const want = Math.max(2, n - s, (e - w) * k * (H / W)) * 1.15;
  s = mid - want / 2;
  n = mid + want / 2;
  const cx = (w + e) / 2;
  const wide = (want * (W / H)) / k;
  w = cx - wide / 2;
  e = cx + wide / 2;
  const px = (lon: number): number => pad + ((lon - w) / (e - w)) * (W - pad * 2);
  const py = (lat: number): number => padTop + ((n - lat) / (n - s)) * (H - pad - padTop);
  const stepDeg = [0.5, 1, 2, 5, 10, 15, 30].find((d) => want / d <= 8) ?? 30;
  const gridLat: number[] = [];
  for (let v = Math.ceil(s / stepDeg) * stepDeg; v <= n; v += stepDeg) gridLat.push(v);
  const gridLon: number[] = [];
  for (let v = Math.ceil(w / stepDeg) * stepDeg; v <= e; v += stepDeg) gridLon.push(v);
  const max = Math.max(...travel.map((b) => b.photos));
  const deg = (v: number, pos: string, neg: string): string =>
    `${Math.abs(Math.round(v * 100) / 100)}°${v >= 0 ? pos : neg}`;
  // The most-visited places get a name, as long as it lands clear of the
  // names already placed — three towns ten miles apart would print as one
  // smudge, so the busiest of them speaks for the rest.
  const labelled: { key: string; text: string; x: number; y: number }[] = [];
  for (const p of places) {
    if (p.lat === null || p.lon === null || labelled.length >= 6) continue;
    const x = px(p.lon) + 10;
    const y = py(p.lat) - 8;
    const w = p.place.length * 7;
    const clear = labelled.every(
      (l) => x + w < l.x || l.x + l.text.length * 7 < x || Math.abs(y - l.y) > 15,
    );
    if (clear) labelled.push({ key: `${p.place}-${p.country}`, text: p.place, x, y });
  }
  const bins = [...travel].sort((a, b) => a.photos - b.photos); // big dots on top
  return (
    <div className="you-chart" onMouseLeave={tip.hide}>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`Photos taken in ${travel.length} places`}>
        <rect className="you-map" x={pad} y={padTop} width={W - pad * 2} height={H - pad - padTop} rx={6} />
        {gridLat.map((v) => (
          <g key={`a${v}`}>
            <line className="you-grid" x1={pad} x2={W - pad} y1={py(v)} y2={py(v)} />
            <text className="you-axis" x={pad - 4} y={py(v) + 3} textAnchor="end">
              {deg(v, 'N', 'S')}
            </text>
          </g>
        ))}
        {gridLon.map((v, i) => (
          <g key={`o${v}`}>
            <line className="you-grid" x1={px(v)} x2={px(v)} y1={padTop} y2={H - pad} />
            {/* The frame is wider than tall: name only every few meridians. */}
            {i % Math.ceil(gridLon.length / 9) === 0 ? (
              <text className="you-axis" x={px(v)} y={H - pad + 14} textAnchor="middle">
                {deg(v, 'E', 'W')}
              </text>
            ) : null}
          </g>
        ))}
        {bins.map((b) => (
          <circle
            key={`${b.lat},${b.lon}`}
            className="you-dot"
            cx={px(b.lon)}
            cy={py(b.lat)}
            r={3 + 13 * Math.sqrt(b.photos / max)}
            onMouseMove={(ev) =>
              tip.show(ev, `${plural(b.photos, 'photo')} near ${deg(b.lat, 'N', 'S')}, ${deg(b.lon, 'E', 'W')}`)
            }
          />
        ))}
        {labelled.map((l) => (
          <text key={l.key} className="you-place" x={l.x} y={l.y}>
            {l.text}
          </text>
        ))}
      </svg>
      {tip.node}
    </div>
  );
}

function People({ people }: { people: YouStats['people'] }) {
  if (people.length === 0) {
    return <p className="empty">Faces are off until you turn them on; people show here once they are.</p>;
  }
  const max = Math.max(...people.map((p) => p.photos));
  return (
    <>
      <ul className="you-rows">
        {people.map((p) => (
          <li key={p.cluster_id}>
            <Link to={href({ kind: 'person', id: p.cluster_id })}>
              {p.display_name ?? <span className="you-muted">Person {p.cluster_id}</span>}
            </Link>
            <span className="you-track">
              <span className="you-fill" style={{ width: `${(100 * p.photos) / max}%` }} />
            </span>
            <span className="you-num">{plural(p.photos, 'photo')}</span>
          </li>
        ))}
      </ul>
      {people.length >= 2 ? (
        <p className="you-caption">
          <Link to={href({ kind: 'circles' })}>See who appears with whom →</Link>
        </p>
      ) : null}
    </>
  );
}

/**
 * The "you" dashboard (spec §10.6): the library read back as a life —
 * how much was photographed and when, the places returned to, the cameras
 * carried, where the owner has been, and who they photograph most.
 *
 * Counts only, drawn from what is already on this computer; it leaves
 * nothing behind and sends nothing anywhere.
 */
export function You() {
  const [you, setYou] = useState<YouStats | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    api
      .you()
      .then(setYou)
      .catch(() => setFailed(true));
  }, []);

  if (failed) return <p className="empty">The numbers could not be loaded.</p>;
  if (!you) return <p className="empty">Counting…</p>;
  if (you.photos === 0) return <p className="empty">No photos yet — watch a folder to begin.</p>;

  const years = span(you.first, you.last);
  const tiles: { value: string; label: string }[] = [
    { value: you.photos.toLocaleString(), label: years ? `photos, ${years}` : 'photos' },
    {
      value: you.placed.toLocaleString(),
      label: `with a place (${Math.round((100 * you.placed) / you.photos)}%)`,
    },
    { value: String(you.countries.length), label: you.countries.length === 1 ? 'country' : 'countries' },
    { value: String(you.devices.length), label: you.devices.length === 1 ? 'camera or phone' : 'cameras and phones' },
  ];

  return (
    <div className="you">
      <div className="you-tiles">
        {tiles.map((t) => (
          <div className="you-tile" key={t.label}>
            <div className="you-value">{t.value}</div>
            <div className="you-muted">{t.label}</div>
          </div>
        ))}
      </div>

      <section>
        <h3>Photos a month</h3>
        <MonthChart months={you.months} />
      </section>

      <div className="you-two">
        <section>
          <h3>Places you return to</h3>
          <Places places={you.places} />
        </section>
        <section>
          <h3>Who you photograph most</h3>
          <People people={you.people} />
        </section>
      </div>

      <section>
        <h3>Where you have been</h3>
        <Travel travel={you.travel} places={you.places} />
      </section>

      <section>
        <h3>Cameras and phones</h3>
        <Devices devices={you.devices} first={you.first} last={you.last} />
      </section>

      <p className="you-caption">
        Counted on this computer from your own library. Photos in a locked vault are not counted.
      </p>
    </div>
  );
}
