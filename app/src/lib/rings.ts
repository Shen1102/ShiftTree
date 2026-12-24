// The sunburst (crates/treemap/src/rings.rs): decodes the arcs sent by Rust, finds the
// one under the mouse, and works out where arcs move when the view zooms.

export const RINGS_HEADER_BYTES = 24;
export const ARC_BYTES = 28;
export const NO_PARENT = 0xffffffff;
export const KIND_MORE = 1;
export const KIND_FOLDER = 3;
const TAU = Math.PI * 2;

export interface RingData {
  count: number;
  rings: number;
  /** Radius of the centre and thickness of a ring, in CSS px. */
  hole: number;
  width: number;
  /** Turns (0–1) clockwise from the top. */
  starts: Float32Array;
  ends: Float32Array;
  ids: Uint32Array;
  parents: Uint32Array;
  counts: Uint32Array;
  sizes: Float32Array;
  groups: Uint8Array;
  ring: Uint8Array;
  kinds: Uint8Array;
  /** Bit 0: matches the filter or there is none. Bit 1: reclaimable space. */
  marks: Uint8Array;
  names: Map<number, string>;
  /** Index of each ring's first arc (ring 1 at 0), and the arc count at the end. */
  first: number[];
}

export function decodeRings(buffer: ArrayBuffer): RingData {
  const v = new DataView(buffer);
  const magic = String.fromCharCode(v.getUint8(0), v.getUint8(1), v.getUint8(2), v.getUint8(3));
  if (magic !== "SSB1") throw new Error("Unexpected sunburst data");
  const n = v.getUint32(4, true);
  const named = v.getUint32(8, true);
  const d: RingData = {
    count: n,
    rings: v.getUint32(12, true),
    hole: v.getFloat32(16, true),
    width: v.getFloat32(20, true),
    starts: new Float32Array(n),
    ends: new Float32Array(n),
    ids: new Uint32Array(n),
    parents: new Uint32Array(n),
    counts: new Uint32Array(n),
    sizes: new Float32Array(n),
    groups: new Uint8Array(n),
    ring: new Uint8Array(n),
    kinds: new Uint8Array(n),
    marks: new Uint8Array(n),
    names: new Map(),
    first: [],
  };
  for (let i = 0; i < n; i++) {
    const at = RINGS_HEADER_BYTES + i * ARC_BYTES;
    d.starts[i] = v.getFloat32(at, true);
    d.ends[i] = v.getFloat32(at + 4, true);
    d.ids[i] = v.getUint32(at + 8, true);
    d.parents[i] = v.getUint32(at + 12, true);
    d.counts[i] = v.getUint32(at + 16, true);
    d.sizes[i] = v.getFloat32(at + 20, true);
    d.groups[i] = v.getUint8(at + 24);
    d.ring[i] = v.getUint8(at + 25);
    d.kinds[i] = v.getUint8(at + 26);
    d.marks[i] = v.getUint8(at + 27);
    while (d.first.length < d.ring[i]) d.first.push(i);
  }
  d.first.push(n);
  const text = new TextDecoder();
  let at = RINGS_HEADER_BYTES + n * ARC_BYTES;
  for (let i = 0; i < named; i++) {
    const len = v.getUint16(at + 4, true);
    d.names.set(v.getUint32(at, true), text.decode(new Uint8Array(buffer, at + 6, len)));
    at += 6 + len;
  }
  return d;
}

/** Nothing there, or the centre. */
export const NOWHERE = -1;
export const CENTRE = -2;

/** The arc at (dx, dy) CSS px from the centre of the sunburst, or CENTRE or NOWHERE. */
export function arcAt(d: RingData, dx: number, dy: number): number {
  const r = Math.hypot(dx, dy);
  if (r < d.hole) return CENTRE;
  const ring = Math.floor((r - d.hole) / d.width); // 0 for the first
  if (ring >= d.first.length - 1) return NOWHERE;
  const turn = (Math.atan2(dx, -dy) / TAU + 1) % 1;
  let lo = d.first[ring];
  const end = d.first[ring + 1];
  let hi = end;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (d.ends[mid] <= turn) lo = mid + 1;
    else hi = mid;
  }
  return lo < end && d.starts[lo] <= turn ? lo : NOWHERE;
}

/** Four numbers per arc: start and end in turns, inner and outer radius in px. */
export type Shapes = Float32Array;

/** The inner and outer radius of a ring in view `to`; 0 is the centre, below it nothing. */
function radii(to: RingData, ring: number): [number, number] {
  if (ring < 0) return [0, 0];
  if (ring === 0) return [0, to.hole];
  return [to.hole + to.width * (ring - 1), to.hole + to.width * ring];
}

export function shapes(d: RingData): Shapes {
  const out = new Float32Array(d.count * 4);
  for (let i = 0; i < d.count; i++) out.set([d.starts[i], d.ends[i], ...radii(d, d.ring[i])], i * 4);
  return out;
}

const clamp = (x: number) => Math.min(1, Math.max(0, x));

function folderArc(d: RingData, id: number): number {
  for (let i = 0; i < d.count; i++) if (d.ids[i] === id && d.kinds[i] === KIND_FOLDER) return i;
  return -1;
}

/** Where the arcs of `d` are once folder arc `f` of it has become the whole of view `to`. */
function openedUp(d: RingData, f: number, to: RingData): Shapes {
  const out = new Float32Array(d.count * 4);
  const from = d.starts[f];
  const span = d.ends[f] - from || 1;
  for (let i = 0; i < d.count; i++) {
    out.set([clamp((d.starts[i] - from) / span), clamp((d.ends[i] - from) / span), ...radii(to, d.ring[i] - d.ring[f])], i * 4);
  }
  return out;
}

/** Where the arcs of `d` are while its whole view is only folder arc `f` of `within`. */
function foldedInto(d: RingData, within: RingData, f: number): Shapes {
  const out = new Float32Array(d.count * 4);
  const from = within.starts[f];
  const span = within.ends[f] - from;
  for (let i = 0; i < d.count; i++) {
    out.set([from + d.starts[i] * span, from + d.ends[i] * span, ...radii(within, d.ring[i] + within.ring[f])], i * 4);
  }
  return out;
}

/**
 * How the view moves from `prev` (folder `oldRoot`) to `next` (folder `newRoot`): where
 * the new arcs start and where the old ones go. Null when neither folder is drawn in the
 * other view, so there is nothing to follow.
 */
export function ringMoves(prev: RingData, oldRoot: number, next: RingData, newRoot: number): { from: Shapes; exit: Shapes } | null {
  if (oldRoot === newRoot) {
    // A size switch: every item goes from its old arc to its new one.
    const key = (d: RingData, i: number) => d.ids[i] * 2 + (d.kinds[i] === KIND_MORE ? 1 : 0);
    const old = new Map<number, number>();
    for (let i = 0; i < prev.count; i++) old.set(key(prev, i), i);
    const from = shapes(next);
    const before = shapes(prev);
    for (let i = 0; i < next.count; i++) {
      const o = old.get(key(next, i));
      if (o !== undefined) from.set(before.subarray(o * 4, o * 4 + 4), i * 4);
    }
    return { from, exit: before };
  }
  const inOld = folderArc(prev, newRoot);
  if (inOld >= 0) return { from: foldedInto(next, prev, inOld), exit: openedUp(prev, inOld, next) };
  const inNew = folderArc(next, oldRoot);
  if (inNew >= 0) return { from: openedUp(next, inNew, prev), exit: foldedInto(prev, next, inNew) };
  return null;
}

/** `name` cut to fit `room` px with "…", or "" when not even three letters fit. */
export function fit(name: string, room: number, measure: (s: string) => number): string {
  if (measure(name) <= room) return name;
  const letters = Array.from(name);
  const dots = measure("…");
  let used = dots;
  let n = 0;
  while (n < letters.length && used + measure(letters[n]) <= room) used += measure(letters[n++]);
  return n < 3 ? "" : letters.slice(0, n).join("").trimEnd() + "…";
}
