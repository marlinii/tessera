import type { GraphEdge, GraphNode } from '../types';

const ENTITY_ICONS: Record<string, string> = {
  person: '👤',
  pet: '🐾',
  vehicle: '🚚',
  place: '📍',
  object: '📦',
  org: '🏢',
};

/**
 * The library's entities and how often they share a frame (spec §8.3
 * `show_graph`). Laid out as a ring — the focus entity, when there is one,
 * sits in the middle and everything else circles it — because a ring needs no
 * simulation to stay readable and the edge weights carry the real information.
 */
export function Graph({
  focus,
  nodes,
  edges,
}: {
  focus: number | null;
  nodes: GraphNode[];
  edges: GraphEdge[];
}) {
  if (nodes.length === 0) {
    return <p className="empty">No entities yet — run a scan so the brain pass has something to connect.</p>;
  }

  const size = 520;
  const center = size / 2;
  const radius = size * 0.36;
  const focusNode = focus === null ? null : (nodes.find((n) => n.id === focus) ?? null);
  const ring = nodes.filter((n) => n.id !== focusNode?.id);

  const positions = new Map<number, { x: number; y: number }>();
  if (focusNode) positions.set(focusNode.id, { x: center, y: center });
  ring.forEach((n, i) => {
    const angle = (i / Math.max(ring.length, 1)) * Math.PI * 2 - Math.PI / 2;
    positions.set(n.id, {
      x: center + radius * Math.cos(angle),
      y: center + radius * Math.sin(angle),
    });
  });

  const heaviest = Math.max(1, ...edges.map((e) => e.photos));

  return (
    <div className="graph">
      <svg viewBox={`0 0 ${size} ${size}`} role="img" aria-label="Entity connections">
        {edges.map((e) => {
          const a = positions.get(e.a);
          const b = positions.get(e.b);
          if (!a || !b) return null;
          return (
            <line
              key={`${e.a}-${e.b}`}
              x1={a.x}
              y1={a.y}
              x2={b.x}
              y2={b.y}
              className="graph-edge"
              strokeWidth={1 + (e.photos / heaviest) * 5}
            >
              <title>
                {e.photos} photo{e.photos === 1 ? '' : 's'} together
              </title>
            </line>
          );
        })}
        {nodes.map((n) => {
          const p = positions.get(n.id);
          if (!p) return null;
          const r = 16 + Math.min(18, Math.sqrt(n.photos) * 4);
          return (
            <g key={n.id} className={`graph-node ${n.id === focusNode?.id ? 'focus' : ''}`}>
              <circle cx={p.x} cy={p.y} r={r} />
              <text x={p.x} y={p.y + 5} textAnchor="middle" className="graph-icon">
                {ENTITY_ICONS[n.kind] ?? '•'}
              </text>
              <text x={p.x} y={p.y + r + 15} textAnchor="middle" className="graph-label">
                {n.label}
              </text>
              <text x={p.x} y={p.y + r + 29} textAnchor="middle" className="graph-count">
                {n.photos}
              </text>
            </g>
          );
        })}
      </svg>
    </div>
  );
}
